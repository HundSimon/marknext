//! The open document: its file, the editor session over it, saving, and
//! taking in changes other programs make to the file.
//!
//! One `EditorSession` lives as long as the window; opening another file
//! replaces its state. The [`Source`] from the last read or write maps the
//! editor's blocks back to the file's bytes, so saving rewrites only what
//! changed.

pub mod disk;

use std::{
    fs,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use nsh_base::rich_editor::{
    model::{Fragment, Node},
    state::{EditorState, EditorStateConfig},
    view::{EditorSession, NodeViews},
};

use crate::markdown::{self, Source};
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

/// What the file on disk did since the last look.
#[derive(Debug, PartialEq, Eq)]
pub enum DiskChange {
    None,
    /// Another program wrote it and the document had no unsaved edits:
    /// the document now shows the new text.
    Reloaded,
    /// Another program wrote it while the document has unsaved edits.
    Conflict,
    /// The file is gone.
    Removed,
}

fn state(doc: Node) -> Result<EditorState, String> {
    let schema = doc.ty().schema().clone();
    EditorState::create(EditorStateConfig::new(schema).doc(doc).plugins(markdown::plugins())).map_err(|e| format!("{e:?}"))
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
        Ok(Document {
            session: EditorSession::new(state, NodeViews::new()),
            inner: Arc::new(Mutex::new(Inner { path, source, synced, synced_text: text.to_owned(), stamp })),
        })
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
        inner.path = path;
        inner.source = source;
        inner.synced_text = text.to_owned();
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
        doc != self.lock().synced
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
        let lines = source.lines();
        let count = doc.child_count();
        let first = selection.resolved_from().index(0).min(count.checked_sub(1)?);
        let last = selection.resolved_to().index(0).min(count - 1);
        let line_of = |i: usize| {
            let node = doc.child(i);
            lines.iter().find(|(n, _, _)| n == node).map(|&(_, start, end)| (start, end))
        };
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

    /// Writes the document to its file.
    pub fn save(&self) -> Result<PathBuf, String> {
        let path = self.path().ok_or("the document has no file yet")?;
        self.save_to(path)
    }

    /// Writes the document to `path`, which becomes its file.
    pub fn save_to(&self, path: PathBuf) -> Result<PathBuf, String> {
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
        inner.path = Some(path.clone());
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
            self.lock().stamp = Some(now);
            return DiskChange::None;
        }
        if self.is_dirty() {
            // Merging lands in milestone 2; until then the file waits.
            self.lock().stamp = Some(now);
            return DiskChange::Conflict;
        }
        match self.apply_text(&text, Some(now)) {
            Ok(()) => DiskChange::Reloaded,
            Err(e) => {
                log::error!("reloading {}: {e}", path.display());
                DiskChange::None
            }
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
    /// stamp, `text` is the file's new content.
    fn apply_text(&self, text: &str, stamp: Option<Stamp>) -> Result<(), String> {
        let state = self.session.state();
        let old = state.doc().clone();
        let (new, mut source) = markdown::parse(old.ty().schema(), text)?;
        let (old_count, new_count) = (old.child_count(), new.child_count());
        let prefix = (0..old_count.min(new_count)).take_while(|&i| old.child(i) == new.child(i)).count();
        let suffix = (0..(old_count - prefix).min(new_count - prefix))
            .take_while(|&i| old.child(old_count - 1 - i) == new.child(new_count - 1 - i))
            .count();
        let offset = |doc: &Node, index: usize| (0..index).map(|i| doc.child(i).node_size()).sum::<usize>();
        let from = offset(&old, prefix);
        let to = offset(&old, old_count - suffix);
        let middle: Vec<Node> = (prefix..new_count - suffix).map(|i| new.child(i).clone()).collect();
        if from == to && middle.is_empty() {
            let mut inner = self.lock();
            source.retarget(&old);
            inner.source = source;
            if let Some(stamp) = stamp {
                inner.synced_text = text.to_owned();
                inner.stamp = Some(stamp);
            }
            return Ok(());
        }
        let mut tr = state.tr();
        tr.replace_with(from, to, Fragment::from(middle)).map_err(|e| format!("{e:?}"))?;
        tr.set_meta("marknext:reload", serde_json::Value::Bool(true));
        let next = state.apply(tr).map_err(|e| format!("{e:?}"))?;
        // The source map points at the nodes the editor now holds.
        source.retarget(next.doc());
        let mut inner = self.lock();
        inner.source = source;
        if let Some(stamp) = stamp {
            inner.synced = next.doc().clone();
            inner.synced_text = text.to_owned();
            inner.stamp = Some(stamp);
        }
        drop(inner);
        self.session.update_state(next);
        Ok(())
    }
}
