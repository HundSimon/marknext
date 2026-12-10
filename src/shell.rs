//! The window: title bar, the document (rich text or source), the agent
//! panel beside it, the palette over both, and the keys, autosave and
//! file watching that tie them together.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

mod blog;
mod page;
mod preferences;
mod shortcuts;

use nsh_base::{
    CommandEntry, CommandItem, EditorApi, MarkdownOptions, TreeApi, TreeEntry, TreeItem, command, diff_view, dialog, editor, input,
    h_resizable, resizable_panel,
    rich_editor::view::{RichEditorChange, RichEditorPastedFiles, RichEditorSelection, rich_editor},
    text_view, theme, tree,
};
use nsh_core::{
    element::{KeyOptions, KeyScope, Spawned},
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    keymap::OverFocused,
    platform::Appearance,
    prelude::*,
};
use serde_json::{Value, json};

use page::Page;

use crate::{
    agent::{
        actions::{self, Mode, Run, RunState},
        panel::Panel,
        profiles,
    },
    commands::{self, Binding, COMMANDS, Region, fuzzy},
    doc::{Blocks, DiskChange, Document, Heading, assets, disk::Stamp},
    markdown,
    settings::{self, Draft, Recent, Session},
    ui,
    workspace::{self, search::Hit},
};

/// How long after the last edit the document is written.
const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);
/// How long after typing word count and outline catch up.
const STATS_DELAY: Duration = Duration::from_millis(200);
/// How long session-file writes coalesce after UI adjustments.
const SESSION_DELAY: Duration = Duration::from_millis(400);
/// How often the file is looked at for changes by other programs.
const WATCH_PERIOD: Duration = Duration::from_millis(400);
/// How long blocks another program changed stay highlighted.
const FLASH_TIME: Duration = Duration::from_millis(1500);

/// The folder `path`'s programs start in.
fn folder_of(path: Option<PathBuf>) -> Option<PathBuf> {
    path.and_then(|p| std::path::absolute(p).ok()).and_then(|p| p.parent().map(PathBuf::from))
}

/// A fence for `text` that no line of it closes.
fn fence_for(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(longest.max(2) + 1)
}

fn markdown_filter() -> FileFilter {
    FileFilter::new("Markdown", ["md", "markdown", "mdown", "mkd", "txt"])
}

/// What the palette lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaletteMode {
    Commands,
    /// Recent files, then the workspace's.
    Files,
    Headings,
    /// Lines of the workspace's files.
    Search,
    Agents,
    /// An instruction for the AI, or one of its actions.
    Ask,
    /// The title of a new post.
    NewPost,
    /// The site's posts, to link one.
    LinkPost,
    /// The site's shortcodes.
    Shortcodes,
}

/// What the sidebar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sidebar {
    Files,
    Outline,
    /// The blog's posts.
    Posts,
}

impl Sidebar {
    fn name(self) -> &'static str {
        match self {
            Sidebar::Files => "files",
            Sidebar::Outline => "outline",
            Sidebar::Posts => "posts",
        }
    }
}

/// Where the keyboard focus can be, in the order F6 goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Sidebar,
    Document,
    Panel,
}

/// The find bar's state.
#[derive(Clone, Copy)]
struct FindBar {
    open: Signal<bool>,
    /// The replace field shows.
    replace: Signal<bool>,
    query: Signal<String>,
    with: Signal<String>,
    /// The current match (from 1) and how many there are.
    status: Signal<(Option<usize>, usize)>,
    /// Changed to make the bar again, which focuses its field.
    mount: Signal<u64>,
}

/// An AI reply being written or waiting to be put in.
struct Pending {
    id: u64,
    run: Run,
    blocks: Blocks,
    mode: Mode,
    title: String,
}

/// The AI actions' state. Clones share it.
#[derive(Clone)]
struct Ai {
    config: Rc<RefCell<actions::Config>>,
    /// The window's owner: a run started from the palette outlives it.
    owner: Owner,
    pending: Rc<RefCell<Option<Pending>>>,
    /// The run the preview shows.
    shown: Signal<Option<u64>>,
    next_id: Rc<std::cell::Cell<u64>>,
}

/// What the window's handlers share. Signals are copies of handles; the
/// rest is shared through `Rc`.
#[derive(Clone)]
struct Ctx {
    document: Document,
    title: Signal<String>,
    dirty: Signal<bool>,
    status: Signal<SharedString>,
    source_mode: Signal<bool>,
    palette: Signal<Option<PaletteMode>>,
    panel_shown: Signal<bool>,
    panel: Panel,
    document_focused: Signal<bool>,
    /// The file and the document changed the same blocks.
    conflict: Signal<bool>,
    /// The two versions shown side by side: the file's, then the document's.
    compare: Signal<Option<(String, String)>>,
    ai: Ai,
    /// What is typed in the palette, in the modes that list their own
    /// items for it.
    query: Signal<String>,
    /// The folder the file tree, quick open and search look in.
    workspace: Signal<Option<PathBuf>>,
    /// Cached blog site detected for `workspace` (avoiding per-keystroke disk probes).
    workspace_site: Rc<RefCell<Option<crate::blog::Site>>>,
    /// Its Markdown files, relative to it.
    files: Signal<Vec<PathBuf>>,
    sidebar: Signal<Option<Sidebar>>,
    /// The text column's width, in points.
    column_width: Signal<f32>,
    sidebar_focused: Signal<bool>,
    outline: Signal<Vec<Heading>>,
    /// The file tree's expanded folders.
    expanded: Signal<Vec<SharedString>>,
    /// The outline's collapsed headings (stable structural keys).
    collapsed: Signal<Vec<SharedString>>,
    /// The file tree's selected row.
    tree_selected: Signal<Option<SharedString>>,
    /// The posts list's selected row (`post:<absolute-path>`).
    post_selected: Signal<Option<SharedString>>,
    files_ref: ComponentRef<nsh_base::Tree>,
    outline_ref: ComponentRef<nsh_base::Tree>,
    find: FindBar,
    hits: Signal<Vec<Hit>>,
    /// The newest search, so older results that come late are dropped.
    search_gen: Rc<Cell<u64>>,
    session_file: Option<PathBuf>,
    /// The session as last written, to write it only when it changed.
    remembered: Rc<RefCell<String>>,
    /// Coalesced background write timer for `session.json`.
    session_timer: Rc<RefCell<Option<Spawned<()>>>>,
    /// The Markdown around the caret, for the status line.
    hint: Signal<String>,
    source_ref: ComponentRef<nsh_base::Editor>,
    recent: Rc<RefCell<Recent>>,
    draft: Draft,
    autosave: Rc<RefCell<Option<Spawned<()>>>>,
    /// Debounced timer for word count and outline updates while typing.
    stats_timer: Rc<RefCell<Option<Spawned<()>>>>,
    /// Where `settings.json` and `keymap.json` are.
    config_dir: Option<PathBuf>,
    /// Active keybindings (defaults merged with `keymap.json`).
    bindings: Rc<Vec<Binding>>,
    /// The page in the document's place, if one shows.
    page: Signal<Option<Page>>,
    /// The focus is on the page.
    page_focused: Signal<bool>,
    /// The focus is in the agent panel.
    panel_focused: Signal<bool>,
    /// A page was left and the document is about to show again.
    returning: Rc<Cell<bool>>,
    page_ref: ElementRef,
    page_scroll_ref: ElementRef,
    /// How far the page is scrolled, and how much of it shows.
    page_scroll: Rc<Cell<(f32, f32)>>,
    /// What the shortcuts are narrowed to.
    shortcut_filter: Signal<String>,
    shortcut_filter_ref: ElementRef,
    /// Whether keycap hints and shortcut tooltips show in chrome.
    shortcut_hints: Signal<bool>,
    /// Light, dark or the system's, as `settings.json` has it.
    appearance: Signal<Appearance>,
    /// The runner AI actions use, by name; `None` is the first installed.
    ai_runner: Signal<Option<String>>,
    /// Cached names of agent profiles currently available on PATH.
    agent_available: Signal<Vec<String>>,
    /// Cached `(name, installed)` status of configured AI runners.
    runner_available: Signal<Vec<(String, bool)>>,
    /// The blog the document (or the open folder) is in.
    site: Signal<Option<crate::blog::Site>>,
    /// Its posts, the newest first.
    posts: Signal<Vec<crate::blog::posts::Post>>,
    /// What the posts list is narrowed to.
    post_filter: Signal<String>,
    posts_ref: ComponentRef<nsh_base::Tree>,
    /// The shortcodes Insert Shortcode lists.
    shortcodes: Rc<RefCell<Vec<crate::blog::shortcodes::Shortcode>>>,
    /// Changed to make the fields again from the document.
    fm_mount: Signal<u64>,
    /// Whether the front matter's expandable Details drawer is open.
    fm_details_open: Signal<bool>,
    /// Last front matter AST node observed, for O(1) pointer-equality skips.
    fm_node: Rc<RefCell<Option<nsh_base::rich_editor::model::Node>>>,
    /// The front matter the fields last showed or wrote.
    fm_seen: Rc<RefCell<String>>,
    /// The words and reading time, for the status line.
    words: Signal<String>,
    /// `blog.publish` in settings.json: what Publish Post runs after.
    publish_command: Rc<Vec<String>>,
}

impl Ctx {
    fn say(&self, text: impl Into<String>) {
        self.status.set(SharedString::from(text.into()));
    }

    pub(super) fn shortcut(&self, id: &str) -> Option<String> {
        commands::shortcut(&self.bindings, id).map(str::to_owned)
    }

    pub(super) fn shortcut_label(&self, id: &str) -> Option<String> {
        commands::shortcut_label(&self.bindings, id, os(), apple_keys())
    }

    fn key_label(&self, key: &str) -> String {
        commands::format_label(key, os(), apple_keys()).unwrap_or_else(|| key.to_owned())
    }

    fn refresh(&self) {
        if let Some(pending) = self.stats_timer.borrow_mut().take() {
            pending.cancel();
        }
        let title = self.document.title();
        if title != self.title.get_untracked() {
            self.title.set(title);
        }
        let dirty = self.document.is_dirty();
        if dirty != self.dirty.get_untracked() {
            self.dirty.set(dirty);
        }
        let conflict = self.document.has_conflict();
        if conflict != self.conflict.get_untracked() {
            self.conflict.set(conflict);
        }
        self.update_blog();
        self.update_outline();
        self.update_find_status();
        self.update_hint();
        self.remember();
    }

    fn update_hint(&self) {
        let hint = if self.source_mode.get_untracked() { String::new() } else { self.document.syntax_at_caret() };
        if hint != self.hint.get_untracked() {
            self.hint.set(hint);
        }
    }

    fn update_outline(&self) {
        let headings = self.document.headings();
        if headings != self.outline.get_untracked() {
            self.outline.set(headings);
        }
    }

    /// Re-checks configured agent profiles and AI runners on the blocking pool,
    /// updating signals only if availability changed.
    pub(super) fn refresh_cli_availability(&self) {
        let profiles = (*self.panel.profiles).clone();
        let runners = self.ai.config.borrow().runners.clone();
        let (agent_available, runner_available) = (self.agent_available, self.runner_available);
        self.ai.owner.run(|| {
            spawn(async move {
                let found = blocking(move || {
                    let agents: Vec<String> = profiles.iter().filter(|p| p.available()).map(|p| p.name.clone()).collect();
                    let runners: Vec<(String, bool)> = runners.iter().map(|r| (r.name.clone(), r.available())).collect();
                    (agents, runners)
                })
                .await;
                if let Ok((agents, runners)) = found {
                    if agents != agent_available.get_untracked() {
                        agent_available.set(agents);
                    }
                    if runners != runner_available.get_untracked() {
                        runner_available.set(runners);
                    }
                }
            });
        });
    }

