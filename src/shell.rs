//! The window: title bar, the document (rich text or source), the agent
//! panel beside it, the palette over both, and the keys, autosave and
//! file watching that tie them together.

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use nsh_base::{
    CommandItem, EditorApi, Terminal, TerminalApi, command, dialog, editor, h_resizable, resizable_panel,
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
    commands::{self, Binding, COMMANDS, Region},
    doc::{DiskChange, Document, disk::Stamp},
    markdown,
    settings::{self, Draft, Recent},
    term::{pty::PtyCommand, session::terminal_session},
    ui,
};

/// How long after the last edit the document is written.
const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);
/// How often the file is looked at for changes by other programs.
const WATCH_PERIOD: Duration = Duration::from_millis(400);

fn shell_program() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned())
}

/// The command an agent id starts, in `cwd`.
fn agent_command(program: &str, cwd: Option<&PathBuf>) -> PtyCommand {
    let mut command = PtyCommand::new(program)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("MARKNEXT", "1");
    if let Some(cwd) = cwd {
        command = command.cwd(cwd);
    }
    command
}

fn markdown_filter() -> FileFilter {
    FileFilter::new("Markdown", ["md", "markdown", "mdown", "mkd", "txt"])
}

/// What the palette lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaletteMode {
    Commands,
    Recent,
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
    agent: Signal<String>,
    terminal_ref: ComponentRef<Terminal>,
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

    fn focus_terminal(&self) {
        if let Some(api) = self.terminal_ref.api::<TerminalApi>() {
            api.focus();
        }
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
            } else if ctx.document.is_dirty() {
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
                self.say("Reloaded: the file changed on disk");
                self.refresh();
            }
            DiskChange::Conflict => self.say("The file changed on disk; your unsaved edits are kept"),
            DiskChange::Removed => self.say("The file was removed from disk"),
        }
    }

    fn run(&self, id: &str) {
        if let Some(path) = id.strip_prefix("recent:") {
            self.open_path(PathBuf::from(path));
            return;
        }
        let start = |program: String| {
            self.agent.set(program);
            self.panel_shown.set(true);
        };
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
                let shown = !self.panel_shown.get_untracked();
                self.panel_shown.set(shown);
                if shown {
                    self.focus_terminal();
                } else {
                    self.focus_document();
                }
            }
            "view::FocusDocument" => self.focus_document(),
            "view::FocusAgentPanel" => {
                self.panel_shown.set(true);
                self.focus_terminal();
            }
            "agent::StartShell" => start(shell_program()),
            "agent::StartClaude" => start("claude".into()),
            "agent::StartCodex" => start("codex".into()),
            "agent::StartOpencode" => start("opencode".into()),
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
    let cwd = document.path().and_then(|p| p.canonicalize().ok()).and_then(|p| p.parent().map(PathBuf::from));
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
        agent: signal(shell_program()),
        terminal_ref: component_ref::<Terminal>(),
        source_ref: component_ref::<nsh_base::Editor>(),
        recent: Rc::new(RefCell::new(recent)),
        draft,
        autosave: Rc::new(RefCell::new(None)),
    };

    let (bindings, problems) = match settings::keymap_path() {
        Some(path) => commands::load_keymap(&path),
        None => commands::keymap(None),
    };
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
    let document_focused = signal(false);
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

    let panel = {
        let ctx = ctx.clone();
        move || {
            let terminal_ref = ctx.terminal_ref.clone();
            let cwd = cwd.clone();
            let agent = ctx.agent;
            view().flex_1().child(dynamic(move || {
                let program = agent.get();
                let command = agent_command(&program, cwd.as_ref());
                untracked(|| {
                    terminal_session(command, terminal_ref.clone(), move |code| {
                        log::info!("agent exited: {code:?}");
                    })
                    .into_element()
                })
            }))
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
                    .collect(),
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
        .child(
            h_resizable()
                .flex_1()
                .child(resizable_panel().child(
                    view().flex_1().items_center().child(view().flex_1().w_full().max_w(px(ui::COLUMN_WIDTH)).px_8().child(document_view)),
                ))
                .child(resizable_panel().size(px(460.0)).min_size(px(240.0)).visible(ctx.panel_shown).child(panel())),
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
}
