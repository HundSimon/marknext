//! The open document: its file, the editor session over it, saving, and
//! taking in changes other programs make to the file.
//!
//! One `EditorSession` lives as long as the window; opening another file
//! replaces its state. The [`Source`] from the last read or write maps the
//! editor's blocks back to the file's bytes, so saving rewrites only what
//! changed.

mod ask;
pub mod disk;
pub mod assets;
pub mod find;
mod flash;
pub mod front;
mod focus;
pub mod views;
pub mod keys;
pub mod merge;
mod pointed;

use std::{
    fs,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use nsh_base::rich_editor::{
    model::{Fragment, Node},
    state::{EditorState, EditorStateConfig, Selection, TextSelection, Transaction},
    view::EditorSession,
};
use nsh_core::Points;

use crate::{
    blog::{Site, frontmatter::FrontMatter},
    markdown::{self, RAW_BLOCK, RAW_INLINE, Source, raw_kind},
    matching::Closeness,
};
use ask::Held;
pub use pointed::{Pointed, Under};
use disk::Stamp;

struct Inner {
    path: Option<PathBuf>,
    source: Source,
    /// The document as last read or written.
    synced: Node,
    /// The text last read or written, to tell our own writes from others'.
    synced_text: String,
    /// The file's stamp after that read or write.
    stamp: Option<Stamp>,
    /// The file's text when it changed in a way that conflicts with
    /// unsaved edits, until one side is chosen.
    theirs: Option<String>,
    /// The blog the file is part of, found when the file is.
    site: Option<Site>,
}

impl Inner {
    /// Takes `path` as the document's file, and the site it is in.
    fn set_path(&mut self, path: Option<PathBuf>) {
        if path != self.path || (self.site.is_none() && path.is_some()) {
            self.site = path.as_deref().and_then(Site::of);
        }
        self.path = path;
    }
}

/// The open document. Clones share it.
#[derive(Clone)]
pub struct Document {
    pub session: EditorSession,
    inner: Arc<Mutex<Inner>>,
}

/// A part of the document, for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// The lines (from 1, inclusive) of the blocks it touches, in the
    /// document's Markdown.
    pub start: usize,
    pub end: usize,
    /// The selected text, or the block at the cursor when nothing is
    /// selected, as Markdown.
    pub text: String,
}

/// Top-level blocks of the document as the AI was given them.
#[derive(Debug, Clone)]
pub struct Blocks {
    /// The blocks themselves, to see whether they changed since.
    nodes: Vec<Node>,
    /// Their lines (from 1, inclusive) in the document's Markdown. Blocks
    /// with nothing in them have none: both are the line they come after.
    pub start: usize,
    pub end: usize,
    pub markdown: String,
}

fn is_empty_paragraph(node: &Node) -> bool {
    node.ty().name() == "paragraph" && node.child_count() == 0
}

/// A raw block of `kind` holding `text`.
fn raw_node(schema: &nsh_base::rich_editor::model::Schema, kind: &str, language: Option<&str>, text: &str) -> Result<Node, String> {
    let attrs = [
        ("kind".to_owned(), serde_json::Value::from(kind)),
        ("language".to_owned(), language.map_or(serde_json::Value::Null, serde_json::Value::from)),
    ]
    .into_iter()
    .collect();
    let content = if text.is_empty() { Fragment::empty() } else { Fragment::from(schema.text(text, Vec::new())) };
    schema.node(RAW_BLOCK, Some(attrs), content, Vec::new()).map_err(|e| format!("{e:?}"))
}

/// The lines of each top-level block of `doc` in the text `source` was
/// written with: `None` for empty paragraphs, which are not written.
fn block_lines(doc: &Node, source: &Source) -> Vec<Option<(usize, usize)>> {
    let mut written = source.lines().into_iter();
    doc.content()
        .iter()
        .map(|node| if is_empty_paragraph(node) { None } else { written.next().map(|(_, start, end)| (start, end)) })
        .collect()
}

/// The top-level blocks of `doc` that `held` names.
fn held_nodes(doc: &Node, held: Held) -> Vec<Node> {
    let mut at = 0;
    doc.content()
        .iter()
        .filter(|node| {
            let from = at;
            at += node.node_size();
            from >= held.from && at <= held.to
        })
        .cloned()
        .collect()
}

/// A heading of the document, for the outline and Go to Heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    /// Where its block starts.
    pub pos: usize,
}

/// What the file on disk did since the last look.
#[derive(Debug, PartialEq, Eq)]
pub enum DiskChange {
    None,
    /// Another program wrote it and the document had no unsaved edits:
    /// the document now shows the new text.
    Reloaded,
    /// Another program wrote it while the document had unsaved edits, to
    /// other blocks: both are in the document now.
    Merged,
    /// Another program changed blocks the unsaved edits changed too:
    /// [`Document::keep_mine`] or [`Document::take_theirs`] decides.
    Conflict,
    /// The file is gone.
    Removed,
}

fn state(doc: Node) -> Result<EditorState, String> {
    let schema = doc.ty().schema().clone();
    // The caret starts in the text, after any front matter.
    let start = front::body_start(&doc);
    let mut config = EditorStateConfig::new(schema).doc(doc.clone()).plugins({
        // The window's keys first, so they come before the editor's own.
        let mut plugins = vec![keys::plugin()];
        plugins.extend(markdown::plugins());
        plugins.push(flash::plugin());
        plugins.push(find::plugin());
        plugins.push(focus::plugin());
        plugins.push(ask::plugin());
        plugins.push(views::editing());
        plugins.push(front::plugin());
        plugins
    });
    if let Some(start) = start {
        config = config.selection(TextSelection::create(&doc, start, None));
    }
    EditorState::create(config).map_err(|e| format!("{e:?}"))
}