    /// Writes the session off the UI thread when it changed, coalescing rapid
    /// UI adjustments (column width, font size, sidebar switches).
    fn remember(&self) {
        let Some(file) = self.session_file.clone() else { return };
        let state = self.document.session.state();
        let session = Session {
            workspace: self.workspace.get_untracked(),
            file: self.document.path().and_then(|p| std::path::absolute(p).ok()),
            cursor: Some(state.selection().from()),
            sidebar: self.sidebar.get_untracked().map(|s| s.name().to_owned()),
            column_width: Some(self.column_width.get_untracked().round() as u32)
                .filter(|w| *w as f32 != ui::COLUMN_WIDTH),
            agent_text_size: Some(self.panel.text_size.get_untracked().round() as u32)
                .filter(|s| *s as f32 != ui::AGENT_TEXT_SIZE),
        };
        let json = session.to_json();
        if *self.remembered.borrow() == json {
            return;
        }
        *self.remembered.borrow_mut() = json.clone();
        if let Some(previous) = self.session_timer.borrow_mut().take() {
            previous.cancel();
        }
        let owner = self.ai.owner;
        let task = set_timeout(SESSION_DELAY, move || {
            owner.run(|| {
                spawn(async move {
                    let _ = blocking(move || Session::save_json(&file, &json)).await;
                });
            });
        });
        *self.session_timer.borrow_mut() = Some(task);
    }

    fn set_column_width(&self, width: f32) {
        self.column_width.set(width);
        self.say(format!("Text column: {width:.0} points wide"));
        self.remember();
    }

    fn set_agent_text_size(&self, size: f32) {
        self.panel.text_size.set(size);
        self.say(format!("Agent panel text: {size:.0} points"));
        self.remember();
    }

    fn open_palette(&self, mode: PaletteMode) {
        self.query.set(String::new());
        match mode {
            PaletteMode::Search => self.hits.set(Vec::new()),
            PaletteMode::Files => self.index_files(),
            PaletteMode::Headings => self.update_outline(),
            PaletteMode::Commands | PaletteMode::Agents => self.refresh_cli_availability(),
            _ => {}
        }
        self.palette.set(Some(mode));
    }

    /// Makes `root` the workspace and lists its files.
    fn set_workspace(&self, root: Option<PathBuf>) {
        if self.workspace.get_untracked() != root {
            *self.panel.cwd.borrow_mut() = root.clone().or_else(|| folder_of(self.document.path()));
            *self.workspace_site.borrow_mut() = root.as_deref().and_then(crate::blog::Site::of);
            self.workspace.set(root);
            self.expanded.set(Vec::new());
            self.files.set(Vec::new());
        }
        self.index_files();
        self.select_in_tree();
    }

    /// Lists the workspace's files again, off the UI thread.
    fn index_files(&self) {
        let Some(root) = self.workspace.get_untracked() else { return };
        let (files, workspace) = (self.files, self.workspace);
        spawn(async move {
            let found = blocking({
                let root = root.clone();
                move || workspace::list_files(&root)
            })
            .await;
            if let Ok(found) = found
                && workspace.get_untracked().as_ref() == Some(&root)
                && found != files.get_untracked()
            {
                files.set(found);
            }
        });
    }

    /// The document's file relative to the workspace.
    fn relative_file(&self) -> Option<PathBuf> {
        let path = std::path::absolute(self.document.path()?).ok()?;
        Some(path.strip_prefix(self.workspace.get_untracked()?).ok()?.to_path_buf())
    }

    /// Selects the document's file in the file tree and posts list, or
    /// nothing while a page shows in its place.
    fn select_in_tree(&self) {
        if self.page.get_untracked().is_some() {
            self.tree_selected.set(None);
            self.post_selected.set(None);
            return;
        }
        self.tree_selected.set(self.relative_file().map(|p| SharedString::from(p.to_string_lossy().into_owned())));
        let post_id = self
            .document
            .path()
            .and_then(|p| std::path::absolute(p).ok())
            .map(|p| SharedString::from(format!("post:{}", p.display())));
        self.post_selected.set(post_id);
    }

    fn open_folder(&self, dir: PathBuf) {
        let dir = std::path::absolute(&dir).unwrap_or(dir);
        self.set_workspace(Some(dir.clone()));
        // A blog's folder brings its posts even before a post is open.
        self.update_blog();
        self.sidebar.set(Some(Sidebar::Files));
        self.say(format!("Opened folder {}", dir.display()));
        self.remember();
        self.focus_sidebar();
    }

