//! The window: title bar, the document (rich text or source), the agent
//! panel beside it, the palette over both, and the keys, autosave and
//! file watching that tie them together.

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use nsh_base::{
    CommandItem, EditorApi, command, diff_view, dialog, editor, h_resizable, resizable_panel,
    rich_editor::view::{RichEditorChange, rich_editor}, theme, title_bar,
};
use nsh_core::{
    element::{KeyOptions, KeyScope, Spawned},
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    keymap::OverFocused,
    prelude::*,
};
use serde_json::{Value, json};

use crate::{
    agent::{panel::Panel, profiles},
    commands::{self, Binding, COMMANDS, Region},
    doc::{DiskChange, Document, disk::Stamp},
    markdown,
    settings::{self, Draft, Recent},
    ui,
};

/// How long after the last edit the document is written.
const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);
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
    Recent,
    Agents,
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
    source_ref: ComponentRef<nsh_base::Editor>,
    recent: Rc<RefCell<Recent>>,
    draft: Draft,
    autosave: Rc<RefCell<Option<Spawned<()>>>>,
}

impl Ctx {
    fn say(&self, text: impl Into<String>) {
        self.status.set(SharedString::from(text.into()));
    }

    fn refresh(&self) {
        self.title.set(self.document.title());
        self.dirty.set(self.document.is_dirty());
        self.conflict.set(self.document.has_conflict());
    }