fn read(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

impl Document {
    /// A document holding `text`, kept at `path` (`None`: untitled).
    pub fn from_markdown(path: Option<PathBuf>, text: &str) -> Result<Document, String> {
        let (doc, source) = markdown::parse(&markdown::schema(), text)?;
        let state = state(doc)?;
        let synced = state.doc().clone();
        let stamp = path.as_deref().and_then(Stamp::of);
        let mut inner = Inner { path: None, source, synced, synced_text: text.to_owned(), stamp, theirs: None, site: None };
        inner.set_path(path);
        let inner = Arc::new(Mutex::new(inner));
        // Images are found from the document's folder, whichever file it
        // shows, and where its site serves them.
        let resolve: views::Resolve = {
            let inner = inner.clone();
            Arc::new(move |src: &str| {
                let (path, site) = {
                    let inner = inner.lock().unwrap_or_else(|e| e.into_inner());
                    (inner.path.clone().and_then(|p| std::path::absolute(p).ok()), inner.site.clone())
                };
                if let Some(file) = site.and_then(|s| s.image_file(path.as_deref(), src)) {
                    return views::file_url(&file);
                }
                views::resolve(src, path.as_deref().and_then(Path::parent))
            })
        };
        Ok(Document { session: EditorSession::new(state, views::node_views(resolve)), inner })
    }

    /// Reads `path`; a file that does not exist yet opens empty.
    pub fn open(path: PathBuf) -> Result<Document, String> {
        let text = read(&path)?;
        Document::from_markdown(Some(path), &text)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Shows `text` from `path` (`None`: a new untitled document) in place
    /// of the current document, with fresh history.
    pub fn replace(&self, path: Option<PathBuf>, text: &str) -> Result<(), String> {
        let (doc, source) = markdown::parse(&markdown::schema(), text)?;
        let state = state(doc)?;
        let mut inner = self.lock();
        inner.synced = state.doc().clone();
        inner.stamp = path.as_deref().and_then(Stamp::of);
        inner.set_path(path);
        inner.source = source;
        inner.synced_text = text.to_owned();
        inner.theirs = None;
        drop(inner);
        self.session.update_state(state);
        Ok(())
    }

    /// Opens `path` in place of the current document.
    pub fn load(&self, path: PathBuf) -> Result<(), String> {
        let text = read(&path)?;
        self.replace(Some(path), &text)
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.lock().path.clone()
    }

    /// The file name, or "Untitled".
    pub fn title(&self) -> String {
        self.path()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Untitled".to_owned())
    }

    /// Whether the document differs from what was last read or written.
    pub fn is_dirty(&self) -> bool {
        let doc = self.session.state().doc().clone();
        let synced = self.lock().synced.clone();
        if doc.ptr_eq(&synced) {
            return false;
        }
        if doc.content().size() != synced.content().size() || doc.child_count() != synced.child_count() {
            return true;
        }
        (0..doc.child_count()).any(|i| {
            let (a, b) = (doc.child(i), synced.child(i));
            !a.ptr_eq(b) && a != b
        })
    }

    /// The document as Markdown, as a save would write it.
    pub fn markdown(&self) -> String {
        let doc = self.session.state().doc().clone();
        markdown::serialize(&doc, &self.lock().source).0
    }

    /// The selection (or the block at the cursor) and its lines in the
    /// Markdown a save writes.
    pub fn excerpt(&self) -> Option<Excerpt> {
        let state = self.session.state();
        let doc = state.doc().clone();
        let selection = state.selection();
        let (text, source) = markdown::serialize(&doc, &self.lock().source);
        let lines = block_lines(&doc, &source);
        let count = doc.child_count();
        let first = selection.resolved_from().index(0).min(count.checked_sub(1)?);
        let last = selection.resolved_to().index(0).min(count - 1);
        let line_of = |i: usize| lines[i];
        // Empty paragraphs are not written: take the nearest written block.
        let start = (first..=last).find_map(line_of).map(|l| l.0)?;
        let end = (first..=last).rev().find_map(line_of).map(|l| l.1)?;
        let text = if selection.empty() {
            text.lines().skip(start - 1).take(end + 1 - start).collect::<Vec<_>>().join("\n")
        } else {
            doc.text_between(selection.from(), selection.to(), Some("\n"), None)
        };
        Some(Excerpt { start, end, text })
    }

    /// The top-level blocks the selection touches (the block at the cursor
    /// when nothing is selected), the front matter left out: where they
    /// start and end.
    fn selected_range(&self) -> Option<(usize, usize)> {
        let state = self.session.state();
        let doc = state.doc();
        let end = doc.child_count().checked_sub(1)?;
        let selection = state.selection();
        let first = selection.resolved_from().index(0).min(end);
        let last = selection.resolved_to().index(0).min(end);
        let start_of = |index: usize| (0..index).map(|i| doc.child(i).node_size()).sum::<usize>();
        let from = start_of(first).max(front::end(doc).unwrap_or(0));
        let to = start_of(last + 1);
        (from < to).then_some((from, to))
    }

    /// Holds the blocks the selection touches for the AI's line, which
    /// shows in `room` points under them; whether there are any. Edits move
    /// them with the text, until [`Self::let_go`] or [`Self::put_reply`].
    pub fn hold_selection(&self, room: u32) -> bool {
        let range = self.selected_range();
        self.set_held(range.map(|(from, to)| Held { from, to, room, dim: false }));
        range.is_some()
    }

    /// Whether blocks are held. They are let go of when an edit takes them
    /// away, or another file opens.
    pub fn holds(&self) -> bool {
        ask::held(&self.session.state()).is_some()
    }

    /// Whether the selection is in the held blocks.
    pub fn selection_held(&self) -> bool {
        let held = ask::held(&self.session.state());
        held.zip(self.selected_range()).is_some_and(|(held, (from, to))| from >= held.from && to <= held.to)
    }

    /// Whether the held blocks are still as `asked`.
    pub fn unchanged(&self, asked: &Blocks) -> bool {
        let state = self.session.state();
        ask::held(&state).is_some_and(|held| held_nodes(state.doc(), held) == asked.nodes)
    }

    /// Changes the room under the held blocks.
    pub fn set_room(&self, room: u32) {
        if let Some(held) = ask::held(&self.session.state()) {
            self.set_held(Some(Held { room, ..held }));
        }
    }

    /// Dims the held blocks, as a reply would replace them, or not.
    pub fn set_dimmed(&self, dim: bool) {
        if let Some(held) = ask::held(&self.session.state()) {
            self.set_held(Some(Held { dim, ..held }));
        }
    }

    /// Lets go of the held blocks.
    pub fn let_go(&self) {
        self.set_held(None);
    }

    fn set_held(&self, held: Option<Held>) {
        let state = self.session.state();
        if ask::held(&state) == held {
            return;
        }
        let mut tr = state.tr();
        tr.set_meta(ask::SET, held.map_or(serde_json::Value::Null, Held::to_json));
        tr.set_meta("addToHistory", serde_json::Value::Bool(false));
        match state.apply(tr) {
            Ok(next) => self.session.update_state(next),
            Err(e) => log::warn!("{e:?}"),
        }
    }

    /// Where the held blocks are in the page: the top and the bottom, in
    /// the points of the editor's content layer. A line of text keeps its
    /// own air above it; a block with edges of its own (a heading's tight
    /// line, a code block's box) gets a little. `None` until they are laid
    /// out.
    pub fn held_box(&self) -> Option<(Points, Points)> {
        let state = self.session.state();
        let held = ask::held(&state)?;
        let first = self.session.node_rect(held.from)?;
        let last = self.session.node_rect(held.last(state.doc())?)?;
        let text = state
            .doc()
            .node_at(held.from)
            .is_some_and(|n| matches!(n.ty().name(), "paragraph" | "bulletList" | "orderedList" | "taskList"));
        let top = first.origin.y - Points(if text { 0.0 } else { 6.0 });
        Some((top, last.origin.y + last.size.height))
    }

    /// The held blocks as they are now, for the AI.
    pub fn held_blocks(&self) -> Option<Blocks> {
        let state = self.session.state();
        let (doc, held) = (state.doc(), ask::held(&state)?);
        let (text, source) = markdown::serialize(doc, &self.lock().source);
        let lines = block_lines(doc, &source);
        let first = doc.resolve(held.from).ok()?.index(0);
        let nodes = held_nodes(doc, held);
        let range = first..first + nodes.len();
        let start = range.clone().find_map(|i| lines[i]).map(|l| l.0);
        let end = range.rev().find_map(|i| lines[i]).map(|l| l.1);
        let (start, end, markdown) = match (start, end) {
            (Some(start), Some(end)) => {
                (start, end, text.lines().skip(start - 1).take(end + 1 - start).collect::<Vec<_>>().join("\n"))
            }
            _ => {
                let after = (0..first).rev().find_map(|i| lines[i]).map_or(0, |l| l.1);
                (after, after, String::new())
            }
        };
        Some(Blocks { nodes, start, end, markdown })
    }

    /// Puts `reply` (Markdown) in place of the held blocks, or after them
    /// with `below`, as one undoable step that lets go of them: what it put
    /// in is highlighted and the cursor goes to its end. Fails, changing
    /// nothing, when it would replace blocks that are no longer as `asked`.
    pub fn put_reply(&self, asked: &Blocks, reply: &str, below: bool) -> Result<(), String> {
        let state = self.session.state();
        let doc = state.doc().clone();
        let held = ask::held(&state).ok_or("The text the reply is about is gone")?;
        if !below && !self.unchanged(asked) {
            return Err("This text changed after you asked, so the reply did not replace it".to_owned());
        }
        let new = markdown::parse_blocks(&doc, reply)?;
        if new.is_empty() {
            return Err("There is nothing in the reply to put in".to_owned());
        }
        let start = if below { held.to } else { held.from };
        let mut tr = state.tr();
        tr.replace_with(start, held.to, Fragment::from(new.clone())).map_err(|e| format!("{e:?}"))?;
        let mut end = start;
        let ranges: Vec<serde_json::Value> = new
            .iter()
            .map(|n| {
                let from = end;
                end += n.node_size();
                serde_json::json!([from, end])
            })
            .collect();
        tr.set_meta(flash::SHOW, serde_json::Value::Array(ranges));
        tr.set_meta(ask::SET, serde_json::Value::Null);
        let caret = tr.doc().resolve(end).ok().and_then(|at| Selection::find_from(&at, -1, true));
        if let Some(caret) = caret {
            tr.set_selection(caret);
        }
        tr.scroll_into_view();
        let next = state.apply(tr).map_err(|e| format!("{e:?}"))?;
        self.session.update_state(next);
        Ok(())
    }

    /// Writes the document to its file.
    pub fn save(&self) -> Result<PathBuf, String> {
        let path = self.path().ok_or("the document has no file yet")?;
        self.save_to(path)
    }

    /// Writes the document to `path`, which becomes its file.
    pub fn save_to(&self, path: PathBuf) -> Result<PathBuf, String> {
        let conflict = || Err("The file changed on disk where you edited too: keep yours or take the file's".to_owned());
        let same_file = self.path().as_ref() == Some(&path);
        if same_file && self.lock().theirs.is_some() {
            return conflict();
        }
        // Another program wrote the file since we last looked: its changes
        // are merged in first, never written over.
        let known = self.lock().stamp;
        if same_file && known.is_some() && let Some(now) = Stamp::of(&path).filter(|now| Some(*now) != known) {
            let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if text == self.lock().synced_text {
                self.lock().stamp = Some(now);
            } else if self.merge(&text, now)? == DiskChange::Conflict {
                return conflict();
            }
        }
        let doc = self.session.state().doc().clone();
        let mut inner = self.lock();
        let (text, source) = markdown::serialize(&doc, &inner.source);
        // An unchanged document is not written again, so a file another
        // program is about to replace is left alone.
        if inner.path.as_ref() == Some(&path) && text == inner.synced_text && inner.stamp.is_some() {
            inner.synced = doc;
            inner.source = source;
            return Ok(path);
        }
        disk::write_atomic(&path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        inner.stamp = Stamp::of(&path);
        inner.set_path(Some(path.clone()));
        inner.source = source;
        inner.synced = doc;
        inner.synced_text = text;
        Ok(path)
    }

    /// Looks at the file. Call it every few hundred milliseconds: a change
    /// is taken in once the file has held still between two looks, which
    /// lets a writer that truncates and then writes finish.
    pub fn check_disk(&self, pending: &mut Option<Stamp>) -> DiskChange {
        let Some(path) = self.path() else { return DiskChange::None };
        // Edits undone while a conflict waited: nothing of ours is left.
        if self.lock().theirs.is_some() && !self.is_dirty() {
            return match self.take_theirs() {
                Ok(()) => DiskChange::Reloaded,
                Err(e) => {
                    log::error!("reloading {}: {e}", path.display());
                    DiskChange::None
                }
            };
        }
        let now = Stamp::of(&path);
        let known = self.lock().stamp;
        if now == known {
            *pending = None;
            return DiskChange::None;
        }
        let Some(now) = now else {
            return if known.is_some() { DiskChange::Removed } else { DiskChange::None };
        };
        if *pending != Some(now) {
            *pending = Some(now);
            return DiskChange::None;
        }
        *pending = None;
        let Ok(text) = fs::read_to_string(&path) else { return DiskChange::None };
        if text == self.lock().synced_text {
            let mut inner = self.lock();
            inner.stamp = Some(now);
            inner.theirs = None;
            return DiskChange::None;
        }
        let result = if self.is_dirty() { self.merge(&text, now) } else { self.apply_text(&text, Some(now)).map(|()| DiskChange::Reloaded) };
        result.unwrap_or_else(|e| {
            log::error!("reloading {}: {e}", path.display());
            DiskChange::None
        })
    }

    /// Merges the file's new `text` into a document with unsaved edits, at
    /// block level against the text both started from.
    fn merge(&self, text: &str, stamp: Stamp) -> Result<DiskChange, String> {
        let state = self.session.state();
        let doc = state.doc().clone();
        let schema = doc.ty().schema().clone();
        let base_text = self.lock().synced_text.clone();
        let (base, _) = markdown::parse(&schema, &base_text)?;
        let (theirs, source) = markdown::parse(&schema, text)?;
        let blocks = |d: &Node| d.content().iter().cloned().collect::<Vec<Node>>();
        let (base_blocks, mine_blocks, their_blocks) = (blocks(&base), blocks(&doc), blocks(&theirs));
        let Some(picks) = merge::merge3(&base_blocks, &mine_blocks, &their_blocks) else {
            let mut inner = self.lock();
            inner.theirs = Some(text.to_owned());
            inner.stamp = Some(stamp);
            return Ok(DiskChange::Conflict);
        };
        let merged: Vec<Node> = picks
            .iter()
            .map(|p| match *p {
                merge::Pick::Mine(i) => mine_blocks[i].clone(),
                merge::Pick::Theirs(i) => their_blocks[i].clone(),
            })
            .collect();
        let next = replace_blocks(&state, &merged, true)?;
        let mut inner = self.lock();
        // The file's text is now what the document started from; the
        // edits still to save are ours, written against its bytes.
        inner.source = source;
        inner.synced = theirs;
        inner.synced_text = text.to_owned();
        inner.stamp = Some(stamp);
        inner.theirs = None;
        drop(inner);
        if let Some(next) = next {
            self.session.update_state(next);
        }
        Ok(DiskChange::Merged)
    }

    pub fn has_conflict(&self) -> bool {
        self.lock().theirs.is_some()
    }

    /// The document's and the file's Markdown while they conflict.
    pub fn conflict(&self) -> Option<(String, String)> {
        let theirs = self.lock().theirs.clone()?;
        Some((self.markdown(), theirs))
    }

    /// Ends a conflict by writing the document over the file.
    pub fn keep_mine(&self) -> Result<PathBuf, String> {
        self.lock().theirs = None;
        self.save()
    }

    /// Ends a conflict by taking the file's text, as one undoable step.
    pub fn take_theirs(&self) -> Result<(), String> {
        let Some(text) = self.lock().theirs.take() else { return Ok(()) };
        let stamp = self.path().as_deref().and_then(Stamp::of);
        self.apply_text(&text, stamp)
    }

    /// Ends the highlight on blocks a reload changed.
    /// The top-level headings, in order.
    pub fn headings(&self) -> Vec<Heading> {
        let state = self.session.state();
        let mut pos = 0;
        let mut out = Vec::new();
        for node in state.doc().content().iter() {
            if node.ty().name() == "heading" {
                let level = node.attrs().get("level").and_then(serde_json::Value::as_u64).unwrap_or(1) as u8;
                out.push(Heading { level, text: node.text_content(), pos });
            }
            pos += node.node_size();
        }
        out
    }

    /// Applies `tr` with the view scrolled to its selection, keeping it
    /// out of the undo history when it changes no text.
    fn show(&self, state: &EditorState, mut tr: Transaction) {
        tr.scroll_into_view();
        if !tr.doc_changed() {
            tr.set_meta("addToHistory", serde_json::Value::Bool(false));
        }
        match state.apply(tr) {
            Ok(next) => self.session.update_state(next),
            Err(e) => log::warn!("{e:?}"),
        }
    }

    /// Selects `from..to` and scrolls to it; a selection in the front
    /// matter goes after it ([`front`]).
    pub fn select(&self, from: usize, to: usize) {
        self.select_in(from, to, false);
    }

    /// Selects `from..to`, in the front matter too when `enter` (showing
    /// its text).
    fn select_in(&self, from: usize, to: usize, enter: bool) {
        let state = self.session.state();
        let mut tr = state.tr();
        tr.set_selection(TextSelection::create(state.doc(), from, Some(to)));
        if enter {
            tr.set_meta(front::EDIT, serde_json::Value::Bool(true));
        }
        self.show(&state, tr);
    }

    /// Puts the cursor at the start of the heading whose block starts at
    /// `pos`.
    pub fn go_to_heading(&self, pos: usize) {
        self.select(pos + 1, pos + 1);
    }

    /// Goes to line `line` (from 1) of the Markdown, selecting `needle`
    /// there when it is in that block: the occurrence on that line, as the
    /// lines before it in the block count them.
    pub fn go_to_line(&self, line: usize, needle: &str) {
        let state = self.session.state();
        let doc = state.doc().clone();
        let (text, source) = markdown::serialize(&doc, &self.lock().source);
        let lines = block_lines(&doc, &source);
        let index = lines
            .iter()
            .position(|l| l.is_some_and(|(_, end)| end >= line))
            .unwrap_or(doc.child_count().saturating_sub(1));
        let start: usize = (0..index).map(|i| doc.child(i).node_size()).sum();
        let end = start + doc.child(index).node_size();
        let (first_line, _) = lines[index].unwrap_or((line, line));
        let fold = !needle.chars().any(char::is_uppercase);
        let before: String = text.lines().skip(first_line - 1).take(line.saturating_sub(first_line)).collect::<Vec<_>>().join("\n");
        let before = if fold { before.to_lowercase() } else { before };
        let wanted = if fold { needle.to_lowercase() } else { needle.to_owned() };
        let skip = if wanted.is_empty() { 0 } else { before.matches(&wanted).count() };
        let found: Vec<(usize, usize)> =
            if needle.is_empty() { Vec::new() } else { find::matches(&doc, needle).into_iter().filter(|&(f, t)| f >= start && t <= end).collect() };
        // A line of the front matter shows it as text.
        match found.get(skip).or(found.last()) {
            Some(&(from, to)) => self.select_in(from, to, true),
            None => self.select_in(start + 1, start + 1, true),
        }
    }

    /// Highlights `query` (nothing when empty), the match at or after the
    /// cursor current. What is not there as typed is looked for by how it is
    /// typed on a keyboard and then misspelled, unless `exact`.
    pub fn find(&self, query: &str, exact: bool) {
        let state = self.session.state();
        let from = state.selection().from();
        let mut tr = state.tr();
        tr.set_meta(find::SET, serde_json::json!({ "query": query, "from": from, "exact": exact }));
        tr.set_meta("addToHistory", serde_json::Value::Bool(false));
        if let Ok(next) = state.apply(tr) {
            self.session.update_state(next);
        }
    }

    /// The current match (from 1) and how many there are.
    pub fn find_status(&self) -> (Option<usize>, usize) {
        let found = find::found(&self.session.state());
        (found.current.map(|c| c + 1), found.matches.len())
    }

    /// Whether what is found is only close to what was asked for.
    pub fn find_is_near(&self) -> bool {
        find::found(&self.session.state()).how == Closeness::Near
    }

    /// Makes the next (or previous) match current, selects it and scrolls
    /// to it.
    pub fn find_step(&self, forward: bool) {
        let state = self.session.state();
        let found = find::found(&state);
        let count = found.matches.len();
        if count == 0 {
            return;
        }
        let next = match found.current {
            Some(c) if forward => (c + 1) % count,
            Some(c) => (c + count - 1) % count,
            None => 0,
        };
        self.find_select(&state, state.tr(), &found.query, next, found.matches[next]);
    }

    fn find_select(&self, state: &EditorState, mut tr: Transaction, query: &str, index: usize, (from, to): (usize, usize)) {
        tr.set_meta(find::SET, serde_json::json!({ "query": query, "current": index }));
        tr.set_selection(TextSelection::create(tr.doc(), from, Some(to)));
        // A match in the front matter shows it as text.
        tr.set_meta(front::EDIT, serde_json::Value::Bool(true));
        self.show(state, tr);
    }

    /// Replaces the current match with `with` and makes the next one
    /// current; false when there is none. Only text as typed is replaced.
    pub fn replace_current(&self, with: &str) -> bool {
        let state = self.session.state();
        let found = find::found(&state);
        let Some(current) = found.current.filter(|_| found.how == Closeness::Literal) else { return false };
        let (from, to) = found.matches[current];
        let mut tr = state.tr();
        tr.insert_text(with, Some(from), Some(to));
        let rest = find::matches(tr.doc(), &found.query);
        let after = tr.mapping.map(to, 1);
        match rest.iter().position(|&(f, _)| f >= after).or(if rest.is_empty() { None } else { Some(0) }) {
            Some(next) => {
                tr.set_meta(find::SET, serde_json::json!({ "query": found.query, "current": next }));
                let (f, t) = rest[next];
                tr.set_selection(TextSelection::create(tr.doc(), f, Some(t)));
                tr.set_meta(front::EDIT, serde_json::Value::Bool(true));
                self.show(&state, tr);
            }
            None => self.show(&state, tr),
        }
        true
    }

    /// Replaces every match with `with` as one undoable step; how many. Only
    /// text as typed is replaced.
    pub fn replace_all(&self, with: &str) -> usize {
        let state = self.session.state();
        let found = find::found(&state);
        if found.matches.is_empty() || found.how != Closeness::Literal {
            return 0;
        }
        let mut tr = state.tr();
        for &(from, to) in found.matches.iter().rev() {
            tr.insert_text(with, Some(from), Some(to));
        }
        self.show(&state, tr);
        found.matches.len()
    }

    /// Whether the caret is in a table.
    pub fn in_table(&self) -> bool {
        let state = self.session.state();
        let head = state.selection().resolved_head();
        (1..=head.depth).any(|d| head.node(d).ty().name() == "table")
    }

    /// Turns focus mode on or off; whether it is on now.
    pub fn toggle_focus_mode(&self) -> bool {
        let state = self.session.state();
        let on = !focus::is_on(&state);
        let mut tr = state.tr();
        tr.set_meta(focus::SET, serde_json::Value::Bool(on));
        tr.set_meta("addToHistory", serde_json::Value::Bool(false));
        if let Ok(next) = state.apply(tr) {
            self.session.update_state(next);
        }
        on
    }

    /// The Markdown around the caret, outermost first: `> · - · ## · **`.
    pub fn syntax_at_caret(&self) -> String {
        let state = self.session.state();
        let head = state.selection().resolved_head();
        let mut parts: Vec<String> = Vec::new();
        for depth in 1..=head.depth {
            let node = head.node(depth);
            let attr = |name: &str| node.attrs().get(name).cloned().unwrap_or(serde_json::Value::Null);
            let part = match node.ty().name() {
                "heading" => format!("{} Heading {}", "#".repeat(attr("level").as_u64().unwrap_or(1) as usize), attr("level")),
                "blockquote" => "> Quote".to_owned(),
                "bulletList" => "- List".to_owned(),
                "orderedList" => "1. List".to_owned(),
                "taskList" => "- [ ] Tasks".to_owned(),
                "codeBlock" => match attr("language").as_str() {
                    Some(lang) if !lang.is_empty() => format!("```{lang}"),
                    _ => "``` Code".to_owned(),
                },
                "table" => "| Table |".to_owned(),
                markdown::RAW_BLOCK => match attr("kind").as_str() {
                    Some("math") => "$$ Math".to_owned(),
                    Some("frontMatter") => "--- Front matter".to_owned(),
                    Some("html") => "<> HTML".to_owned(),
                    Some("footnote") => "[^] Footnote".to_owned(),
                    Some("definition") => "[]: Link definition".to_owned(),
                    Some("shortcode") => "{{ }} Shortcode".to_owned(),
                    Some("summary") => "<!--more--> Summary divider".to_owned(),
                    _ => "Source".to_owned(),
                },
                _ => continue,
            };
            parts.push(part);
        }
        let marks = state.stored_marks().map(<[_]>::to_vec).unwrap_or_else(|| head.marks());
        for mark in marks {
            let attr = |name: &str| mark.attrs().get(name).and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
            parts.push(match mark.ty().name() {
                "bold" => "**Bold**".to_owned(),
                "italic" => "*Italic*".to_owned(),
                "strike" => "~~Strike~~".to_owned(),
                "code" => "`Code`".to_owned(),
                "link" => format!("[Link]({})", attr("href")),
                markdown::RAW_INLINE => match attr("kind").as_str() {
                    "math" => "$Math$".to_owned(),
                    "footnote" => "[^Footnote]".to_owned(),
                    "shortcode" => "{{ }} Shortcode".to_owned(),
                    _ => "Source".to_owned(),
                },
                _ => continue,
            });
        }
        parts.join(" · ")
    }

    /// Puts an image of `src` (a link, a path relative to the document) at
    /// the cursor.
    pub fn insert_image(&self, src: &str, alt: &str) -> Result<(), String> {
        let state = self.session.state();
        let schema = state.doc().ty().schema().clone();
        let attrs = [("src".to_owned(), serde_json::Value::from(src)), ("alt".to_owned(), serde_json::Value::from(alt))].into_iter().collect();
        let node = schema.node("image", Some(attrs), Fragment::empty(), Vec::new()).map_err(|e| format!("{e:?}"))?;
        let mut tr = state.tr();
        tr.replace_selection_with(node, false);
        self.show(&state, tr);
        Ok(())
    }

    /// The blog the document's file is part of.
    pub fn site(&self) -> Option<Site> {
        self.lock().site.clone()
    }

    /// Looks for the document's site again: a site's files may have come
    /// or gone since the file was opened.
    pub fn find_site(&self) -> Option<Site> {
        let mut inner = self.lock();
        inner.site = inner.path.as_deref().and_then(Site::of);
        inner.site.clone()
    }

    /// The front matter the document starts with.
    pub fn front_matter(&self) -> Option<FrontMatter> {
        let state = self.session.state();
        let first = state.doc().maybe_child(0)?;
        if !front::is_front_matter(first) {
            return None;
        }
        FrontMatter::parse(&first.text_content())
    }

    /// The front matter node at the top of the document, if any.
    pub fn front_matter_node(&self) -> Option<Node> {
        let state = self.session.state();
        state.doc().maybe_child(0).filter(|n| front::is_front_matter(n)).cloned()
    }

    /// The front matter's text as the document has it, empty when it has
    /// none.
    pub fn front_matter_text(&self) -> String {
        self.front_matter_node().map(|n| n.text_content()).unwrap_or_default()
    }

    /// Makes `front_matter` the document's, in place of the one it has or
    /// at its top, as one undoable step. Front matter already there keeps
    /// its node, whose text changes, so its fields stay as they are.
    pub fn set_front_matter(&self, front_matter: &FrontMatter) -> Result<(), String> {
        let state = self.session.state();
        let doc = state.doc().clone();
        let text = front_matter.text();
        let language = match front_matter.format {
            crate::blog::frontmatter::Format::Yaml => "yaml",
            crate::blog::frontmatter::Format::Toml => "toml",
        };
        let mut tr = state.tr();
        match doc.maybe_child(0).filter(|n| front::is_front_matter(n)) {
            Some(old) if old.text_content() == text => return Ok(()),
            Some(old) if old.attrs().get("language").and_then(serde_json::Value::as_str) == Some(language) => {
                let end = old.node_size() - 1;
                if text.is_empty() {
                    tr.delete(1, end).map_err(|e| format!("{e:?}"))?;
                } else {
                    tr.replace_with(1, end, Fragment::from(doc.ty().schema().text(&text, Vec::new()))).map_err(|e| format!("{e:?}"))?;
                }
            }
            old => {
                let node = raw_node(doc.ty().schema(), raw_kind::FRONT_MATTER, Some(language), &text)?;
                let end = old.map_or(0, Node::node_size);
                tr.replace_with(0, end, Fragment::from(node)).map_err(|e| format!("{e:?}"))?;
            }
        }
        let next = state.apply(tr).map_err(|e| format!("{e:?}"))?;
        self.session.update_state(next);
        Ok(())
    }

    /// Whether the caret is in the front matter's text.
    pub fn in_front_matter(&self) -> bool {
        let state = self.session.state();
        front::end(state.doc()).is_some_and(|end| {
            let selection = state.selection();
            !selection.is_all() && selection.from() >= 1 && selection.to() < end
        })
    }

    /// Shows the front matter as text with the caret on its first key's
    /// line, making `empty` the document's first when it has none.
    pub fn edit_front_matter(&self, empty: impl FnOnce() -> FrontMatter) -> Result<(), String> {
        if front::end(self.session.state().doc()).is_none() {
            self.set_front_matter(&empty())?;
        }
        let state = self.session.state();
        let text = state.doc().child(0).text_content();
        // After the opening fence.
        let line = text.find('\n').map_or(text.chars().count(), |at| text[..at].chars().count() + 1);
        self.select_in(1 + line, 1 + line, true);
        Ok(())
    }

    /// Puts the caret in the text after the front matter, where it shows
    /// as fields again.
    pub fn leave_front_matter(&self) {
        if let Some(start) = front::body_start(self.session.state().doc()) {
            self.select(start, start);
        }
    }

    /// Puts `nodes` after the top-level block the caret is in (in its
    /// place when it is an empty paragraph), with the caret `offset` into
    /// the text of `nodes[index]`.
    fn put_after_caret(&self, nodes: Vec<Node>, index: usize, offset: usize) -> Result<(), String> {
        let state = self.session.state();
        let doc = state.doc().clone();
        let count = doc.child_count();
        let at = state.selection().resolved_from().index(0).min(count.saturating_sub(1));
        let start: usize = (0..at).map(|i| doc.child(i).node_size()).sum();
        let block = doc.maybe_child(at);
        let (from, to) = match block {
            Some(b) if is_empty_paragraph(b) => (start, start + b.node_size()),
            Some(b) => (start + b.node_size(), start + b.node_size()),
            None => (0, 0),
        };
        let caret = from + nodes[..index].iter().map(Node::node_size).sum::<usize>() + 1 + offset;
        let mut tr = state.tr();
        tr.replace_with(from, to, Fragment::from(nodes)).map_err(|e| format!("{e:?}"))?;
        tr.set_selection(TextSelection::create(tr.doc(), caret, None));
        self.show(&state, tr);
        Ok(())
    }

    fn empty_paragraph(&self) -> Result<Node, String> {
        let state = self.session.state();
        state.doc().ty().schema().node("paragraph", None, Fragment::empty(), Vec::new()).map_err(|e| format!("{e:?}"))
    }

    /// Puts the summary divider `marker` after the block the caret is in,
    /// and the caret in a new paragraph under it.
    pub fn insert_summary(&self, marker: &str) -> Result<(), String> {
        let state = self.session.state();
        let schema = state.doc().ty().schema().clone();
        let divider = raw_node(&schema, raw_kind::SUMMARY, Some("html"), marker)?;
        self.put_after_caret(vec![divider, self.empty_paragraph()?], 1, 0)
    }

    /// Puts in a template tag from its snippet, where `|` marks the caret
    /// and a line of `|` alone the content of a paired tag. A tag alone
    /// goes in the line of text at the caret; one put in an empty line,
    /// or a paired one, takes lines of its own.
    pub fn insert_tag(&self, snippet: &str) -> Result<(), String> {
        let state = self.session.state();
        let schema = state.doc().ty().schema().clone();
        let tag = |text: &str| raw_node(&schema, raw_kind::SHORTCODE, None, text);
        if let Some((open, close)) = snippet.split_once("\n|\n") {
            return self.put_after_caret(vec![tag(open)?, self.empty_paragraph()?, tag(close)?], 1, 0);
        }
        let offset = snippet.find('|').unwrap_or(snippet.len());
        let text = snippet.replacen('|', "", 1);
        let from = state.selection().resolved_from();
        let in_text = from.parent().ty().name() == "paragraph" && from.parent().content().size() > 0;
        if !in_text {
            return self.put_after_caret(vec![tag(&text)?], 0, offset);
        }
        let mark = schema
            .mark(RAW_INLINE, Some([("kind".to_owned(), serde_json::Value::from(raw_kind::SHORTCODE))].into_iter().collect()))
            .map_err(|e| format!("{e:?}"))?;
        let (start, end) = (state.selection().from(), state.selection().to());
        let mut tr = state.tr();
        tr.replace_with(start, end, Fragment::from(schema.text(&text, vec![mark]))).map_err(|e| format!("{e:?}"))?;
        tr.set_selection(TextSelection::create(tr.doc(), start + text[..offset].chars().count(), None));
        self.show(&state, tr);
        Ok(())
    }

    /// Puts the inline Markdown `markdown` (a link) at the caret, in a
    /// line of text.
    pub fn insert_inline(&self, markdown: &str) -> Result<(), String> {
        let state = self.session.state();
        let doc = state.doc().clone();
        let from = state.selection().resolved_from();
        if !matches!(from.parent().ty().name(), "paragraph" | "heading") {
            return Err("Put the cursor in a line of text first".to_owned());
        }
        let blocks = markdown::parse_blocks(&doc, markdown)?;
        let inline: Vec<Node> = match blocks.first() {
            Some(p) if p.ty().name() == "paragraph" => p.content().iter().cloned().collect(),
            // A paragraph of tags alone reads as a raw block: its text, raw.
            Some(raw) if raw.ty().name() == RAW_BLOCK => {
                let schema = doc.ty().schema();
                let mark = schema
                    .mark(RAW_INLINE, Some([("kind".to_owned(), serde_json::Value::from(raw_kind::SHORTCODE))].into_iter().collect()))
                    .map_err(|e| format!("{e:?}"))?;
                vec![schema.text(&raw.text_content(), vec![mark])]
            }
            _ => return Err("Nothing to put in".to_owned()),
        };
        let size: usize = inline.iter().map(Node::node_size).sum();
        let (start, end) = (state.selection().from(), state.selection().to());
        let mut tr = state.tr();
        tr.replace_with(start, end, Fragment::from(inline)).map_err(|e| format!("{e:?}"))?;
        tr.set_selection(TextSelection::create(tr.doc(), start + size, None));
        self.show(&state, tr);
        Ok(())
    }

    /// Puts the caret at the end of the text, in a new paragraph when the
    /// document ends with something else (a new post's front matter).
    pub fn start_writing(&self) {
        let state = self.session.state();
        let doc = state.doc().clone();
        let count = doc.child_count();
        let mut tr = state.tr();
        let ends_in_text = count > 0 && doc.child(count - 1).ty().name() == "paragraph";
        if !ends_in_text && let Ok(paragraph) = self.empty_paragraph() {
            let size = doc.content().size();
            if let Err(e) = tr.replace_with(size, size, Fragment::from(paragraph)) {
                log::warn!("{e:?}");
            }
        }
        let end = tr.doc().content().size().saturating_sub(1);
        tr.set_selection(TextSelection::create(tr.doc(), end, None));
        tr.set_meta("addToHistory", serde_json::Value::Bool(false));
        self.show(&state, tr);
    }

    /// The document's word count and reading time in minutes, counting
    /// directly over prose text nodes without allocating a concatenated copy.
    pub fn word_stats(&self) -> (usize, usize) {
        fn walk(node: &Node, counter: &mut crate::blog::WordCounter) {
            if node.ty().name() == RAW_BLOCK {
                return;
            }
            if let Some(text) = node.text() {
                if !node.marks().iter().any(|m| m.ty.name() == RAW_INLINE) {
                    counter.push(text);
                }
                return;
            }
            for child in node.content().iter() {
                walk(child, counter);
            }
            counter.break_word();
        }
        let state = self.session.state();
        let mut counter = crate::blog::WordCounter::default();
        walk(state.doc(), &mut counter);
        counter.finish()
    }

    /// The document's prose: its text without front matter, tags and
    /// other raw source, for counting words.
    pub fn prose(&self) -> String {
        fn walk(node: &Node, out: &mut String) {
            if node.ty().name() == RAW_BLOCK {
                return;
            }
            if let Some(text) = node.text() {
                if !node.marks().iter().any(|m| m.ty.name() == RAW_INLINE) {
                    out.push_str(text);
                }
                return;
            }
            for child in node.content().iter() {
                walk(child, out);
            }
            // Blocks end with a break, so their words stay apart.
            out.push('\n');
        }
        let state = self.session.state();
        let mut out = String::new();
        walk(state.doc(), &mut out);
        out
    }

    pub fn clear_flash(&self) {
        let state = self.session.state();
        if !flash::shown(&state) {
            return;
        }
        let mut tr = state.tr();
        tr.set_meta(flash::CLEAR, serde_json::Value::Bool(true));
        tr.set_meta("addToHistory", serde_json::Value::Bool(false));
        if let Ok(next) = state.apply(tr) {
            self.session.update_state(next);
        }
    }

    /// Takes in text edited as source: the blocks that differ from it are
    /// replaced in one undoable step. Saving writes the changed blocks as
    /// they were typed.
    pub fn apply_source(&self, text: &str) -> Result<(), String> {
        self.apply_text(text, None)
    }

    /// Replaces the blocks that differ from `text` in one undoable step,
    /// keeping the cursor where the text around it did not change. With a
    /// stamp, `text` is the file's new content, and the blocks it changed
    /// are highlighted for a moment.
    fn apply_text(&self, text: &str, stamp: Option<Stamp>) -> Result<(), String> {
        let state = self.session.state();
        let old = state.doc().clone();
        let (new, mut source) = markdown::parse(old.ty().schema(), text)?;
        let blocks: Vec<Node> = new.content().iter().cloned().collect();
        let next = replace_blocks(&state, &blocks, stamp.is_some())?;
        // The source map points at the nodes the editor now holds.
        source.retarget(next.as_ref().map_or(&old, |n| n.doc()));
        let mut inner = self.lock();
        inner.source = source;
        if let Some(stamp) = stamp {
            if let Some(next) = &next {
                inner.synced = next.doc().clone();
            }
            inner.synced_text = text.to_owned();
            inner.stamp = Some(stamp);
            inner.theirs = None;
        }
        drop(inner);
        if let Some(next) = next {
            self.session.update_state(next);
        }
        Ok(())
    }
}

/// `state` with its top-level blocks made `new`, in one undoable step that
/// replaces only the stretch between their common ends; `None` when they
/// are the same. `flash` highlights the replaced stretch.
fn replace_blocks(state: &EditorState, new: &[Node], flash: bool) -> Result<Option<EditorState>, String> {
    let old = state.doc();
    let (old_count, new_count) = (old.child_count(), new.len());
    let prefix = (0..old_count.min(new_count)).take_while(|&i| old.child(i) == &new[i]).count();
    let suffix = (0..(old_count - prefix).min(new_count - prefix))
        .take_while(|&i| old.child(old_count - 1 - i) == &new[new_count - 1 - i])
        .count();
    let from: usize = (0..prefix).map(|i| old.child(i).node_size()).sum();
    let to: usize = from + (prefix..old_count - suffix).map(|i| old.child(i).node_size()).sum::<usize>();
    let middle = &new[prefix..new_count - suffix];
    if from == to && middle.is_empty() {
        return Ok(None);
    }
    let mut tr = state.tr();
    tr.replace_with(from, to, Fragment::from(middle.to_vec())).map_err(|e| format!("{e:?}"))?;
    tr.set_meta("marknext:reload", serde_json::Value::Bool(true));
    if flash {
        let mut at = from;
        let ranges: Vec<serde_json::Value> = middle
            .iter()
            .map(|n| {
                let range = serde_json::json!([at, at + n.node_size()]);
                at += n.node_size();
                range
            })
            .collect();
        tr.set_meta(flash::SHOW, serde_json::Value::Array(ranges));
    }
    state.apply(tr).map(Some).map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case {
        dir: PathBuf,
        path: PathBuf,
        doc: Document,
    }

    impl Drop for Case {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn case(name: &str, text: &str) -> Case {
        let dir = std::env::temp_dir().join(format!("marknext-doc-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        fs::write(&path, text).unwrap();
        let doc = Document::open(path.clone()).unwrap();
        Case { dir, path, doc }
    }

    /// Another program writes the file; the next looks take it in.
    fn written_elsewhere(case: &Case, text: &str) -> DiskChange {
        disk::write_atomic(&case.path, text.as_bytes()).unwrap();
        let mut pending = None;
        for _ in 0..3 {
            let change = case.doc.check_disk(&mut pending);
            if change != DiskChange::None {
                return change;
            }
        }
        DiskChange::None
    }

    #[test]
    fn edits_to_other_blocks_merge() {
        let case = case("merge", "# A\n\nb\n\nc\n");
        case.doc.apply_source("# A\n\nB mine\n\nc\n").unwrap();
        assert_eq!(written_elsewhere(&case, "# A\n\nb\n\nc theirs\n"), DiskChange::Merged);
        assert_eq!(case.doc.markdown(), "# A\n\nB mine\n\nc theirs\n");
        assert!(case.doc.is_dirty());
        case.doc.save().unwrap();
        assert_eq!(fs::read_to_string(&case.path).unwrap(), "# A\n\nB mine\n\nc theirs\n");
    }

    #[test]
    fn edits_to_one_block_conflict_until_a_side_is_chosen() {
        let case = case("conflict", "# A\n\nb\n");
        case.doc.apply_source("# A\n\nmine\n").unwrap();
        assert_eq!(written_elsewhere(&case, "# A\n\ntheirs\n"), DiskChange::Conflict);
        // Nothing is written over the file while it waits.
        assert!(case.doc.save().is_err());
        assert_eq!(fs::read_to_string(&case.path).unwrap(), "# A\n\ntheirs\n");
        let (mine, theirs) = case.doc.conflict().unwrap();
        assert_eq!((mine.as_str(), theirs.as_str()), ("# A\n\nmine\n", "# A\n\ntheirs\n"));
        case.doc.take_theirs().unwrap();
        assert_eq!(case.doc.markdown(), "# A\n\ntheirs\n");
        assert!(!case.doc.is_dirty());
        assert!(case.doc.conflict().is_none());
    }

    #[test]
    fn keeping_mine_writes_over_the_file() {
        let case = case("keep", "# A\n\nb\n");
        case.doc.apply_source("# A\n\nmine\n").unwrap();
        assert_eq!(written_elsewhere(&case, "# A\n\ntheirs\n"), DiskChange::Conflict);
        case.doc.keep_mine().unwrap();
        assert_eq!(fs::read_to_string(&case.path).unwrap(), "# A\n\nmine\n");
        assert!(!case.doc.is_dirty());
    }

    #[test]
    fn a_clean_reload_highlights_the_changed_blocks_and_undoes() {
        let case = case("flash", "# A\n\nb\n\nc\n");
        assert_eq!(written_elsewhere(&case, "# A\n\nb changed\n\nc\n"), DiskChange::Reloaded);
        let state = case.doc.session.state();
        assert!(flash::shown(&state));
        case.doc.clear_flash();
        assert!(!flash::shown(&case.doc.session.state()));
        assert_eq!(case.doc.markdown(), "# A\n\nb changed\n\nc\n");
        // The reload is one step back.
        case.doc.session.run(&markdown::command("undo", &serde_json::Value::Null).unwrap());
        assert_eq!(case.doc.markdown(), "# A\n\nb\n\nc\n");
    }
}

#[cfg(test)]
mod block_tests {
    use super::*;
    use nsh_base::rich_editor::state::TextSelection;

    fn doc(text: &str) -> Document {
        Document::from_markdown(None, text).unwrap()
    }

    /// Puts the cursor inside the top-level block `index`.
    fn cursor_in(document: &Document, index: usize) {
        let state = document.session.state();
        let pos = (0..index).map(|i| state.doc().child(i).node_size()).sum::<usize>() + 1;
        let mut tr = state.tr();
        tr.set_selection(TextSelection::create(state.doc(), pos, None));
        document.session.update_state(state.apply(tr).unwrap());
    }

    /// The top-level block `index`, held and given to the AI.
    fn asked(document: &Document, index: usize) -> Blocks {
        cursor_in(document, index);
        assert!(document.hold_selection(40));
        document.held_blocks().unwrap()
    }

    #[test]
    fn twin_paragraphs_get_their_own_lines() {
        let document = doc("same\n\nsame\n");
        let blocks = asked(&document, 1);
        assert_eq!((blocks.start, blocks.end, blocks.markdown.as_str()), (3, 3, "same"));
        assert_eq!(document.excerpt().unwrap().start, 3);
    }

    /// The text right before the cursor.
    fn before_cursor(document: &Document) -> String {
        let state = document.session.state();
        let head = state.selection().resolved_head();
        state.doc().text_between(head.start(head.depth), state.selection().head(), None, None)
    }

    #[test]
    fn a_reply_replaces_its_blocks_and_undoes_in_one_step() {
        let text = "# A\n\nold text\n\nend\n";
        let document = doc(text);
        let blocks = asked(&document, 1);
        document.put_reply(&blocks, "new *text*\n\nand more", false).unwrap();
        assert_eq!(document.markdown(), "# A\n\nnew *text*\n\nand more\n\nend\n");
        assert_eq!(before_cursor(&document), "and more");
        assert!(!document.holds() && flash::shown(&document.session.state()));
        document.session.run(&markdown::command("undo", &serde_json::Value::Null).unwrap());
        assert_eq!(document.markdown(), text);
    }

    #[test]
    fn a_reply_goes_below_its_blocks() {
        let document = doc("one\n\ntwo\n");
        let blocks = asked(&document, 0);
        document.put_reply(&blocks, "summary", true).unwrap();
        assert_eq!(document.markdown(), "one\n\nsummary\n\ntwo\n");
        assert_eq!(before_cursor(&document), "summary");
    }

    #[test]
    fn an_empty_line_says_where_it_is_and_takes_the_reply() {
        let document = doc("# A\n\n- first\n- second\n");
        document.start_writing();
        let at = document.session.state().doc().child_count() - 1;
        let blocks = asked(&document, at);
        assert_eq!((blocks.start, blocks.end, blocks.markdown.as_str()), (4, 4, ""));
        document.put_reply(&blocks, "next", false).unwrap();
        assert_eq!(document.markdown(), "# A\n\n- first\n- second\n\nnext\n");

        let empty = doc("");
        let blocks = asked(&empty, 0);
        assert_eq!((blocks.start, blocks.markdown.as_str()), (0, ""));
        empty.put_reply(&blocks, "# Hello", false).unwrap();
        assert_eq!(empty.markdown(), "# Hello\n");
    }

    #[test]
    fn reference_links_in_a_reply_use_the_documents_definitions() {
        let document = doc("old [link][r]\n\n[r]: https://example.com\n");
        let blocks = asked(&document, 0);
        document.put_reply(&blocks, "nouveau [lien][r]", false).unwrap();
        assert_eq!(document.markdown(), "nouveau [lien][r]\n\n[r]: https://example.com\n");
    }

    fn selected(document: &Document) -> String {
        let state = document.session.state();
        let selection = state.selection();
        state.doc().text_between(selection.from(), selection.to(), None, None)
    }

    #[test]
    fn find_steps_through_matches_and_replaces_them() {
        let document = doc("# Cats\n\nOne cat, two cats.\n\nNo dogs.\n");
        document.find("cat", true);
        assert_eq!(document.find_status(), (Some(1), 3));
        document.find_step(true);
        assert_eq!((document.find_status(), selected(&document).as_str()), ((Some(2), 3), "cat"));
        document.find_step(false);
        document.find_step(false);
        assert_eq!(document.find_status(), (Some(3), 3));
        assert!(document.replace_current("dog"));
        assert_eq!(document.markdown(), "# Cats\n\nOne cat, two dogs.\n\nNo dogs.\n");
        assert_eq!(document.find_status(), (Some(1), 2));
        assert_eq!(document.replace_all("bird"), 2);
        assert_eq!(document.markdown(), "# birds\n\nOne bird, two dogs.\n\nNo dogs.\n");
        assert_eq!(document.find_status(), (None, 0));
        // One step back.
        document.session.run(&markdown::command("undo", &serde_json::Value::Null).unwrap());
        assert_eq!(document.markdown(), "# Cats\n\nOne cat, two dogs.\n\nNo dogs.\n");
        document.find("", true);
        assert_eq!(document.find_status(), (None, 0));
    }

    #[test]
    fn only_text_as_typed_is_replaced() {
        let document = doc("AI 爱 AI\n");
        document.find("AI", true);
        assert!(document.replace_current("x") && document.replace_current("x"));
        assert!(!document.replace_current("x"));
        // Found by its sound, which is for looking only.
        document.find("ai", false);
        assert_eq!(document.find_status(), (Some(1), 1));
        assert!(!document.replace_current("x"));
        assert_eq!(document.replace_all("x"), 0);
        assert_eq!(document.markdown(), "x 爱 x\n");
        document.find("ai", true);
        assert_eq!(document.find_status(), (None, 0));
    }

    #[test]
    fn going_to_a_line_selects_the_match_on_it() {
        let document = doc("# A\n\n- one x\n- two x\n- three x\n\nlast\n");
        document.go_to_line(4, "x");
        let state = document.session.state();
        let from = state.selection().from();
        assert_eq!(selected(&document), "x");
        assert_eq!(state.doc().text_between(from - 4, from, None, None), "two ");
        document.go_to_line(7, "");
        assert_eq!(document.session.state().selection().resolved_from().index(0), 2);
        assert_eq!(document.headings(), vec![Heading { level: 1, text: "A".into(), pos: 0 }]);
    }

    #[test]
    fn the_caret_says_what_markdown_it_is_in() {
        let document = doc("> - ## A **b** [cd](u)\n");
        let state = document.session.state();
        let at = find::matches(state.doc(), "b")[0].0 + 1;
        document.select(at, at);
        assert_eq!(document.syntax_at_caret(), "> Quote · - List · ## Heading 2 · **Bold**");
        let at = find::matches(state.doc(), "cd")[0].0 + 1;
        document.select(at, at);
        assert_eq!(document.syntax_at_caret(), "> Quote · - List · ## Heading 2 · [Link](u)");
    }

    #[test]
    fn focus_mode_dims_the_other_blocks_and_images_go_in() {
        let document = doc("one\n\ntwo\n");
        assert!(document.toggle_focus_mode());
        assert!(!document.toggle_focus_mode());
        cursor_in(&document, 1);
        document.insert_image("assets/x.png", "x").unwrap();
        assert!(document.markdown().contains("![x](assets/x.png)"), "{}", document.markdown());
    }

    #[test]
    fn a_line_break_in_a_table_cell_is_written_as_html() {
        let document = doc("| a |\n| --- |\n| bc |\n");
        let state = document.session.state();
        let at = find::matches(state.doc(), "bc")[0].0 + 1;
        document.select(at, at);
        let state = document.session.state();
        let br = state.doc().ty().schema().node("hardBreak", None, Fragment::empty(), Vec::new()).unwrap();
        let mut tr = state.tr();
        tr.replace_selection_with(br, false);
        document.session.update_state(state.apply(tr).unwrap());
        assert_eq!(document.markdown(), "| a |\n| --- |\n| b<br>c |\n");
    }

    #[test]
    fn a_reply_replaces_only_text_that_is_as_it_was_but_still_goes_below_it() {
        let document = doc("# A\n\nold text\n");
        let blocks = asked(&document, 1);
        let state = document.session.state();
        let mut tr = state.tr();
        tr.insert_text("my ", Some(state.selection().head()), None);
        document.session.update_state(state.apply(tr).unwrap());
        assert!(document.put_reply(&blocks, "reply", false).is_err());
        assert_eq!(document.markdown(), "# A\n\nmy old text\n");
        document.put_reply(&blocks, "reply", true).unwrap();
        assert_eq!(document.markdown(), "# A\n\nmy old text\n\nreply\n");
    }

    #[test]
    fn all_of_a_post_is_its_text_and_not_its_front_matter() {
        let document = doc("---\ntitle: Trains\n---\n\nfirst\n\nsecond\n");
        let size = document.session.state().doc().content().size();
        document.select(0, size);
        assert!(document.hold_selection(40));
        let blocks = document.held_blocks().unwrap();
        assert_eq!((blocks.start, blocks.end, blocks.markdown.as_str()), (5, 7, "first\n\nsecond"));
        document.put_reply(&blocks, "one", false).unwrap();
        assert_eq!(document.markdown(), "---\ntitle: Trains\n---\n\none\n");
    }

    #[test]
    fn the_held_blocks_know_their_cursor_and_their_changes() {
        let document = doc("one\n\ntwo\n");
        let blocks = asked(&document, 0);
        assert!(document.selection_held() && document.unchanged(&blocks));
        cursor_in(&document, 1);
        assert!(!document.selection_held());
        let insert = |text: &str, at: usize| {
            let state = document.session.state();
            let mut tr = state.tr();
            tr.insert_text(text, Some(at), None);
            document.session.update_state(state.apply(tr).unwrap());
        };
        // An edit elsewhere changes nothing; one taken back does not either.
        insert("x", document.session.state().selection().head());
        assert!(document.unchanged(&blocks));
        insert("y", 1);
        assert!(!document.unchanged(&blocks));
        let state = document.session.state();
        let mut tr = state.tr();
        tr.delete(1, 2).unwrap();
        document.session.update_state(state.apply(tr).unwrap());
        assert!(document.unchanged(&blocks));
    }

    #[test]
    fn a_reply_whose_text_is_gone_goes_nowhere() {
        let document = doc("# A\n\nold text\n");
        let blocks = asked(&document, 1);
        document.apply_source("# A\n").unwrap();
        assert!(!document.holds());
        for below in [false, true] {
            assert!(document.put_reply(&blocks, "reply", below).is_err());
        }
        assert_eq!(document.markdown(), "# A\n");
    }

    #[test]
    fn word_stats_matches_prose_reading_without_allocating_prose() {
        let document = doc("---\ntitle: Ignored\n---\n\n# Hello **world**!\n\nA **join**ed word, 你好世界, and `code`.\n\n$$\nx + y\n$$\n");
        assert_eq!(document.word_stats(), crate::blog::reading(&document.prose()));
        assert_eq!(document.word_stats().0, 11);
    }
}