    fn open_folder_dialog(&self) {
        let ctx = self.clone();
        let mut dialog = OpenDialog::folders();
        if let Some(dir) = self.workspace.get_untracked() {
            dialog = dialog.directory(dir);
        }
        spawn(async move {
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(dir) = paths.into_iter().next() {
                        ctx.open_folder(dir);
                    }
                }
                Ok(None) => {}
                Err(e) => ctx.say(format!("No folder dialog: {e}")),
            }
        });
    }

    /// Shows the sidebar (as it was, else the files) and focuses it.
    fn focus_sidebar(&self) {
        if self.sidebar.get_untracked().is_none() {
            self.sidebar.set(Some(Sidebar::Files));
        }
        let ctx = self.clone();
        // A view just switched to has no tree until this change has rendered; a
        // timer with no delay fires before that.
        after_answer(move || {
            let tree = match ctx.sidebar.get_untracked() {
                Some(Sidebar::Outline) => &ctx.outline_ref,
                Some(Sidebar::Posts) => &ctx.posts_ref,
                _ => &ctx.files_ref,
            };
            if let Some(api) = tree.api::<TreeApi>() {
                api.focus();
            }
        });
    }

    /// Shows `what` in the sidebar and moves the focus into it.
    fn show_sidebar(&self, what: Sidebar) {
        self.switch_sidebar(what);
        self.focus_sidebar();
    }

    /// Shows `what` in the sidebar and leaves the focus where it is.
    fn switch_sidebar(&self, what: Sidebar) {
        match what {
            Sidebar::Files => self.index_files(),
            Sidebar::Outline => self.update_outline(),
            Sidebar::Posts => {}
        }
        self.sidebar.set(Some(what));
        self.remember();
    }

    /// Runs a search for `query` a moment after the last keystroke.
    fn search(&self, query: String) {
        let generation = self.search_gen.get() + 1;
        self.search_gen.set(generation);
        let Some(root) = self.workspace.get_untracked() else {
            self.say("No folder to search: Open Folder first");
            return;
        };
        if query.trim().is_empty() {
            self.hits.set(Vec::new());
            return;
        }
        let ctx = self.clone();
        set_timeout(Duration::from_millis(150), move || {
            if ctx.search_gen.get() != generation {
                return;
            }
            let ctx = ctx.clone();
            spawn(async move {
                let found = blocking(move || workspace::search::search(&root, &query)).await;
                if ctx.search_gen.get() != generation {
                    return;
                }
                match found {
                    Ok(Ok(hits)) => ctx.hits.set(hits),
                    Ok(Err(e)) => ctx.say(e),
                    Err(_) => {}
                }
            });
        });
    }

    /// Opens the file of search hit `index` at its line.
    fn go_to_hit(&self, index: usize) {
        let (Some(hit), Some(root)) = (self.hits.get_untracked().get(index).cloned(), self.workspace.get_untracked()) else {
            return;
        };
        let path = root.join(&hit.path);
        let same = self.document.path().and_then(|p| std::path::absolute(p).ok()).as_ref() == Some(&path);
        if !same {
            self.open_path(path);
            if self.document.path().and_then(|p| std::path::absolute(p).ok()) != Some(root.join(&hit.path)) {
                return;
            }
        }
        self.source_mode.set(false);
        self.document.go_to_line(hit.line, self.query.get_untracked().trim());
        self.say(format!("{}:{}", crate::platform::slashed(&hit.path), hit.line));
        self.remember();
        self.focus_document();
    }

    fn update_find_status(&self) {
        let status = if self.find.open.get_untracked() { self.document.find_status() } else { (None, 0) };
        if status != self.find.status.get_untracked() {
            self.find.status.set(status);
        }
    }

    fn open_find(&self, replace: bool) {
        if self.source_mode.get_untracked() {
            self.say("Find works in the rich text view (Toggle Source Mode)");
            return;
        }
        let state = self.document.session.state();
        let selection = state.selection();
        if !selection.empty() {
            let text = state.doc().text_between(selection.from(), selection.to(), Some("\n"), None);
            if !text.contains('\n') {
                self.find.query.set(text);
            }
        }
        self.find.replace.set(replace);
        self.find.open.set(true);
        self.find.mount.update(|n| *n += 1);
        self.document.find(&self.find.query.get_untracked());
        self.update_find_status();
    }

    fn close_find(&self) {
        if !self.find.open.get_untracked() {
            return;
        }
        self.find.open.set(false);
        self.document.find("");
        self.update_find_status();
        self.focus_document();
    }

    fn find_step(&self, forward: bool) {
        self.document.find_step(forward);
        self.update_find_status();
        if self.find.status.get_untracked().1 == 0 {
            self.say("No matches");
        }
    }

    fn replace_current(&self) {
        if self.document.replace_current(&self.find.with.get_untracked()) {
            self.edited();
        } else {
            self.say("No matches to replace");
        }
        self.update_find_status();
    }

    fn replace_all(&self) {
        let count = self.document.replace_all(&self.find.with.get_untracked());
        if count > 0 {
            self.edited();
        }
        let undo = self.key_label("mod+z");
        self.say(match count {
            0 => "No matches to replace".to_owned(),
            1 => format!("Replaced 1 match ({undo} takes it back)"),
            n => format!("Replaced {n} matches ({undo} takes them back)"),
        });
        self.update_find_status();
    }

    /// Where the document's images go: where its site serves them, else
    /// an `assets` folder beside it; says why when it has no file yet.
    fn image_folder(&self) -> Option<crate::blog::ImageTarget> {
        let Some(path) = self.document.path().and_then(|p| std::path::absolute(p).ok()) else {
            self.say("Save the document first: its images go in a folder beside it");
            return None;
        };
        Some(match self.document.site() {
            Some(site) => site.image_target(&path),
            None => crate::blog::ImageTarget::beside(&path),
        })
    }

    /// Puts in images given as links; `at`: where they were dropped.
    fn put_images(&self, links: Vec<String>, at: Option<usize>) {
        if links.is_empty() {
            return;
        }
        if self.source_mode.get_untracked() {
            self.toggle_source_mode();
        }
        if let Some(pos) = at {
            self.document.select(pos, pos);
        }
        for link in &links {
            let alt = Path::new(link).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if let Err(e) = self.document.insert_image(link, &alt) {
                self.say(e);
                return;
            }
        }
        self.edited();
        self.say(match links.as_slice() {
            [one] => format!("Put in {one}"),
            more => format!("Put in {} images", more.len()),
        });
    }

    /// Image files (by `file:` URL) dropped or pasted from a file manager.
    fn bring_in_files(&self, uris: &[String], at: Option<usize>) {
        let paths: Vec<PathBuf> = uris.iter().filter_map(|u| assets::path_of_url(u)).collect();
        let (images, others): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| assets::is_image(p));
        if images.is_empty() {
            // A Markdown file dropped on the window opens.
            match others.into_iter().find(|p| workspace::is_markdown(p) || p.is_dir()) {
                Some(path) => self.open_path(path),
                None => self.say("Only images and Markdown files can be dropped here"),
            }
            return;
        }
        let Some(folder) = self.image_folder() else { return };
        let mut links = Vec::new();
        for image in images {
            match assets::bring_in(&folder, &image) {
                Ok(link) => links.push(link),
                Err(e) => self.say(format!("{}: {e}", image.display())),
            }
        }
        self.put_images(links, at);
    }

    fn paste_files(&self, pasted: &RichEditorPastedFiles) {
        let images: Vec<_> = pasted.files.iter().filter(|f| f.mime.starts_with("image/")).collect();
        if images.is_empty() {
            self.bring_in_files(&pasted.uris, None);
            return;
        }
        let Some(folder) = self.image_folder() else { return };
        let mut links = Vec::new();
        for file in images {
            match assets::store(&folder, &file.name, &file.mime, &file.data) {
                Ok(link) => links.push(link),
                Err(e) => self.say(format!("{}: {e}", file.name)),
            }
        }
        self.put_images(links, None);
    }

    fn insert_image_dialog(&self) {
        let ctx = self.clone();
        let mut dialog = OpenDialog::files().multiple(true).filter(FileFilter::new("Images", ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif"]));
        if let Some(dir) = folder_of(self.document.path()) {
            dialog = dialog.directory(dir);
        }
        spawn(async move {
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    let uris: Vec<String> = paths.iter().map(|p| crate::doc::views::file_url(p)).collect();
                    ctx.bring_in_files(&uris, None);
                }
                Ok(None) => {}
                Err(e) => ctx.say(format!("No open dialog: {e}")),
            }
        });
    }

    fn export_html(&self) {
        self.sync_source();
        let ctx = self.clone();
        let title = self.document.title();
        let stem = Path::new(&title).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(title.clone());
        let mut dialog = SaveDialog::new().filter(FileFilter::new("Web page", ["html"])).file_name(format!("{stem}.html"));
        if let Some(dir) = folder_of(self.document.path()) {
            dialog = dialog.directory(dir);
        }
        spawn(async move {
            match pick_save_path(dialog).await {
                Ok(Some(path)) => {
                    let page = crate::export::html(&ctx.document.markdown(), &stem);
                    match page.and_then(|page| crate::doc::disk::write_atomic(&path, page.as_bytes()).map_err(|e| e.to_string())) {
                        Ok(()) => ctx.say(format!("Exported {}", path.display())),
                        Err(e) => ctx.say(format!("Export failed: {e}")),
                    }
                }
                Ok(None) => {}
                Err(e) => ctx.say(format!("No save dialog: {e}")),
            }
        });
    }

    /// Runs a table command; outside a table it says so.
    fn table(&self, name: &str) {
        if self.source_mode.get_untracked() {
            self.say("Table commands work in the rich text view (Toggle Source Mode)");
            return;
        }
        let Some(command) = markdown::command(name, &Value::Null) else { return };
        if !self.document.session.run(&command) {
            self.say("Put the cursor in a table first");
        }
    }

    /// A later launch of the app handed over its command line.
    fn launched(&self, launch: nsh_core::single_instance::SecondInstance) {
        let args = crate::startup::Args::parse(launch.args.iter().map(std::ffi::OsString::from));
        let Ok(crate::startup::Args { file: Some(path), .. }) = args else { return };
        let path = if path.is_absolute() || launch.cwd.is_empty() { path } else { Path::new(&launch.cwd).join(path) };
        if path.is_dir() {
            self.open_folder(path);
        } else {
            self.open_path(path);
        }
    }

    fn close_palette(&self) {
        self.palette.set(None);
    }

    /// Runs `then` once what changes now has rendered. The window owns it:
    /// what asks for it is often the key or view that the change takes away.
    fn once_rendered(&self, then: impl FnOnce(&Ctx) + 'static) {
        let ctx = self.clone();
        self.ai.owner.run(|| after_answer(move || then(&ctx)));
    }

    /// Focuses the document, or the page in its place.
    fn focus_document(&self) {
        if self.page.get_untracked().is_some() {
            self.focus_page();
            return;
        }
        if self.returning.get() {
            self.once_rendered(Ctx::focus_document);
            return;
        }
        if self.source_mode.get_untracked() {
            if let Some(api) = self.source_ref.api::<EditorApi>() {
                api.focus();
            }
        } else {
            self.document.session.focus();
        }
    }

    /// Shows the agent panel and focuses its tab, starting the first
    /// profile when it has none.
    fn focus_terminal(&self) {
        self.panel_shown.set(true);
        if self.panel.is_empty()
            && let Some(first) = self.panel.profiles.first().cloned()
        {
            self.panel.open(&first);
        }
        let panel = self.panel.clone();
        // A panel just shown lays its terminal out in the next frame.
        set_timeout(Duration::ZERO, move || panel.focus());
    }

    /// Moves the focus to the next region (sidebar, document, agent
    /// panel), or the one before.
    fn cycle_focus(&self, back: bool) {
        let mut order = Vec::new();
        if self.sidebar.get_untracked().is_some() {
            order.push(Place::Sidebar);
        }
        order.push(Place::Document);
        order.push(Place::Panel);
        let now = if self.sidebar_focused.get_untracked() {
            Place::Sidebar
        } else if self.document_focused.get_untracked() || self.page_focused.get_untracked() || !self.panel_shown.get_untracked() {
            Place::Document
        } else {
            Place::Panel
        };
        let at = order.iter().position(|p| *p == now).unwrap_or(0);
        let step = if back { order.len() - 1 } else { 1 };
        match order[(at + step) % order.len()] {
            Place::Sidebar => self.focus_sidebar(),
            Place::Document => self.focus_document(),
            Place::Panel => self.focus_terminal(),
        }
    }

    /// The document's file as the agent's folder sees it, and its full path.
    fn file_names(&self) -> Option<(String, String)> {
        let path = std::path::absolute(self.document.path()?).ok()?;
        let cwd = self.panel.cwd.borrow().clone();
        let relative = cwd.as_ref().and_then(|c| path.strip_prefix(c).ok()).map(crate::platform::slashed);
        let full = path.display().to_string();
        Some((relative.unwrap_or_else(|| full.clone()), full))
    }

    /// Pastes what `make` gives for the document's excerpt into the
    /// shown agent tab.
    fn send(&self, reference: bool) {
        self.sync_source();
        let Some((session, profile)) = self.panel.active() else {
            self.say("No agent is running: start one first (New Agent Tab)");
            self.open_palette(PaletteMode::Agents);
            return;
        };
        if self.source_mode.get_untracked() {
            self.say("Sending works from the rich text view");
            return;
        }
        // Line numbers are the file's: write it first.
        if self.document.path().is_some() && self.document.is_dirty() {
            if let Err(e) = self.document.save() {
                self.say(e);
                return;
            }
            self.refresh();
        }
        let Some(excerpt) = self.document.excerpt() else { return };
        let names = self.file_names();
        let text = match (&names, reference) {
            (Some((file, path)), true) => profile.reference_to(file, path, excerpt.start, excerpt.end),
            (None, true) => {
                self.say("The untitled document has no file to refer to: Send Selection instead");
                return;
            }
            (_, false) => {
                let fence = fence_for(&excerpt.text);
                let from = match &names {
                    Some((file, _)) => format!("From {file}, lines {}-{}:\n", excerpt.start, excerpt.end),
                    None => String::new(),
                };
                format!("{from}{fence}markdown\n{}\n{fence}\n", excerpt.text)
            }
        };
        session.paste(&text);
        self.panel_shown.set(true);
        let what = if reference { "a reference to lines" } else { "lines" };
        self.say(format!("Sent {what} {}-{} to {}", excerpt.start, excerpt.end, profile.name));
        self.focus_terminal();
    }

    /// Takes the source editor's text into the document.
    fn sync_source(&self) {
        if !self.source_mode.get_untracked() {
            return;
        }
        if let Some(api) = self.source_ref.api::<EditorApi>()
            && let Err(e) = self.document.apply_source(&api.value())
        {
            self.say(e);
        }
    }

    fn save(&self) {
        self.sync_source();
        if self.document.path().is_none() {
            self.save_as();
            return;
        }
        match self.document.save() {
            Ok(path) => self.say(format!("Saved {}", path.display())),
            Err(e) => self.say(e),
        }
        self.refresh();
    }

    fn save_as(&self) {
        self.sync_source();
        let ctx = self.clone();
        let mut dialog = SaveDialog::new().filter(markdown_filter()).file_name(self.document.title());
        if let Some(dir) = self.document.path().and_then(|p| p.parent().map(PathBuf::from)) {
            dialog = dialog.directory(dir);
        }
        spawn(async move {
            match pick_save_path(dialog).await {
                Ok(Some(path)) => {
                    match ctx.document.save_to(path.clone()) {
                        Ok(path) => {
                            ctx.draft.clear();
                            if ctx.workspace.get_untracked().is_none() {
                                ctx.set_workspace(workspace::root_for(&path));
                            }
                            ctx.index_files();
                            ctx.select_in_tree();
                            ctx.recent.borrow_mut().add(&path);
                            ctx.say(format!("Saved {}", path.display()));
                        }
                        Err(e) => ctx.say(e),
                    }
                    ctx.refresh();
                }
                Ok(None) => {}
                Err(e) => ctx.say(format!("No save dialog: {e}")),
            }
        });
    }

    /// Saves the document before another replaces it; false when that
    /// would lose edits.
    fn leave_document(&self) -> bool {
        self.sync_source();
        if !self.document.is_dirty() {
            return true;
        }
        if self.document.path().is_none() {
            self.say("The untitled document has unsaved text: Save As first");
            return false;
        }
        match self.document.save() {
            Ok(_) => true,
            Err(e) => {
                self.say(e);
                false
            }
        }
    }

    fn open_path(&self, path: PathBuf) {
        if self.page.get_untracked().is_some() {
            // The document under the page is the one asked for: show it as
            // it was left.
            let full = std::path::absolute(&path).ok();
            if full.is_some() && full == self.document.path().and_then(|p| std::path::absolute(p).ok()) {
                self.close_page();
                return;
            }
        }
        if !self.leave_document() {
            return;
        }
        self.source_mode.set(false);
        if path.is_dir() {
            self.open_folder(path);
            return;
        }
        match self.document.load(path.clone()) {
            Ok(()) => {
                self.leave_page();
                let absolute = std::path::absolute(&path).unwrap_or(path.clone());
                let inside = self.workspace.get_untracked().is_some_and(|root| absolute.starts_with(root));
                if !inside {
                    self.set_workspace(workspace::root_for(&path));
                }
                self.fm_details_open.set(false);
                self.select_in_tree();
                self.recent.borrow_mut().add(&path);
                self.say(format!("Opened {}", path.display()));
            }
            Err(e) => self.say(e),
        }
        self.refresh();
        self.focus_document();
    }

    fn open(&self) {
        let ctx = self.clone();
        let mut dialog = OpenDialog::files().filter(markdown_filter());
        if let Some(dir) = self.document.path().and_then(|p| p.parent().map(PathBuf::from)) {
            dialog = dialog.directory(dir);
        }
        spawn(async move {
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        ctx.open_path(path);
                    }
                }
                Ok(None) => {}
                Err(e) => ctx.say(format!("No open dialog: {e}")),
            }
        });
    }

    fn new_file(&self) {
        if !self.leave_document() {
            return;
        }
        self.leave_page();
        self.source_mode.set(false);
        self.fm_details_open.set(false);
        if let Err(e) = self.document.replace(None, "") {
            self.say(e);
        }
        self.select_in_tree();
        self.refresh();
        self.focus_document();
    }

    fn toggle_source_mode(&self) {
        if self.source_mode.get_untracked() {
            self.sync_source();
            self.source_mode.set(false);
        } else {
            self.source_mode.set(true);
        }
        self.refresh();
        let ctx = self.clone();
        // The other editor exists from the next frame on.
        set_timeout(Duration::ZERO, move || ctx.focus_document());
    }

    /// Runs one of the rich text editor's commands.
    fn format(&self, name: &str, args: Value) {
        if self.source_mode.get_untracked() {
            self.say("Formatting works in the rich text view (Toggle Source Mode)");
            return;
        }
        if let Some(command) = markdown::command(name, &args) {
            self.document.session.run(&command);
        }
    }

    /// Called after every edit: keeps lightweight state immediate, debounces
    /// full-document stats (word count, outline), and autosaves a moment later.
    fn edited(&self) {
        let in_source = self.source_mode.get_untracked();
        let dirty = in_source || self.document.is_dirty();
        if dirty != self.dirty.get_untracked() {
            self.dirty.set(dirty);
        }
        if self.find.open.get_untracked() {
            self.update_find_status();
        }
        if !in_source {
            self.sync_front_matter();
            if let Some(previous) = self.stats_timer.borrow_mut().take() {
                previous.cancel();
            }
            let ctx = self.clone();
            let stats = set_timeout(STATS_DELAY, move || {
                ctx.count_words();
                if ctx.sidebar.get_untracked() == Some(Sidebar::Outline) {
                    ctx.update_outline();
                }
            });
            *self.stats_timer.borrow_mut() = Some(stats);
        }
        if let Some(previous) = self.autosave.borrow_mut().take() {
            previous.cancel();
        }
        let ctx = self.clone();
        let task = set_timeout(AUTOSAVE_DELAY, move || {
            ctx.sync_source();
            if ctx.document.path().is_none() {
                // Untitled text goes to the draft until it gets a file.
                ctx.draft.save(&ctx.document.markdown());
            } else if ctx.document.is_dirty() && !ctx.conflict.get_untracked() {
                if let Err(e) = ctx.document.save() {
                    ctx.say(e);
                }
            }
            ctx.refresh();
        });
        *self.autosave.borrow_mut() = Some(task);
    }

    fn watch(&self, pending: &mut Option<Stamp>) {
        match self.document.check_disk(pending) {
            DiskChange::None => {}
            DiskChange::Reloaded => {
                let undo = self.key_label("mod+z");
                self.say(format!("Reloaded: the file changed on disk ({undo} takes it back)"));
                self.changed_on_disk();
            }
            DiskChange::Merged => {
                self.say("The file changed on disk: its changes are merged with your edits");
                self.changed_on_disk();
                // Ours are still unsaved: written as usual.
                self.edited();
            }
            DiskChange::Conflict => {
                self.refresh();
                self.say("The file changed on disk where you edited too: keep yours or take the file's");
            }
            DiskChange::Removed => self.say("The file was removed from disk"),
        }
    }

    fn changed_on_disk(&self) {
        self.refresh();
        let document = self.document.clone();
        set_timeout(FLASH_TIME, move || document.clear_flash());
    }

    fn resolve(&self, keep_mine: bool) {
        if !self.conflict.get_untracked() {
            self.say("Nothing to resolve: the file and the document agree");
            return;
        }
        self.sync_source();
        let result = if keep_mine { self.document.keep_mine().map(|_| ()) } else { self.document.take_theirs() };
        match result {
            Ok(()) => {
                self.conflict.set(false);
                self.compare.set(None);
                let undo = self.key_label("mod+z");
                self.say(if keep_mine {
                    "Kept your version: it is on disk now".to_owned()
                } else {
                    format!("Took the version on disk ({undo} takes it back)")
                });
            }
            Err(e) => self.say(e),
        }
        self.refresh();
        self.focus_document();
    }

    /// Runs the AI on the selected blocks with `instruction`.
    fn ask(&self, title: &str, instruction: &str, mode: Mode) {
        if self.source_mode.get_untracked() {
            self.say("AI actions work in the rich text view (Toggle Source Mode)");
            return;
        }
        let Some(runner) = self.ai.config.borrow().runner().cloned() else {
            self.say("No AI command found: install claude, codex or opencode, or set \"ai\" in settings.json");
            return;
        };
        if !runner.available() {
            self.say(format!("{} is not installed ({})", runner.name, runner.command[0]));
            return;
        }
        // Line numbers are the file's: write it first.
        if self.document.path().is_some() && self.document.is_dirty() && !self.conflict.get_untracked() {
            if let Err(e) = self.document.save() {
                self.say(e);
            }
            self.refresh();
        }
        let Some(blocks) = self.document.selected_blocks() else {
            self.say("Put the cursor in the text the AI should work on");
            return;
        };
        self.ai_stop();
        let names = self.file_names();
        let place = names.as_ref().map(|(file, _)| (file.as_str(), blocks.start, blocks.end));
        let prompt = actions::prompt(instruction, mode, &blocks.markdown, place);
        let cwd = self.panel.cwd.borrow().clone();
        let run = self.ai.owner.run(|| Run::start(&runner, prompt, cwd));
        let id = self.ai.next_id.get();
        self.ai.next_id.set(id + 1);
        let title = format!("{title} · lines {}-{} · {}", blocks.start, blocks.end, runner.name);
        *self.ai.pending.borrow_mut() = Some(Pending { id, run, blocks, mode, title });
        self.ai.shown.set(Some(id));
        self.say(format!("Asked {}", runner.name));
        self.focus_document();
    }

    /// Stops the run, if any, and closes the preview.
    fn ai_stop(&self) -> bool {
        let pending = self.ai.pending.borrow_mut().take();
        self.ai.shown.set(None);
        match pending {
            Some(p) => {
                p.run.stop();
                true
            }
            None => false,
        }
    }

    /// Puts the reply in: as its action says, or the other way.
    fn ai_apply(&self, other: bool) {
        let state = match self.ai.pending.borrow().as_ref() {
            Some(p) => p.run.state.get_untracked(),
            None => {
                self.say("There is no AI reply to put in");
                return;
            }
        };
        match state {
            RunState::Running => {
                self.say("The AI is still writing; Escape stops it");
                return;
            }
            RunState::Failed(e) => {
                self.say(format!("The AI command failed: {e}"));
                return;
            }
            RunState::Done => {}
        }
        let Some(pending) = self.ai.pending.borrow_mut().take() else { return };
        self.ai.shown.set(None);
        let below = (pending.mode == Mode::Below) != other;
        let reply = actions::clean_reply(&pending.run.output.get_untracked());
        match self.document.put_blocks(&pending.blocks, &reply, below) {
            Ok(()) => {
                let undo = self.key_label("mod+z");
                self.say(format!("Put in the reply ({undo} takes it out)"));
                let document = self.document.clone();
                set_timeout(FLASH_TIME, move || document.clear_flash());
                self.edited();
            }
            Err(e) => self.say(e),
        }
        self.focus_document();
    }

    fn run(&self, id: &str) {
        self.leave_page_for(id);
        if let Some(path) = id.strip_prefix("open:") {
            self.open_path(PathBuf::from(path));
            return;
        }
        if let Some(pos) = id.strip_prefix("heading:").and_then(|p| p.parse().ok()) {
            self.source_mode.set(false);
            self.document.go_to_heading(pos);
            self.remember();
            self.focus_document();
            return;
        }
        if let Some(index) = id.strip_prefix("hit:").and_then(|i| i.parse().ok()) {
            self.go_to_hit(index);
            return;
        }
        if let Some(name) = id.strip_prefix("ai:action:") {
            if let Some(action) = self.ai.config.borrow().actions.iter().find(|a| a.name == name).cloned() {
                self.ask(&action.name, &action.instruction, action.mode);
            }
            return;
        }
        if let Some(how) = id.strip_prefix("ai:ask:") {
            let instruction = self.query.get_untracked().trim().to_owned();
            if !instruction.is_empty() {
                let mode = if how == "below" { Mode::Below } else { Mode::Replace };
                self.ask("Ask AI", &instruction, mode);
            }
            return;
        }
        if let Some(name) = id.strip_prefix("agent:new:") {
            if let Some(profile) = self.panel.profile(name).cloned() {
                self.panel.open(&profile);
                self.focus_terminal();
            }
            return;
        }
        match id {
            "palette::Toggle" => {
                if self.palette.get_untracked().is_some() {
                    self.close_palette();
                } else {
                    self.open_palette(PaletteMode::Commands);
                }
            }
            "help::Shortcuts" => self.toggle_page(Page::Shortcuts),
            "file::New" => self.new_file(),
            "file::Open" => self.open(),
            "file::Save" => self.save(),
            "file::SaveAs" => self.save_as(),
            "file::QuickOpen" => self.open_palette(PaletteMode::Files),
            "file::OpenFolder" => self.open_folder_dialog(),
            "go::Heading" => {
                if self.source_mode.get_untracked() {
                    self.say("Go to Heading works in the rich text view (Toggle Source Mode)");
                } else {
                    self.open_palette(PaletteMode::Headings);
                }
            }
            "search::InFiles" => self.open_palette(PaletteMode::Search),
            "find::Find" => self.open_find(false),
            "find::Replace" => self.open_find(true),
            "find::Next" => self.find_step(true),
            "find::Previous" => self.find_step(false),
            "find::ReplaceAll" => self.replace_all(),
            "find::ReplaceOne" => self.replace_current(),
            "find::Close" => self.close_find(),
            "view::ToggleSidebar" => {
                if self.sidebar.get_untracked().is_some() {
                    self.sidebar.set(None);
                    self.remember();
                    self.focus_document();
                } else {
                    self.focus_sidebar();
                    self.index_files();
                }
            }
            "view::ShowFiles" => self.show_sidebar(Sidebar::Files),
            "view::ShowOutline" => self.show_sidebar(Sidebar::Outline),
            "view::WiderColumn" => self.set_column_width(ui::column_step(self.column_width.get_untracked(), 1.0)),
            "view::NarrowerColumn" => self.set_column_width(ui::column_step(self.column_width.get_untracked(), -1.0)),
            "view::ResetColumn" => self.set_column_width(ui::COLUMN_WIDTH),
            "view::LargerAgentText" => self.set_agent_text_size(ui::agent_text_step(self.panel.text_size.get_untracked(), 1.0)),
            "view::SmallerAgentText" => self.set_agent_text_size(ui::agent_text_step(self.panel.text_size.get_untracked(), -1.0)),
            "view::ResetAgentText" => self.set_agent_text_size(ui::AGENT_TEXT_SIZE),
            "settings::Open" => self.toggle_page(Page::Settings),
            _ if self.run_blog(id) => {}
            "file::RevealSettings" => match self.config_dir.clone() {
                Some(dir) => {
                    let _ = std::fs::create_dir_all(&dir);
                    drop(open_path(dir));
                }
                None => self.say("No config folder: neither the home folder nor XDG_CONFIG_HOME is set"),
            },
            "edit::Paragraph" => self.format("setParagraph", Value::Null),
            "edit::Bold" => self.format("toggleBold", Value::Null),
            "edit::Italic" => self.format("toggleItalic", Value::Null),
            "edit::Strike" => self.format("toggleStrike", Value::Null),
            "edit::InlineCode" => self.format("toggleCode", Value::Null),
            "edit::CodeBlock" => self.format("toggleCodeBlock", Value::Null),
            "edit::Quote" => self.format("toggleBlockquote", Value::Null),
            "edit::BulletList" => self.format("toggleBulletList", Value::Null),
            "edit::OrderedList" => self.format("toggleOrderedList", Value::Null),
            "edit::TaskList" => self.format("toggleTaskList", Value::Null),
            "edit::Table" => self.format("insertTable", json!({ "rows": 3, "cols": 3, "withHeaderRow": true })),
            "edit::HorizontalRule" => self.format("setHorizontalRule", Value::Null),
            "view::ToggleSourceMode" => self.toggle_source_mode(),
            "view::FocusMode" => {
                if self.source_mode.get_untracked() {
                    self.say("Focus mode works in the rich text view (Toggle Source Mode)");
                } else if self.document.toggle_focus_mode() {
                    match self.shortcut_label("view::FocusMode") {
                        Some(key) => self.say(format!("Focus mode: the other blocks are dimmed ({key} again ends it)")),
                        None => self.say("Focus mode: the other blocks are dimmed"),
                    }
                } else {
                    self.say("Focus mode is off");
                }
            }
            "view::ToggleShortcutHints" => self.toggle_shortcut_hints(),
            "edit::InsertImage" => self.insert_image_dialog(),
            "file::ExportHtml" => self.export_html(),
            "table::AddRowBelow" => self.table("addRowAfter"),
            "table::AddRowAbove" => self.table("addRowBefore"),
            "table::AddColumnRight" => self.table("addColumnAfter"),
            "table::AddColumnLeft" => self.table("addColumnBefore"),
            "table::DeleteRow" => self.table("deleteRow"),
            "table::DeleteColumn" => self.table("deleteColumn"),
            "table::ToggleHeaderRow" => self.table("toggleHeaderRow"),
            "table::Delete" => self.table("deleteTable"),
            "view::ToggleAgentPanel" => {
                if self.panel_shown.get_untracked() {
                    self.panel_shown.set(false);
                    self.focus_document();
                } else {
                    self.focus_terminal();
                }
            }
            "view::FocusDocument" => self.focus_document(),
            "view::FocusAgentPanel" => self.focus_terminal(),
            "view::CycleFocus" => self.cycle_focus(false),
            "view::CycleFocusBack" => self.cycle_focus(true),
            "agent::NewTab" => self.open_palette(PaletteMode::Agents),
            "agent::CloseTab" => {
                if self.panel.close_active() && !self.panel.is_empty() {
                    self.panel.focus();
                } else {
                    self.panel_shown.set(false);
                    self.focus_document();
                }
            }
            "agent::NextTab" => self.panel.cycle(1),
            "agent::PreviousTab" => self.panel.cycle(-1),
            "doc::KeepMine" => self.resolve(true),
            "doc::TakeTheirs" => self.resolve(false),
            "doc::Compare" => {
                self.sync_source();
                match self.document.conflict() {
                    Some((mine, theirs)) => self.compare.set(Some((theirs, mine))),
                    None => self.say("Nothing to compare: the file and the document agree"),
                }
            }
            "ai::Ask" => self.open_palette(PaletteMode::Ask),
            "ai::Apply" => self.ai_apply(false),
            "ai::ApplyOther" => self.ai_apply(true),
            "ai::Cancel" => {
                if self.ai_stop() {
                    self.say("Discarded the AI reply");
                }
                self.focus_document();
            }
            "agent::SendReference" => self.send(true),
            "agent::SendSelection" => self.send(false),
            _ => match id.strip_prefix("edit::Heading").and_then(|n| n.parse::<u64>().ok()) {
                Some(level) => self.format("toggleHeading", json!({ "level": level })),
                None => log::warn!("unknown command {id}"),
            },
        }
    }
}