    fn focus_document(&self) {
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

    fn cycle_focus(&self) {
        if self.document_focused.get_untracked() {
            self.focus_terminal();
        } else {
            self.focus_document();
        }
    }

    /// The document's file as the agent's folder sees it, and its full path.
    fn file_names(&self) -> Option<(String, String)> {
        let path = std::path::absolute(self.document.path()?).ok()?;
        let cwd = self.panel.cwd.borrow().clone();
        let relative = cwd.as_ref().and_then(|c| path.strip_prefix(c).ok()).map(|p| p.display().to_string());
        let full = path.display().to_string();
        Some((relative.unwrap_or_else(|| full.clone()), full))
    }

    /// Pastes what `make` gives for the document's excerpt into the
    /// shown agent tab.
    fn send(&self, reference: bool) {
        self.sync_source();
        let Some((session, profile)) = self.panel.active() else {
            self.say("No agent is running: start one first (New Agent Tab)");
            self.palette.set(Some(PaletteMode::Agents));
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
                            if ctx.panel.cwd.borrow().is_none() {
                                *ctx.panel.cwd.borrow_mut() = folder_of(Some(path.clone()));
                            }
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
        if !self.leave_document() {
            return;
        }
        self.source_mode.set(false);
        match self.document.load(path.clone()) {
            Ok(()) => {
                *self.panel.cwd.borrow_mut() = folder_of(Some(path.clone()));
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
        self.source_mode.set(false);
        if let Err(e) = self.document.replace(None, "") {
            self.say(e);
        }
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

    /// Called after every edit: writes the document a moment later.
    fn edited(&self) {
        self.dirty.set(self.document.is_dirty() || self.source_mode.get_untracked());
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
                self.say("Reloaded: the file changed on disk (Ctrl+Z takes it back)");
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
                self.say(if keep_mine { "Kept your version: it is on disk now" } else { "Took the version on disk (Ctrl+Z takes it back)" });
            }
            Err(e) => self.say(e),
        }
        self.refresh();
        self.focus_document();
    }

    fn run(&self, id: &str) {
        if let Some(path) = id.strip_prefix("recent:") {
            self.open_path(PathBuf::from(path));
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
                let open = self.palette.get_untracked().is_some();
                self.palette.set((!open).then_some(PaletteMode::Commands));
            }
            "file::New" => self.new_file(),
            "file::Open" => self.open(),
            "file::Save" => self.save(),
            "file::SaveAs" => self.save_as(),
            "file::QuickOpen" => self.palette.set(Some(PaletteMode::Recent)),
            "file::RevealSettings" => match settings::config_dir() {
                Some(dir) => {
                    let _ = std::fs::create_dir_all(&dir);
                    drop(open_path(dir));
                }
                None => self.say("No config folder (HOME is not set)"),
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
            "view::CycleFocus" | "view::CycleFocusBack" => self.cycle_focus(),
            "agent::NewTab" => self.palette.set(Some(PaletteMode::Agents)),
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
            "agent::SendReference" => self.send(true),
            "agent::SendSelection" => self.send(false),
            _ => match id.strip_prefix("edit::Heading").and_then(|n| n.parse::<u64>().ok()) {
                Some(level) => self.format("toggleHeading", json!({ "level": level })),
                None => log::warn!("unknown command {id}"),
            },
        }
    }
}

fn bind(ctx: &Ctx, bindings: &[Binding], region: Region) {
    let options = KeyOptions {
        scope: KeyScope::App,
        over_focused: OverFocused::Always,
        ..KeyOptions::default()
    };
    for binding in bindings.iter().filter(|b| b.region == region) {
        let ctx = ctx.clone();
        let id = binding.command;
        on_key_with(&binding.key, options, move |_| ctx.run(id));
    }
}

/// The main window's content.
pub fn shell() -> impl IntoElement {
    ui::install_theme();
    let args = crate::startup::args();
    let document = match args.file.clone().map(Document::open) {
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
    let cwd = folder_of(document.path()).or_else(|| std::env::current_dir().ok());
    let (settings_value, settings_problem) = settings::load_settings();
    let (profiles, profile_problems) = profiles::load(settings_value.as_ref());
    let panel = Panel::new(profiles);
    *panel.cwd.borrow_mut() = cwd;
    let mut recent = Recent::load(data_dir().map(|d| d.join("recent.json")));
    if let Some(path) = document.path() {
        recent.add(&path);
    }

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
        source_ref: component_ref::<nsh_base::Editor>(),
        recent: Rc::new(RefCell::new(recent)),
        draft,
        autosave: Rc::new(RefCell::new(None)),
    };

    let (bindings, problems) = match settings::keymap_path() {
        Some(path) => commands::load_keymap(&path),
        None => commands::keymap(None),
    };
    let problems: Vec<String> = problems.into_iter().chain(settings_problem).chain(profile_problems).collect();
    for problem in &problems {
        log::warn!("{problem}");
    }
    if let Some(problem) = problems.first() {
        ctx.say(problem.clone());
    }
    bind(&ctx, &bindings, Region::Global);

    {
        let ctx = ctx.clone();
        let pending = RefCell::new(None);
        set_interval(WATCH_PERIOD, move || ctx.watch(&mut pending.borrow_mut()));
    }

    // A focused editor claims every keystroke, so the document's keys come
    // over it; they are bound only while it has the focus, which leaves
    // them to the program when a terminal has it.
    let document_focused = ctx.document_focused;
    let document_keys = {
        let ctx = ctx.clone();
        let bindings = bindings.clone();
        move || {
            bind(&ctx, &bindings, Region::Document);
            view()
        }
    };

    let rich = {
        let ctx = ctx.clone();
        move || {
            let on_change = ctx.clone();
            rich_editor()
                .editor(ctx.document.session.clone())
                .classes(ui::document_classes())
                .placeholder("Start writing")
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
        // The session outlives the view, so the rich text view can be made
        // again after source mode with its state, history and selection.
        view().flex_1().child(dynamic(move || if source_mode.get() { untracked(&source) } else { untracked(&rich) }))
    };

    let panel = ctx.panel.clone();

    // The profiles whose programs are installed, as palette items.
    let agent_items = {
        let profiles = ctx.panel.profiles.clone();
        move |prefix: &'static str, group: &'static str| {
            profiles
                .iter()
                .filter(|p| p.available())
                .map(move |p| CommandItem::new(format!("agent:new:{}", p.name), format!("{prefix}{}", p.name)).group(group))
                .collect::<Vec<_>>()
                .into_iter()
        }
    };
    let palette = {
        let ctx = ctx.clone();
        move || {
            let mode = ctx.palette.get_untracked().unwrap_or(PaletteMode::Commands);
            let items: Vec<CommandItem> = match mode {
                PaletteMode::Commands => COMMANDS
                    .iter()
                    .map(|c| {
                        let item = CommandItem::new(c.id, c.label).group(c.group);
                        match commands::shortcut(&bindings, c.id) {
                            Some(keys) => item.shortcut(keys.to_owned()),
                            None => item,
                        }
                    })
                    .chain(agent_items("Start ", "Agent"))
                    .collect(),
                PaletteMode::Agents => agent_items("", "Start in a new tab").collect(),
                PaletteMode::Recent => ctx
                    .recent
                    .borrow()
                    .paths
                    .iter()
                    .map(|p| {
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let dir = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
                        CommandItem::new(format!("recent:{}", p.display()), name).group(dir)
                    })
                    .collect(),
            };
            let placeholder = match mode {
                PaletteMode::Commands => "Type a command",
                PaletteMode::Recent => "Open a recent file",
                PaletteMode::Agents => "Start an agent",
            };
            let close = ctx.palette;
            let on_select = ctx.clone();
            dialog().on_cancel(move || close.set(None)).child(
                view().flex_1().items_center().pt(px(80.0)).child(
                    command()
                        .items(items)
                        .placeholder(placeholder)
                        .accessibility_label("Commands")
                        .auto_focus(true)
                        .test_id("palette")
                        .on_select(move |id: &SharedString| {
                            on_select.palette.set(None);
                            on_select.run(id);
                        })
                        .on_cancel(move || close.set(None))
                        .w(px(520.0))
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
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
            let button = |label: &'static str, id: &'static str| {
                let ctx = ctx.clone();
                view()
                    .px_3()
                    .h(px(26.0))
                    .justify_center()
                    .rounded(move || theme().radius)
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().background)
                    .test_id(id)
                    .on_press(move |_: &PressEvent| ctx.run(id))
                    .child(text(label).text_xs())
            };
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_4()
                .py_2()
                .bg(move || theme().accent)
                .child(
                    text("The file changed on disk where you edited too. Your version stays unsaved until you choose.")
                        .text_sm()
                        .flex_1(),
                )
                .child(button("Compare", "doc::Compare"))
                .child(button("Take the file's", "doc::TakeTheirs"))
                .child(button("Keep mine", "doc::KeepMine"))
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
            dialog().on_cancel(move || close.set(None)).child(
                view().flex_1().p(px(40.0)).child(
                    view()
                        .flex_1()
                        .rounded(move || theme().radius)
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().popover)
                        .child(
                            view()
                                .flex_row()
                                .px_3()
                                .py_2()
                                .child(text("On disk").text_xs().flex_1().text_color(move || theme().muted_foreground))
                                .child(text("Yours (Escape closes)").text_xs().flex_1().text_color(move || theme().muted_foreground)),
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
    let title = {
        let (title, dirty, source_mode) = (ctx.title, ctx.dirty, ctx.source_mode);
        move || {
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

    view()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            title_bar().child(
                view()
                    .flex_1()
                    .h(px(36.0))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .child(text(title).test_id("title").text_sm().text_color(move || theme().muted_foreground)),
            ),
        )
        .child(when(ctx.conflict, banner))
        .child(
            h_resizable()
                .flex_1()
                .child(resizable_panel().child(
                    view().flex_1().items_center().child(view().flex_1().w_full().max_w(px(ui::COLUMN_WIDTH)).px_8().child(document_view)),
                ))
                .child(resizable_panel().size(px(460.0)).min_size(px(240.0)).visible(ctx.panel_shown).child(panel.view())),
        )
        .child(
            text(ctx.status)
                .test_id("status")
                .text_xs()
                .px_3()
                .py_1()
                .text_color(move || theme().muted_foreground),
        )
        .child(when(document_focused, document_keys))
        .child(when(palette_open, palette))
        .child(when(compare_open, compare))
}
