//! The window: title bar, the document (rich text or source), the agent
//! panel beside it, the palette over both, and the keys, autosave and
//! file watching that tie them together.

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use nsh_base::{
    CommandItem, EditorApi, MarkdownOptions, command, diff_view, dialog, editor, h_resizable, resizable_panel,
    rich_editor::view::{RichEditorChange, rich_editor}, text_view, theme, title_bar,
};
use nsh_core::{
    element::{KeyOptions, KeyScope, Spawned},
    file_dialog::{FileFilter, OpenDialog, SaveDialog},
    keymap::OverFocused,
    prelude::*,
};
use serde_json::{Value, json};

use crate::{
    agent::{
        actions::{self, Mode, Run, RunState},
        panel::Panel,
        profiles,
    },
    commands::{self, Binding, COMMANDS, Region},
    doc::{Blocks, DiskChange, Document, disk::Stamp},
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
    /// An instruction for the AI, or one of its actions.
    Ask,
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
    config: Rc<actions::Config>,
    /// The window's owner: a run started from the palette outlives it.
    owner: Owner,
    pending: Rc<RefCell<Option<Pending>>>,
    /// The run the preview shows.
    shown: Signal<Option<u64>>,
    next_id: Rc<std::cell::Cell<u64>>,
    /// What is typed in the palette's Ask mode.
    query: Signal<String>,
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

    fn open_palette(&self, mode: PaletteMode) {
        self.palette.set(Some(mode));
    }

    fn close_palette(&self) {
        self.palette.set(None);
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

    /// Runs the AI on the selected blocks with `instruction`.
    fn ask(&self, title: &str, instruction: &str, mode: Mode) {
        if self.source_mode.get_untracked() {
            self.say("AI actions work in the rich text view (Toggle Source Mode)");
            return;
        }
        let Some(runner) = self.ai.config.runner().cloned() else {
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
                self.say("Put in the reply (Ctrl+Z takes it out)");
                let document = self.document.clone();
                set_timeout(FLASH_TIME, move || document.clear_flash());
                self.edited();
            }
            Err(e) => self.say(e),
        }
        self.focus_document();
    }

    fn run(&self, id: &str) {
        if let Some(path) = id.strip_prefix("recent:") {
            self.open_path(PathBuf::from(path));
            return;
        }
        if let Some(name) = id.strip_prefix("ai:action:") {
            if let Some(action) = self.ai.config.actions.iter().find(|a| a.name == name).cloned() {
                self.ask(&action.name, &action.instruction, action.mode);
            }
            return;
        }
        if let Some(how) = id.strip_prefix("ai:ask:") {
            let instruction = self.ai.query.get_untracked().trim().to_owned();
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
            "file::New" => self.new_file(),
            "file::Open" => self.open(),
            "file::Save" => self.save(),
            "file::SaveAs" => self.save_as(),
            "file::QuickOpen" => self.open_palette(PaletteMode::Recent),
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
            "ai::Ask" => {
                self.ai.query.set(String::new());
                self.open_palette(PaletteMode::Ask);
            }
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
    let (ai_config, ai_problems) = actions::load(settings_value.as_ref());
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
        ai: Ai {
            config: Rc::new(ai_config),
            owner: Owner::current(),
            pending: Rc::new(RefCell::new(None)),
            shown: signal(None),
            next_id: Rc::new(std::cell::Cell::new(1)),
            query: signal(String::new()),
        },
        source_ref: component_ref::<nsh_base::Editor>(),
        recent: Rc::new(RefCell::new(recent)),
        draft,
        autosave: Rc::new(RefCell::new(None)),
    };

    let (bindings, problems) = match settings::keymap_path() {
        Some(path) => commands::load_keymap(&path),
        None => commands::keymap(None),
    };
    let problems: Vec<String> = problems.into_iter().chain(settings_problem).chain(profile_problems).chain(ai_problems).collect();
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

    // The AI's reply as it comes, under the document.
    let preview = {
        let ctx = ctx.clone();
        let shown = ctx.ai.shown;
        move || {
            let Some(id) = shown.get() else { return view().into_element() };
            let pending = ctx.ai.pending.borrow();
            let Some(p) = pending.as_ref().filter(|p| p.id == id) else { return view().into_element() };
            let (output, state, title) = (p.run.output, p.run.state, p.title.clone());
            let hint = match p.mode {
                Mode::Replace => "Enter replaces the text · Alt+Enter puts it below · Escape discards",
                Mode::Below => "Enter puts it below · Alt+Enter replaces the text · Escape discards",
            };
            let status = move || match state.get() {
                RunState::Running => "Writing…".to_owned(),
                RunState::Done => "Done".to_owned(),
                RunState::Failed(e) => format!("Failed: {e}"),
            };
            let mut options = MarkdownOptions::default();
            options.streaming = true;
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
                        .gap_3()
                        .child(text(title).text_xs().flex_1().text_color(move || theme().muted_foreground))
                        .child(text(status).test_id("ai-status").text_xs().text_color(move || theme().muted_foreground)),
                )
                .child(
                    scroll().max_h(px(280.0)).child(
                        text_view()
                            .markdown(move || Some(SharedString::from(output.get())))
                            .options(options)
                            .classes(ui::reply_classes()),
                    ),
                )
                .child(text(hint).text_xs().text_color(move || theme().muted_foreground))
                .into_element()
        }
    };
    // While a reply shows, Enter, Alt+Enter and Escape in the document
    // are its keys.
    {
        let ctx = ctx.clone();
        crate::doc::keys::set_hook(Some(Rc::new(move |key: &str| {
            if ctx.ai.shown.get_untracked().is_none() {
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
                    .chain(ctx.ai.config.actions.iter().map(|a| CommandItem::new(format!("ai:action:{}", a.name), format!("AI: {}", a.name)).group("AI")))
                    .collect(),
                PaletteMode::Agents => agent_items("", "Start in a new tab").collect(),
                PaletteMode::Ask => Vec::new(),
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
                PaletteMode::Ask => "Tell the AI what to do with this text",
            };
            // Ask mode lists what was typed as an instruction, then the
            // actions it matches.
            let ask_items = {
                let (query, config) = (ctx.ai.query, ctx.ai.config.clone());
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
                            .actions
                            .iter()
                            .filter(|a| a.name.to_lowercase().contains(&lower))
                            .map(|a| CommandItem::new(format!("ai:action:{}", a.name), a.name.clone()).group("Actions")),
                    );
                    items
                }
            };
            let ask = mode == PaletteMode::Ask;
            let query = ctx.ai.query;
            let (close, close_too) = (ctx.clone(), ctx.clone());
            let on_select = ctx.clone();
            dialog().on_cancel(move || close.close_palette()).child(
                view().flex_1().items_center().pt(px(80.0)).child(
                    command()
                        .items(move || if ask { ask_items() } else { items.clone() })
                        .filterable(!ask)
                        .on_query_change(move |q: &SharedString| {
                            if ask {
                                query.set(q.to_string());
                            }
                        })
                        .placeholder(placeholder)
                        .accessibility_label("Commands")
                        .auto_focus(true)
                        .test_id("palette")
                        .on_select(move |id: &SharedString| {
                            on_select.close_palette();
                            on_select.run(id);
                        })
                        .on_cancel(move || close_too.close_palette())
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
                    view().flex_1().items_center().child(view().flex_1().w_full().max_w(px(ui::COLUMN_WIDTH)).px_8().child(document_view).child(dynamic(preview))),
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