/// A field of the find bar.
fn find_field() -> nsh_base::Input {
    input()
        .submit_behavior(SubmitBehavior::Submit)
        .select_text_on_focus(true)
        .flex_1()
        .h(px(28.0))
        .px_2()
        .text_sm()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
}

/// A quiet button of the find bar that runs command `id`.
fn find_button(
    ctx: &Ctx,
    label: &'static str,
    a11y: &'static str,
    id: &'static str,
    shortcut: Option<String>,
    disabled: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    let run_ctx = ctx.clone();
    ui::quiet_button(label, id, a11y, disabled, move || run_ctx.run(id))
        .tooltip(ui::shortcut_tooltip(a11y, shortcut, ctx.shortcut_hints))
}

fn bind(ctx: &Ctx, bindings: &[Binding], region: Region) {
    bind_where(ctx, bindings, |b| b.region == region);
}

/// Binds the keys of the `bindings` that `which` picks to their commands.
fn bind_where(ctx: &Ctx, bindings: &[Binding], which: impl Fn(&Binding) -> bool) {
    let options = KeyOptions {
        scope: KeyScope::App,
        over_focused: OverFocused::Always,
        ..KeyOptions::default()
    };
    for binding in bindings.iter().filter(|b| which(b)) {
        let ctx = ctx.clone();
        let id = binding.command;
        on_key_with(&binding.key, options, move |_| ctx.run(id));
    }
}

/// The main window's content.
pub fn shell() -> impl IntoElement {
    ui::install_theme();
    let args = crate::startup::args();
    let session_file = data_dir().map(|d| d.join("session.json"));
    // Load session.json once: column width and agent text size always carry
    // over; workspace, file, cursor, and sidebar restore only with no file arg.
    let folder_arg = args.file.clone().filter(|p| p.is_dir());
    let saved_session = session_file.as_deref().map(Session::load).unwrap_or_default();
    let restored = if args.file.is_none() { saved_session.clone() } else { Session::default() };
    let file = args.file.clone().filter(|p| !p.is_dir()).or_else(|| restored.file.clone().filter(|f| f.is_file()));
    let document = match file.map(Document::open) {
        Some(Ok(doc)) => doc,
        Some(Err(e)) => {
            log::error!("{e}");
            Document::from_markdown(None, "").expect("an empty document reads")
        }
        None => Document::from_markdown(None, "").expect("an empty document reads"),
    };
    let draft = Draft::new(data_dir().map(|d| d.join("drafts").join("untitled.md")));
    if document.path().is_none()
        && let Some(text) = draft.load()
    {
        // Unsaved text from the last run: back, and still unsaved.
        if let Err(e) = document.apply_source(&text) {
            log::error!("restoring the draft: {e}");
        }
    }
    if let Some(cursor) = restored.cursor.filter(|_| document.path().is_some()) {
        let size = document.session.state().doc().content().size();
        document.select(cursor.min(size), cursor.min(size));
    }
    let workspace_root = match (&folder_arg, &args.file) {
        (Some(dir), _) => std::path::absolute(dir).ok(),
        (None, Some(_)) => document.path().and_then(|p| workspace::root_for(&p)),
        (None, None) => restored.workspace.clone().filter(|d| d.is_dir()).or_else(|| document.path().and_then(|p| workspace::root_for(&p))),
    };
    let sidebar = match restored.sidebar.as_deref() {
        _ if folder_arg.is_some() => Some(Sidebar::Files),
        Some("files") => Some(Sidebar::Files),
        Some("outline") => Some(Sidebar::Outline),
        Some("posts") => Some(Sidebar::Posts),
        _ => None,
    };
    let cwd = workspace_root.clone().or_else(|| folder_of(document.path())).or_else(|| std::env::current_dir().ok());
    let config_dir = args.config_dir.clone().or_else(settings::config_dir);
    let (settings_value, settings_problem) = settings::load_settings(config_dir.as_deref());
    let (appearance, appearance_problem) = settings::appearance(settings_value.as_ref());
    let (shortcut_hints, shortcut_hints_problem) = settings::shortcut_hints(settings_value.as_ref());
    if appearance != Appearance::System {
        set_color_scheme(appearance);
    }
    let (profiles, profile_problems) = profiles::load(settings_value.as_ref());
    let (ai_config, ai_problems) = actions::load(settings_value.as_ref());
    let (publish_command, publish_problem) = crate::blog::publish_command(settings_value.as_ref());
    let initial_agents: Vec<String> = profiles.iter().filter(|p| p.available()).map(|p| p.name.clone()).collect();
    let initial_runners: Vec<(String, bool)> = ai_config.runners.iter().map(|r| (r.name.clone(), r.available())).collect();
    // Kept from the last run even when a file was asked for.
    let agent_text_size = saved_session
        .agent_text_size
        .map_or(ui::AGENT_TEXT_SIZE, |s| (s as f32).clamp(ui::AGENT_TEXT_MIN, ui::AGENT_TEXT_MAX));
    let column_width = saved_session
        .column_width
        .map_or(ui::COLUMN_WIDTH, |w| (w as f32).clamp(ui::COLUMN_MIN, ui::COLUMN_MAX));
    let panel = Panel::new(profiles, agent_text_size);
    *panel.cwd.borrow_mut() = cwd;
    let mut recent = Recent::load(data_dir().map(|d| d.join("recent.json")));
    if let Some(path) = document.path() {
        recent.add(&path);
    }
    // The system the app runs on, as the engine reports it (tests run as
    // Linux everywhere).
    let macos = os() == nsh_core::platform::Os::MacOs;
    let (bindings, keymap_problems) = match &config_dir {
        Some(dir) => commands::load_keymap(&dir.join(settings::KEYMAP_FILE), macos),
        None => commands::keymap(None, macos),
    };
    let bindings = Rc::new(bindings);

    let document_dirty = document.is_dirty();
    let ctx = Ctx {
        title: signal(document.title()),
        document,
        dirty: signal(document_dirty),
        status: signal(SharedString::from("Ready")),
        source_mode: signal(false),
        palette: signal(None),
        panel_shown: signal(false),
        panel,
        document_focused: signal(false),
        conflict: signal(false),
        compare: signal(None),
        ai: Ai {
            config: Rc::new(RefCell::new(ai_config.clone())),
            owner: Owner::current(),
            pending: Rc::new(RefCell::new(None)),
            shown: signal(None),
            next_id: Rc::new(std::cell::Cell::new(1)),
        },
        query: signal(String::new()),
        workspace: signal(None),
        workspace_site: Rc::new(RefCell::new(None)),
        files: signal(Vec::new()),
        sidebar: signal(sidebar),
        column_width: signal(column_width),
        sidebar_focused: signal(false),
        outline: signal(Vec::new()),
        expanded: signal(Vec::new()),
        collapsed: signal(Vec::new()),
        tree_selected: signal(None),
        post_selected: signal(None),
        files_ref: component_ref::<nsh_base::Tree>(),
        outline_ref: component_ref::<nsh_base::Tree>(),
        find: FindBar {
            open: signal(false),
            replace: signal(false),
            query: signal(String::new()),
            with: signal(String::new()),
            status: signal((None, 0)),
            mount: signal(0),
        },
        hits: signal(Vec::new()),
        search_gen: Rc::new(Cell::new(0)),
        session_file,
        remembered: Rc::new(RefCell::new(String::new())),
        session_timer: Rc::new(RefCell::new(None)),
        hint: signal(String::new()),
        source_ref: component_ref::<nsh_base::Editor>(),
        recent: Rc::new(RefCell::new(recent)),
        draft,
        autosave: Rc::new(RefCell::new(None)),
        stats_timer: Rc::new(RefCell::new(None)),
        config_dir: config_dir.clone(),
        bindings: bindings.clone(),
        page: signal(None),
        page_focused: signal(false),
        panel_focused: signal(false),
        returning: Rc::new(Cell::new(false)),
        page_ref: element_ref(),
        page_scroll_ref: element_ref(),
        page_scroll: Rc::new(Cell::new((0.0, 0.0))),
        shortcut_filter: signal(String::new()),
        shortcut_filter_ref: element_ref(),
        shortcut_hints: signal(shortcut_hints),
        appearance: signal(appearance),
        ai_runner: signal(ai_config.chosen.clone()),
        agent_available: signal(initial_agents),
        runner_available: signal(initial_runners),
        site: signal(None),
        posts: signal(Vec::new()),
        post_filter: signal(String::new()),
        posts_ref: component_ref::<nsh_base::Tree>(),
        shortcodes: Rc::new(RefCell::new(Vec::new())),
        fm_mount: signal(0),
        fm_details_open: signal(false),
        fm_node: Rc::new(RefCell::new(None)),
        fm_seen: Rc::new(RefCell::new(String::new())),
        words: signal(String::new()),
        publish_command: Rc::new(publish_command),
    };

    let problems: Vec<String> = keymap_problems
        .into_iter()
        .chain(settings_problem)
        .chain(appearance_problem)
        .chain(shortcut_hints_problem)
        .chain(profile_problems)
        .chain(ai_problems)
        .chain(publish_problem)
        .collect();
    for problem in &problems {
        log::warn!("{problem}");
    }
    if let Some(problem) = problems.first() {
        ctx.say(problem.clone());
    }
    bind(&ctx, &bindings, Region::Global);
    ctx.set_workspace(workspace_root);
    ctx.refresh();

    // A later launch hands its file or folder to this window.
    {
        let ctx = ctx.clone();
        spawn(async move {
            loop {
                let launch = next_second_instance().await;
                ctx.launched(launch);
            }
        });
    }

    {
        let ctx = ctx.clone();
        let pending = RefCell::new(None);
        set_interval(WATCH_PERIOD, move || ctx.watch(&mut pending.borrow_mut()));
    }

    // A focused editor claims every keystroke, so the document's keys come
    // over it; they are bound only while it has the focus, which leaves
    // them to the program when a terminal has it.
    let find_bindings = bindings.clone();
    let document_focused = ctx.document_focused;
    let document_keys = {
        let ctx = ctx.clone();
        let bindings = bindings.clone();
        move || {
            bind(&ctx, &bindings, Region::Document);
            view()
        }
    };

    // A page keeps the document's keys that open something else, and the
    // find key goes to its filter.
    let page_keys = {
        let ctx = ctx.clone();
        let bindings = bindings.clone();
        move || {
            bind_where(&ctx, &bindings, |b| page::PAGE_KEYS.contains(&b.command));
            for binding in bindings.iter().filter(|b| b.command == "find::Find") {
                let ctx = ctx.clone();
                let options = KeyOptions { scope: KeyScope::App, over_focused: OverFocused::Always, ..KeyOptions::default() };
                on_key_with(&binding.key, options, move |_| ctx.focus_page());
            }
            view()
        }
    };

    let rich = {
        let ctx = ctx.clone();
        move || {
            let on_change = ctx.clone();
            let (on_paste, on_select) = (ctx.clone(), ctx.clone());
            rich_editor()
                .editor(ctx.document.session.clone())
                .on_paste_files(move |pasted: &RichEditorPastedFiles| on_paste.paste_files(pasted))
                .on_selection_change(move |_: &RichEditorSelection| on_select.update_hint())
                .classes(ui::document_classes())
                .placeholder("Start writing")
                // Screen readers' name for it; tests type into it by it, as
                // the post's fields are inputs inside it too.
                .accessibility_label("Document")
                .test_id("document")
                .on_focus(move || document_focused.set(true))
                .on_blur(move || document_focused.set(false))
                .on_change(move |_: &RichEditorChange| on_change.edited())
                .flex_1()
                .min_w(px(0.0))
                .into_element()
        }
    };
    let source = {
        let ctx = ctx.clone();
        move || {
            let on_change = ctx.clone();
            editor()
                .default_value(SharedString::from(ctx.document.markdown()))
                .language("markdown")
                .soft_wrap(true)
                .component_ref(&ctx.source_ref)
                .test_id("source")
                .on_focus(move || document_focused.set(true))
                .on_blur(move || document_focused.set(false))
                .on_change(move |_: &SharedString| on_change.edited())
                .flex_1()
                .min_w(px(0.0))
                .into_element()
        }
    };
    let document_view = {
        let source_mode = ctx.source_mode;
        let on_drop = ctx.clone();
        // The session outlives the view, so the rich text view can be made
        // again after source mode with its state, history and selection.
        view()
            .flex_1()
            .on_file_drop(move |dropped: &FileDropEvent| {
                let at = dropped.page_position.and_then(|p| on_drop.document.session.pos_at_page_coords(p));
                on_drop.bring_in_files(&dropped.uris, at);
            })
            .child(dynamic(move || if source_mode.get() { untracked(&source) } else { untracked(&rich) }))
    };

    let panel = ctx.panel.clone();

    // The AI's reply as it comes, under the document.
    let preview = {
        let ctx = ctx.clone();
        let shown = ctx.ai.shown;
        move || {
            let Some(id) = shown.get() else { return view().into_element() };
            let pending = ctx.ai.pending.borrow();
            let Some(p) = pending.as_ref().filter(|p| p.id == id) else { return view().into_element() };
            let (output, state, title) = (p.run.output, p.run.state, p.title.clone());
            let (primary_label, secondary_label, enter_hint, alt_hint) = match p.mode {
                Mode::Replace => ("Replace", "Insert below", "replaces", "inserts below"),
                Mode::Below => ("Insert below", "Replace", "inserts below", "replaces"),
            };
            let show_hints = ctx.shortcut_hints;
            let status = move || match state.get() {
                RunState::Running => "Writing…".to_owned(),
                RunState::Done => "Done".to_owned(),
                RunState::Failed(e) => format!("Failed: {e}"),
            };
            let not_done = move || state.with(|s| !matches!(s, RunState::Done));
            let (apply_main, apply_other, cancel) = (ctx.clone(), ctx.clone(), ctx.clone());
            let mut options = MarkdownOptions::default();
            options.streaming = true;
            let hints_row = view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .child(when(show_hints, move || {
                    let mut bar = view().flex_row().items_center().flex_wrap().gap_3().test_id("ai-preview-hints");
                    if let Some(keys) = ui::shortcut_keys("enter") {
                        bar = bar.child(ui::key_hint(keys, enter_hint));
                    }
                    if let Some(keys) = ui::shortcut_keys("alt+enter") {
                        bar = bar.child(ui::key_hint(keys, alt_hint));
                    }
                    if let Some(keys) = ui::shortcut_keys("escape") {
                        bar = bar.child(ui::key_hint(keys, "discards"));
                    }
                    bar
                }));
            view()
                .border_t_1()
                .border_color(move || theme().border)
                .pt_3()
                .pb_2()
                .gap_2()
                .test_id("ai-preview")
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(text(title).text_xs().flex_1().truncate().text_color(move || theme().muted_foreground))
                        .child(text(status).test_id("ai-status").text_xs().flex_shrink_0().text_color(move || theme().muted_foreground)),
                )
                .child(
                    scroll().max_h(px(280.0)).child(
                        text_view()
                            .markdown(move || output.with(|text| Some(SharedString::from(text.to_owned()))))
                            .options(options)
                            .classes(ui::reply_classes()),
                    ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(hints_row)
                        .child(
                            ui::quiet_button("Discard", "ai::Cancel", "Discard AI reply", || false, move || cancel.run("ai::Cancel"))
                                .tooltip(ui::shortcut_tooltip("Discard AI reply", Some("escape".into()), show_hints)),
                        )
                        .child(ui::push_button(secondary_label, "ai::ApplyOther", false, not_done, move || apply_other.run("ai::ApplyOther")))
                        .child(ui::push_button(primary_label, "ai::Apply", true, not_done, move || apply_main.run("ai::Apply"))),
                )
                .into_element()
        }
    };
    // Front matter shows as the post's fields, in the page.
    crate::doc::front::set_form(Some(blog::front_matter_form(&ctx)));
    // While a reply shows, Enter, Alt+Enter and Escape in the document
    // are its keys.
    {
        let ctx = ctx.clone();
        crate::doc::keys::set_hook(Some(Rc::new(move |key: &str| {
            // `[[` in a blog post links another post.
            if key == "[[" {
                if ctx.ai.shown.get_untracked().is_some() || ctx.site.get_untracked().is_none() {
                    return false;
                }
                let ctx = ctx.clone();
                set_timeout(Duration::ZERO, move || ctx.link_post_palette());
                return true;
            }
            // In a table, Ctrl+Enter adds a row and Ctrl+Shift+Backspace
            // takes one away; elsewhere they stay the editor's.
            let table = match key {
                "mod+enter" => Some("table::AddRowBelow"),
                "mod+shift+backspace" => Some("table::DeleteRow"),
                _ => None,
            };
            if let Some(id) = table {
                if !ctx.document.in_table() {
                    return false;
                }
                let ctx = ctx.clone();
                set_timeout(Duration::ZERO, move || ctx.run(id));
                return true;
            }
            if ctx.ai.shown.get_untracked().is_none() {
                // Escape in the document closes the find bar.
                if key == "escape" && ctx.find.open.get_untracked() {
                    let ctx = ctx.clone();
                    set_timeout(Duration::ZERO, move || ctx.close_find());
                    return true;
                }
                return false;
            }
            let id = match key {
                "enter" => "ai::Apply",
                "alt+enter" => "ai::ApplyOther",
                _ => "ai::Cancel",
            };
            // The editor is in the middle of handling the key: act after.
            let ctx = ctx.clone();
            set_timeout(Duration::ZERO, move || ctx.run(id));
            true
        })));
    }

    // The profiles whose programs are installed (cached off the hot path),
    // as palette items.
    let agent_items = {
        let available = ctx.agent_available;
        move |prefix: &'static str, group: &'static str| {
            available
                .get()
                .into_iter()
                .map(move |name| CommandItem::new(format!("agent:new:{name}"), format!("{prefix}{name}")).group(group))
                .collect::<Vec<_>>()
        }
    };
    let palette = {
        let ctx = ctx.clone();
        move || {
            let mode = ctx.palette.get_untracked().unwrap_or(PaletteMode::Commands);
            let command_items = {
                let bindings = bindings.clone();
                let agent_items = agent_items.clone();
                let actions = ctx.ai.config.borrow().actions.clone();
                move || {
                    COMMANDS
                        .iter()
                        .map(|c| {
                            let item = CommandItem::new(c.id, c.label).group(c.group);
                            let key = commands::shortcut(&bindings, c.id).or(match c.id {
                                "find::Close" | "ai::Cancel" => Some("escape"),
                                "ai::Apply" => Some("enter"),
                                "ai::ApplyOther" => Some("alt+enter"),
                                _ => None,
                            });
                            match key {
                                Some(keys) => item.shortcut(keys.to_owned()),
                                None => item,
                            }
                        })
                        .chain(agent_items("Start ", "Agent"))
                        .chain(actions.iter().map(|a| CommandItem::new(format!("ai:action:{}", a.name), format!("AI: {}", a.name)).group("AI")))
                        .collect::<Vec<_>>()
                }
            };
            let agents_only = {
                let agent_items = agent_items.clone();
                move || agent_items("", "Start in a new tab")
            };
            let shortcodes_items = if mode == PaletteMode::Shortcodes { ctx.blog_items(mode) } else { Vec::new() };
            let placeholder = match mode {
                PaletteMode::Commands => "Type a command",
                PaletteMode::Files => "Go to a file by name",
                PaletteMode::Headings => "Go to a heading",
                PaletteMode::Search => "Search the folder's Markdown files",
                PaletteMode::Agents => "Start an agent",
                PaletteMode::Ask => "Tell the AI what to do with this text",
                PaletteMode::NewPost => "The new post's title",
                PaletteMode::LinkPost => "Link to a post by its title",
                PaletteMode::Shortcodes => "Insert a shortcode",
            };
            // Ask mode lists what was typed as an instruction, then the
            // actions it matches.
            let ask_items = {
                let (query, config) = (ctx.query, ctx.ai.config.clone());
                move || {
                    let q = query.get();
                    let q = q.trim();
                    let mut items = Vec::new();
                    if !q.is_empty() {
                        items.push(CommandItem::new("ai:ask:replace", format!("Rewrite: {q}")).group("Instruction"));
                        items.push(CommandItem::new("ai:ask:below", format!("Write below: {q}")).group("Instruction"));
                    }
                    let lower = q.to_lowercase();
                    items.extend(
                        config
                            .borrow()
                            .actions
                            .iter()
                            .filter(|a| a.name.to_lowercase().contains(&lower))
                            .map(|a| CommandItem::new(format!("ai:action:{}", a.name), a.name.clone()).group("Actions")),
                    );
                    items
                }
            };
            // Recent files first, then the workspace's. Candidates are memoized
            // on (workspace, files) so typing into Quick Open does zero stat()
            // or canonicalize() syscalls and zero HashSet rebuilds per keystroke.
            let file_candidates = if mode == PaletteMode::Files {
                let recent_existing: Vec<PathBuf> = ctx.recent.borrow().paths.iter().filter(|p| p.is_file()).cloned().collect();
                let (workspace, files) = (ctx.workspace, ctx.files);
                Some(computed(move || {
                    let root = workspace.get().map(|r| crate::platform::canonical(&r));
                    let mut seen = HashSet::new();
                    let mut candidates: Vec<(String, String)> = Vec::new();
                    let shown = |path: &Path| match root.as_ref().and_then(|r| path.strip_prefix(r).ok()) {
                        Some(relative) => crate::platform::slashed(relative),
                        None => path.display().to_string(),
                    };
                    for path in &recent_existing {
                        if seen.insert(path.clone()) {
                            candidates.push((format!("open:{}", path.display()), shown(path)));
                        }
                    }
                    if let Some(root) = &root {
                        files.with(|list| {
                            for file in list {
                                let path = root.join(file);
                                if seen.insert(path.clone()) {
                                    candidates.push((format!("open:{}", path.display()), crate::platform::slashed(file)));
                                }
                            }
                        });
                    }
                    candidates
                }))
            } else {
                None
            };
            let file_items = {
                let query = ctx.query;
                move || {
                    let Some(candidates) = file_candidates else { return Vec::new() };
                    let q = query.get();
                    candidates.with(|list| {
                        fuzzy::rank(&q, list.iter().map(|c| c.1.as_str()))
                            .into_iter()
                            .take(200)
                            .map(|i| CommandItem::new(list[i].0.clone(), list[i].1.clone()))
                            .collect::<Vec<_>>()
                    })
                }
            };
            let heading_items = {
                let (query, outline) = (ctx.query, ctx.outline);
                move || {
                    let query = query.get();
                    outline.with(|headings| {
                        fuzzy::rank(&query, headings.iter().map(|h| h.text.as_str()))
                            .into_iter()
                            .map(|i| {
                                let h = &headings[i];
                                CommandItem::new(format!("heading:{}", h.pos), format!("{} {}", "#".repeat(h.level as usize), h.text))
                            })
                            .collect::<Vec<_>>()
                    })
                }
            };
            let hit_items = {
                let hits = ctx.hits;
                move || {
                    hits.with(|list| {
                        list.iter()
                            .enumerate()
                            .map(|(i, h)| CommandItem::new(format!("hit:{i}"), format!("{}:{}  {}", crate::platform::slashed(&h.path), h.line, h.text)))
                            .collect::<Vec<_>>()
                    })
                }
            };
            let own_items = !matches!(mode, PaletteMode::Commands | PaletteMode::Agents | PaletteMode::Shortcodes);
            let ask = matches!(mode, PaletteMode::Ask | PaletteMode::NewPost);
            let blog_items = {
                let ctx = ctx.clone();
                move || ctx.blog_items(mode)
            };
            let on_query = ctx.clone();
            let (close, close_too) = (ctx.clone(), ctx.clone());
            let on_select = ctx.clone();
            let show_hints = ctx.shortcut_hints;
            let palette_row = move |entry: &CommandEntry| {
                let key = entry.shortcut.as_ref().map(|s| s.to_string());
                let key_for_body = key.clone();
                view()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .w_full()
                    .child(text(entry.label.clone()).text_sm().flex_1().min_w(px(0.0)).truncate())
                    .child(when(
                        move || show_hints.get() && key.is_some(),
                        move || {
                            key_for_body
                                .as_deref()
                                .and_then(ui::shortcut_keys)
                                .map(IntoElement::into_element)
                                .unwrap_or_else(|| view().into_element())
                        },
                    ))
            };
            let empty_text = match mode {
                PaletteMode::Commands => "No matching commands",
                PaletteMode::Files => "No matching files",
                PaletteMode::Headings => "No matching headings",
                PaletteMode::Search => "No matching lines",
                PaletteMode::Agents => "No installed agents found",
                PaletteMode::Ask => "Type an instruction or choose an action",
                PaletteMode::NewPost => "Type a title for the new post",
                PaletteMode::LinkPost => "No matching posts",
                PaletteMode::Shortcodes => "No matching shortcodes",
            };
            let palette_empty = view()
                .px_3()
                .py_4()
                .items_center()
                .child(text(empty_text).text_xs().text_color(move || theme().muted_foreground));
            let palette_footer = when(show_hints, move || {
                let mut bar = view()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().muted)
                    .test_id("palette-footer");
                if mode != PaletteMode::NewPost {
                    bar = bar.child(ui::key_hint(ui::literal_keys(&["↑", "↓"]), "Navigate"));
                }
                let enter_label = match mode {
                    PaletteMode::Commands => "Run",
                    PaletteMode::Files | PaletteMode::Headings | PaletteMode::Search => "Open",
                    PaletteMode::Agents => "Start",
                    PaletteMode::Ask => "Apply",
                    PaletteMode::NewPost => "Create",
                    PaletteMode::LinkPost => "Insert link",
                    PaletteMode::Shortcodes => "Insert",
                };
                if let Some(keys) = ui::shortcut_keys("enter") {
                    bar = bar.child(ui::key_hint(keys, enter_label));
                }
                if let Some(keys) = ui::shortcut_keys("escape") {
                    bar = bar.child(ui::key_hint(keys, "Close"));
                }
                bar
            });
            dialog().animation(ModalAnimation::Fade).on_cancel(move || close.close_palette()).child(
                view().flex_1().items_center().px_4().pt(px(80.0)).child(
                    command()
                        .items(move || match mode {
                            PaletteMode::Commands => command_items(),
                            PaletteMode::Agents => agents_only(),
                            PaletteMode::Shortcodes => shortcodes_items.clone(),
                            PaletteMode::Ask => ask_items(),
                            PaletteMode::Files => file_items(),
                            PaletteMode::Headings => heading_items(),
                            PaletteMode::Search => hit_items(),
                            PaletteMode::NewPost | PaletteMode::LinkPost => blog_items(),
                        })
                        .filterable(!own_items)
                        .on_query_change(move |q: &SharedString| {
                            if own_items {
                                on_query.query.set(q.to_string());
                            }
                            if mode == PaletteMode::Search {
                                on_query.search(q.to_string());
                            }
                        })
                        .placeholder(placeholder)
                        .accessibility_label("Commands")
                        .auto_focus(true)
                        .test_id("palette")
                        .render_item(palette_row)
                        .empty(palette_empty)
                        .footer(palette_footer)
                        .on_select(move |id: &SharedString| {
                            on_select.close_palette();
                            // Under the window, not the palette: tasks the
                            // command starts (a file dialog, a scan) would
                            // end with the palette as it closes.
                            on_select.ai.owner.run(|| on_select.run(id));
                        })
                        .on_cancel(move || close_too.close_palette())
                        .w_full()
                        .max_w(px(if own_items && !ask { 640.0 } else { 520.0 }))
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
                        .overflow_hidden()
                        .search_class("h-10 px-3 text-sm text-foreground")
                        .list_class("max-h-80 p-1")
                        .group_class("px-2 py-1 text-xs text-muted-foreground")
                        .item_class("h-8 px-2 justify-center rounded-md focus:bg-accent"),
                ),
            )
        }
    };
    let banner = {
        let ctx = ctx.clone();
        move || {
            let action = |label: &'static str, id: &'static str| {
                let ctx = ctx.clone();
                ui::push_button(label, id, false, || false, move || ctx.run(id))
            };
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().accent)
                .child(
                    text("The file changed on disk where you edited too. Your version stays unsaved until you choose.")
                        .text_sm()
                        .flex_1(),
                )
                .child(action("Compare", "doc::Compare"))
                .child(action("Take the file's", "doc::TakeTheirs"))
                .child(action("Keep mine", "doc::KeepMine"))
        }
    };
    let compare_open = {
        let compare = ctx.compare;
        move || compare.get().is_some()
    };
    let compare = {
        let ctx = ctx.clone();
        move || {
            let (theirs, mine) = ctx.compare.get_untracked().unwrap_or_default();
            let close = ctx.compare;
            let (take_theirs, keep_mine, close_btn) = (ctx.clone(), ctx.clone(), ctx.compare);
            dialog().animation(ModalAnimation::Fade).on_cancel(move || close.set(None)).child(
                view().flex_1().p(px(32.0)).child(
                    view()
                        .flex_1()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(move || theme().border)
                                .child(text("On disk").text_xs().flex_1().text_color(move || theme().muted_foreground))
                                .child(text("Yours").text_xs().flex_1().text_color(move || theme().muted_foreground))
                                .child(ui::push_button("Take the file's", "compare::TakeTheirs", false, || false, move || {
                                    take_theirs.run("doc::TakeTheirs");
                                }))
                                .child(ui::push_button("Keep mine", "compare::KeepMine", false, || false, move || {
                                    keep_mine.run("doc::KeepMine");
                                }))
                                .child(ui::quiet_button("Close", "compare::Close", "Close comparison", || false, move || {
                                    close_btn.set(None);
                                })),
                        )
                        .child(
                            diff_view()
                                .old_value(Some(SharedString::from(theirs)))
                                .new_value(Some(SharedString::from(mine)))
                                .language(Some(SharedString::from("markdown")))
                                .soft_wrap(true)
                                .test_id("compare")
                                .flex_1(),
                        ),
                ),
            )
        }
    };
    let palette_open = {
        let palette = ctx.palette;
        move || palette.get().is_some()
    };

    // A tree row: indented by depth, a chevron on folders that turns when expanded.
    let row = |entry: &TreeEntry| {
        let chevron = if entry.folder {
            view()
                .w(px(12.0))
                .items_center()
                .justify_center()
                .app_class("transition-transform group-aria-expanded:rotate-90")
                .child(text("›").text_xs().text_color(move || theme().muted_foreground))
        } else {
            view().w(px(12.0))
        };
        view()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .pl(px(entry.depth as f32 * 14.0))
            .child(chevron)
            .child(text(entry.label.clone()).text_size(Points(13.0)).truncate())
    };
    let row_class = "group h-8 px-2.5 rounded-md justify-center hover:bg-(--sidebar-hover) selected:bg-(--sidebar-active) focus-visible:ring-1 focus-visible:ring-ring";
    let files_tree = {
        let ctx = ctx.clone();
        move || {
            let (files, workspace, expanded, selected) = (ctx.files, ctx.workspace, ctx.expanded, ctx.tree_selected);
            let open = ctx.clone();
            let items = move || {
                fn items(entries: Vec<workspace::Entry>) -> Vec<TreeItem> {
                    entries
                        .into_iter()
                        .map(|e| {
                            let item = TreeItem::new(e.path.to_string_lossy().into_owned(), e.name);
                            match e.children {
                                Some(children) => item.children(items(children)),
                                None => item,
                            }
                        })
                        .collect()
                }
                files.with(|list| items(workspace::tree(list)))
            };
            let empty_message = computed(move || match (workspace.with(Option::is_some), files.with(Vec::is_empty)) {
                (false, _) => Some("No folder is open: Open Folder…"),
                (true, true) => Some("No Markdown files here"),
                _ => None,
            });
            view()
                .flex_1()
                .min_h(px(0.0))
                .child(when(
                    move || empty_message.with(Option::is_some),
                    move || {
                        text(move || empty_message.get().unwrap_or_default())
                            .text_xs()
                            .px_6()
                            .py_3()
                            .text_color(move || theme().muted_foreground)
                    },
                ))
                .child(
                    tree()
                        .items(items)
                        .expanded(move || Some(expanded.get()))
                        .on_expanded_change(move |ids: &Vec<SharedString>| expanded.set(ids.clone()))
                        .selected(move || selected.get())
                        .on_selected_change(move |id: &SharedString| selected.set(Some(id.clone())))
                        .on_action(move |id: &SharedString| {
                            let Some(root) = open.workspace.get_untracked() else { return };
                            let path = root.join(id.as_str());
                            if path.is_file() {
                                open.open_path(path);
                            }
                        })
                        .item_class(row_class)
                        .render_item(row)
                        .accessibility_label("Files")
                        .component_ref(&ctx.files_ref)
                        .test_id("files")
                        .list_class("px-4 pb-3 gap-0.5")
                        .flex_1(),
                )
                .into_element()
        }
    };
    let outline_tree = {
        let ctx = ctx.clone();
        move || {
            let (outline, collapsed) = (ctx.outline, ctx.collapsed);
            // Key each heading by structural identity `(level, occurrence, text)`
            // rather than character offset so edits above a collapsed section
            // never shift its ID and unexpectedly expand it.
            let model = computed(move || {
                outline.with(|headings| {
                    let mut counts: HashMap<(u8, &str), usize> = HashMap::new();
                    let mut ids: Vec<SharedString> = Vec::with_capacity(headings.len());
                    let mut pos_by_id: HashMap<SharedString, usize> = HashMap::with_capacity(headings.len());
                    for h in headings {
                        let occ = counts.entry((h.level, h.text.as_str())).or_insert(0);
                        let id = SharedString::from(format!("h:{}:{}:{}", h.level, *occ, h.text));
                        *occ += 1;
                        pos_by_id.insert(id.clone(), h.pos);
                        ids.push(id);
                    }
                    fn nest(headings: &[Heading], ids: &[SharedString], at: &mut usize, level: u8) -> Vec<TreeItem> {
                        let mut out = Vec::new();
                        while let Some(h) = headings.get(*at).filter(|h| h.level > level) {
                            let id = ids[*at].clone();
                            *at += 1;
                            let children = nest(headings, ids, at, h.level);
                            out.push(TreeItem::new(id, h.text.clone()).children(children));
                        }
                        out
                    }
                    let items = nest(headings, &ids, &mut 0, 0);
                    (items, ids, pos_by_id)
                })
            });
            let (go, act) = (ctx.clone(), ctx.clone());
            view()
                .flex_1()
                .min_h(px(0.0))
                .child(when(
                    move || outline.with(Vec::is_empty),
                    move || text("No headings").text_xs().px_6().py_3().text_color(move || theme().muted_foreground),
                ))
                .child(
                    tree()
                        .items(move || model.with(|(items, _, _)| items.clone()))
                        .expanded(move || {
                            let hidden: HashSet<SharedString> = collapsed.with(|c| c.iter().cloned().collect());
                            Some(model.with(|(_, ids, _)| ids.iter().filter(|id| !hidden.contains(*id)).cloned().collect()))
                        })
                        .on_expanded_change(move |ids: &Vec<SharedString>| {
                            let open: HashSet<&SharedString> = ids.iter().collect();
                            collapsed.set(model.with_untracked(|(_, all, _)| all.iter().filter(|id| !open.contains(id)).cloned().collect()));
                        })
                        // Moving through the outline shows each heading;
                        // Return goes there.
                        .on_selected_change(move |id: &SharedString| {
                            if let Some(pos) = model.with_untracked(|(_, _, map)| map.get(id).copied()) {
                                go.leave_page();
                                go.document.go_to_heading(pos);
                            }
                        })
                        .on_action(move |id: &SharedString| {
                            if let Some(pos) = model.with_untracked(|(_, _, map)| map.get(id).copied()) {
                                act.run(&format!("heading:{pos}"));
                            }
                        })
                        .item_class(row_class)
                        .render_item(row)
                        .accessibility_label("Outline")
                        .component_ref(&ctx.outline_ref)
                        .test_id("outline")
                        .list_class("px-4 pb-3 gap-0.5")
                        .flex_1(),
                )
                .into_element()
        }
    };
    let posts_list = blog::posts_list(&ctx);
    let sidebar_view = {
        let ctx = ctx.clone();
        let area = element_ref();
        let focused = ctx.sidebar_focused;
        area.on_focus_in(move || focused.set(true));
        area.on_focus_out(move || focused.set(false));
        let shown = ctx.sidebar;
        let tabs = element_ref();
        let tabs_focused = signal(false);
        tabs.on_focus_in(move || tabs_focused.set(true));
        tabs.on_focus_out(move || tabs_focused.set(false));
        let tab = {
            let ctx = ctx.clone();
            move |label: &'static str, what: Sidebar, cmd_id: &'static str| {
                let run_ctx = ctx.clone();
                let key = ctx.shortcut(cmd_id);
                ui::sidebar_tab(
                    label,
                    format!("sidebar-{}", what.name()),
                    move || shown.get() == Some(what),
                    move || {
                        // The arrow keys press each tab they reach, so the
                        // focus stays on the tabs; Enter goes into the list.
                        if !tabs_focused.get_untracked() {
                            run_ctx.show_sidebar(what);
                        } else if shown.get_untracked() == Some(what) {
                            run_ctx.focus_sidebar();
                        } else {
                            run_ctx.switch_sidebar(what);
                        }
                    },
                )
                .tooltip(ui::shortcut_tooltip(format!("Show {label}"), key, ctx.shortcut_hints))
            }
        };
        let site = ctx.site;
        view()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .element_ref(&area)
            .test_id("sidebar")
            .bg(ui::sidebar_surface)
            .border_r_1()
            .border_color(move || theme().border)
            .child(ui::sidebar_top_bar(view().element_ref(&tabs).child(
                ui::sidebar_tabs()
                    .child(tab("Files", Sidebar::Files, "view::ShowFiles"))
                    .child(tab("Outline", Sidebar::Outline, "view::ShowOutline"))
                    .child(when(
                        move || site.with(Option::is_some),
                        move || tab("Posts", Sidebar::Posts, "view::ShowPosts"),
                    )),
            )))
            .child(dynamic(move || match shown.get() {
                Some(Sidebar::Outline) => untracked(&outline_tree),
                Some(Sidebar::Posts) => untracked(&posts_list),
                _ => untracked(&files_tree),
            }))
    };

    let find_bar = {
        let ctx = ctx.clone();
        move || {
            ctx.find.mount.get();
            let find = ctx.find;
            let (on_change, on_submit, on_key) = (ctx.clone(), ctx.clone(), ctx.clone());
            let query = find_field()
                .default_value(find.query.get_untracked())
                .placeholder("Find")
                .auto_focus(true)
                .test_id("find-query")
                .on_change(move |q: &str| {
                    on_change.find.query.set(q.to_owned());
                    on_change.document.find(q);
                    on_change.update_find_status();
                })
                .on_submit(move |_: &str| on_submit.find_step(true))
                .on_key_press(move |key: &str| {
                    if key == "Escape" {
                        on_key.close_find();
                    }
                });
            let no_matches = move || find.status.with(|(_, count)| *count == 0);
            let status = move || {
                let (current, count) = find.status.get();
                match (current, count) {
                    _ if find.query.get().is_empty() => String::new(),
                    (_, 0) => "No results".to_owned(),
                    (Some(at), n) => format!("{at} of {n}"),
                    (None, n) => format!("{n} found"),
                }
            };
            let replace_row = {
                let ctx = ctx.clone();
                move || {
                    let (on_change, on_submit, on_key) = (ctx.clone(), ctx.clone(), ctx.clone());
                    let with = find_field()
                        .default_value(find.with.get_untracked())
                        .placeholder("Replace with")
                        .test_id("find-with")
                        .on_change(move |w: &str| on_change.find.with.set(w.to_owned()))
                        .on_submit(move |_: &str| on_submit.replace_current())
                        .on_key_press(move |key: &str| {
                            if key == "Escape" {
                                on_key.close_find();
                            }
                        });
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(with)
                        .child(find_button(&ctx, "Replace", "Replace current match", "find::ReplaceOne", Some("enter".into()), no_matches))
                        .child(find_button(&ctx, "All", "Replace all matches", "find::ReplaceAll", ctx.shortcut("find::ReplaceAll"), no_matches))
                }
            };
            view()
                .gap_2()
                .pt_3()
                .pb_2()
                .border_b_1()
                .border_color(move || theme().border)
                .test_id("find-bar")
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(query)
                        .child(text(status).test_id("find-status").text_xs().w(px(64.0)).text_center().text_color(move || theme().muted_foreground))
                        .child(find_button(&ctx, "↑", "Previous match", "find::Previous", ctx.shortcut("find::Previous"), no_matches))
                        .child(find_button(&ctx, "↓", "Next match", "find::Next", ctx.shortcut("find::Next"), no_matches))
                        .child(find_button(&ctx, "Close", "Close find bar", "find::Close", Some("escape".into()), || false)),
                )
                .child(when(find.replace, replace_row))
                .into_element()
        }
    };
    let find_keys = {
        let ctx = ctx.clone();
        let bindings = find_bindings;
        move || {
            bind(&ctx, &bindings, Region::Find);
            view()
        }
    };
    let title = {
        let (title, dirty, source_mode, page) = (ctx.title, ctx.dirty, ctx.source_mode, ctx.page);
        move || {
            if let Some(page) = page.get() {
                return page.title().to_owned();
            }
            let mut text = title.get();
            if dirty.get() {
                text.push_str(" •");
            }
            if source_mode.get() {
                text.push_str("  (source)");
            }
            text
        }
    };

    let (on_new_agent_tab, on_agent_empty) = (ctx.clone(), ctx.clone());
    let panel_area = element_ref();
    let panel_focused = ctx.panel_focused;
    panel_area.on_focus_in(move || panel_focused.set(true));
    panel_area.on_focus_out(move || panel_focused.set(false));

    let page = ctx.page;
    let page_shown = move || page.get().is_some();
    // Escape leaves a page, unless something over it or the terminal, whose
    // programs use the key, wants it.
    let page_escapes = {
        let (palette, compare) = (ctx.palette, ctx.compare);
        computed(move || page_shown() && !panel_focused.get() && palette.with(Option::is_none) && compare.with(Option::is_none))
    };
    let finding = {
        let open = ctx.find.open;
        computed(move || open.get() && !page_shown())
    };

    view()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            h_resizable()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    resizable_panel()
                        .size(px(276.0))
                        .min_size(px(188.0))
                        .visible({
                            let sidebar = ctx.sidebar;
                            move || sidebar.get().is_some()
                        })
                        .child(sidebar_view),
                )
                .child(resizable_panel().child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(ui::pane_title_bar(
                            {
                                let sidebar = ctx.sidebar;
                                move || sidebar.get().is_none()
                            },
                            {
                                let panel_shown = ctx.panel_shown;
                                move || !panel_shown.get()
                            },
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .h(px(36.0))
                                .px_3()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .child(text(title).test_id("title").text_sm().truncate().text_color(move || theme().muted_foreground)),
                        ))
                        .child(when(ctx.conflict, banner))
                        .child(
                            view()
                                .flex_1()
                                .min_h(px(0.0))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_h(px(0.0))
                                        .items_center()
                                        // Under a page the document keeps its
                                        // layout, and so its scroll position.
                                        .style_when(page_shown, |s| s.invisible())
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_h(px(0.0))
                                                .w_full()
                                                .max_w({
                                                    let width = ctx.column_width;
                                                    move || px(width.get())
                                                })
                                                .px_8()
                                                .child(when(ctx.find.open, find_bar))
                                                .child(document_view)
                                                .child(dynamic(preview)),
                                        ),
                                )
                                .child(when(page_shown, page::page_view(&ctx))),
                        ),
                ))
                .child(
                    resizable_panel()
                        .size(px(460.0))
                        .min_size(px(240.0))
                        .visible(ctx.panel_shown)
                        .child(view().flex_1().min_w(px(0.0)).min_h(px(0.0)).element_ref(&panel_area).child(panel.view(
                            ctx.shortcut_hints,
                            ctx.shortcut("agent::NewTab"),
                            ctx.shortcut("agent::CloseTab"),
                            move || on_new_agent_tab.open_palette(PaletteMode::Agents),
                            move || {
                                on_agent_empty.panel_shown.set(false);
                                on_agent_empty.focus_document();
                            },
                        ))),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_3()
                .py_1()
                .border_t_1()
                .border_color(move || theme().border)
                .child(text(ctx.status).test_id("status").text_xs().flex_1().min_w(px(0.0)).truncate().text_color(move || theme().muted_foreground))
                .child(
                    text({
                        let hint = ctx.hint;
                        move || if page_shown() { String::new() } else { hint.get() }
                    })
                    .test_id("hint")
                    .text_xs()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(move || theme().muted_foreground),
                )
                .child(
                    text({
                        let words = ctx.words;
                        move || if page_shown() { String::new() } else { words.get() }
                    })
                    .test_id("words")
                    .text_xs()
                    .flex_shrink_0()
                    .text_color(move || theme().muted_foreground),
                ),
        )
        .child(when(document_focused, document_keys))
        .child(when(finding, find_keys))
        .child(when(ctx.page_focused, page_keys))
        .child(when(page_escapes, page::escape_key(&ctx)))
        .child(when(palette_open, palette))
        .child(when(compare_open, compare))
}
