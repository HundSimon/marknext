//! The app driven headless: the real UI with nsh's test engine, no window.
//!
//! All integration tests live in this single test binary (`tests/app/`) so
//! Cargo links only one integration test executable. Each test runs in its own
//! isolated temporary folder and `data_dir`, so tests execute in parallel and
//! clean up after themselves.

mod agents_spike;
mod blog;
mod draft;
mod hygiene;
mod pages;
mod perf_spike;
mod settings;
mod ui_polish;

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, Once, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use nsh_app_marknext::{App, startup};
use nsh_core::{
    Size,
    platform::{Environment, Os},
    prelude::px,
    time::Clock,
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

pub(crate) const TEXT: &str = "---\ntitle: Note\n---\n\n# Title\n\n* star item\n* another\n\n[r]: https://example.com\n\nLast paragraph with snake_case and a [ref link][r].\n";

/// Serializes only the brief `startup::set` + `first_render` handoff; once
/// `shell()` has mounted, tests run concurrently in their own temp folders.
pub(crate) static START_LOCK: Mutex<()> = Mutex::new(());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Shared read-only `XDG_CONFIG_HOME` for the test process.
pub(crate) fn config_home() -> &'static Path {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    static INIT: Once = Once::new();
    let dir = CONFIG.get_or_init(|| std::env::temp_dir().join("marknext-test-config"));
    INIT.call_once(|| {
        let app_cfg = dir.join("marknext");
        std::fs::create_dir_all(&app_cfg).unwrap();
        // No user keymap or recent files from this machine, and a POSIX shell
        // so PTY tests do not depend on the developer's interactive $SHELL.
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", dir);
            #[cfg(unix)]
            std::env::set_var("SHELL", "/bin/sh");
        }
        // A stand-in for an AI command: slow or failing when asked to be.
        let script = "p=$(cat); case \"$p\" in *slow*) sleep 29.123;; *fail*) echo boom >&2; exit 3;; esac; printf 'Rewritten **last** paragraph.\\n'";
        let settings = serde_json::json!({ "ai": { "use": "Fake", "runners": [ { "name": "Fake", "command": ["sh", "-c", script] } ] } });
        let tmp = app_cfg.join(format!("settings.{}.tmp", std::process::id()));
        std::fs::write(&tmp, settings.to_string()).unwrap();
        let _ = std::fs::rename(&tmp, app_cfg.join("settings.json"));
    });
    dir
}

pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self {
        let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("marknext-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Run {
    app: Headless,
    note: PathBuf,
    // Declared last so `Headless` drops and shuts down the engine before the
    // temporary folder is removed.
    _dir: TempDir,
}

impl std::ops::Deref for Run {
    type Target = Headless;
    fn deref(&self) -> &Headless {
        &self.app
    }
}

impl std::ops::DerefMut for Run {
    fn deref_mut(&mut self) -> &mut Headless {
        &mut self.app
    }
}

impl Run {
    fn file(&self) -> &Path {
        &self.note
    }

    fn on_disk(&self) -> String {
        std::fs::read_to_string(&self.note).unwrap()
    }

    /// The file as another program left it: `TEXT` with `from` made `to`.
    pub(crate) fn written_elsewhere(&self, from: &str, to: &str) {
        let text = TEXT.replace(from, to);
        // A new file in its place, as editors and agents write.
        let temp = self.note.with_extension("tmp");
        std::fs::write(&temp, text).unwrap();
        std::fs::rename(&temp, &self.note).unwrap();
    }
}

pub(crate) fn start_headless(args: startup::Args, data_dir: PathBuf, manual_clock: bool) -> Headless {
    config_home();
    let viewport = Size::new(px(1100.0), px(760.0));
    let mut config = EngineConfig {
        viewport,
        environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
        data_dir: Some(data_dir),
        ..EngineConfig::new(Root::of::<App>())
    };
    if manual_clock {
        config.clock = Clock::manual(SystemTime::UNIX_EPOCH);
    }
    let _boot = START_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    startup::set(args);
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    app
}

fn start_configured(manual_clock: bool, with_other: bool) -> Run {
    let dir = TempDir::new("app");
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    if with_other {
        let other = dir.path().join("sub/other.md");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, "# Other\n\nfirst line\n\na unique needle line\n").unwrap();
    }
    let mut app = start_headless(startup::Args { file: Some(note.clone()), help: false, config_dir: None }, dir.path().join("data"), manual_clock);
    app.wait_for("Ready").unwrap();
    Run { app, note, _dir: dir }
}

pub(crate) fn start() -> Run {
    start_configured(false, false)
}

pub(crate) fn start_manual() -> Run {
    start_configured(true, false)
}

fn start_with_other(manual_clock: bool) -> Run {
    start_configured(manual_clock, true)
}

fn shows(app: &Headless, text: &str) -> bool {
    app.screen().texts().iter().any(|t| t.contains(text))
}

/// Whether the screen's texts, run together, hold `text`: a terminal
/// line that wrapped is two texts.
fn shows_across(app: &Headless, text: &str) -> bool {
    app.screen().texts().concat().contains(text)
}

/// Lets background work settle until `done` holds, for up to `limit`.
fn until(app: &mut Headless, limit: Duration, mut done: impl FnMut(&Headless) -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        app.settle();
        if done(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn the_palette_comes_with_ctrl_shift_p() {
    let mut app = start();
    app.wait_for("Title").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("Show All Commands", Duration::from_secs(2)).unwrap();
}

#[test]
fn ctrl_p_opens_recent_files_from_the_document() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    app.settle();
    assert!(shows(&app, "note.md"), "{:?}", app.screen().texts());
}

#[test]
fn the_palette_opens_over_a_focused_terminal_and_ctrl_p_stays_with_the_shell() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    // The terminal has the keyboard focus once typed into.
    app.type_text("id:agent-terminal-1", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    app.settle();
    assert!(!shows(&app, "Open a recent file"), "ctrl+p left the terminal: {:?}", app.screen().texts());
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
}

#[test]
fn opening_and_saving_changes_no_bytes() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert_eq!(app.on_disk(), TEXT);
}

#[test]
fn an_edit_rewrites_only_its_block() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", " Added").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert!(shows(&app, "Saved "), "{:?}", app.screen().texts());
    let expected = TEXT.replace("[ref link][r].", "[ref link][r]. Added");
    assert_eq!(app.on_disk(), expected);
}

#[test]
fn edits_are_saved_without_asking() {
    let mut app = start_manual();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", " Auto").unwrap();
    app.fast_forward(Duration::from_millis(1100)).unwrap();
    assert!(app.on_disk().contains("Auto"), "not saved: {:?}", app.on_disk());
    assert!(!shows(&app, "note.md •"), "still marked dirty: {:?}", app.screen().texts());
}

#[test]
fn changes_on_disk_show_up_in_a_clean_document() {
    let mut app = start_manual();
    app.wait_for("Title").unwrap();
    app.written_elsewhere("# Title", "# Renamed elsewhere");
    // The watcher requires a change to hold across two polls (400 ms each).
    app.fast_forward(Duration::from_millis(450)).unwrap();
    app.fast_forward(Duration::from_millis(450)).unwrap();
    assert!(shows(&app, "Renamed elsewhere"), "{:?}", app.screen().texts());
    assert!(shows(&app, "Reloaded"), "{:?}", app.screen().texts());
}

#[test]
fn source_mode_shows_the_markdown_and_takes_edits_back() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+/").unwrap();
    app.settle();
    assert!(shows(&app, "(source)"), "{:?}", app.screen().texts());
    app.type_text("id:source", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:source", "\nTyped as *source*.\n").unwrap();
    app.press_key("ctrl+/").unwrap();
    app.settle();
    assert!(!shows(&app, "(source)"), "{:?}", app.screen().texts());
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = app.on_disk();
    assert!(text.starts_with(TEXT.trim_end()), "{text:?}");
    assert!(text.contains("Typed as *source*."), "{text:?}");
}

#[test]
fn the_agent_panel_runs_a_shell_through_the_pty() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "echo marknext-$((1+1))\r").unwrap();
    app.wait_for_within("marknext-2", Duration::from_secs(10)).unwrap();
}

#[test]
fn formatting_keys_change_the_block_and_save_in_markdown() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+2").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = app.on_disk();
    assert!(text.ends_with("\n## Last paragraph with snake_case and a [ref link][r].\n"), "{text:?}");
    // Everything above the changed block is as it was.
    assert!(text.starts_with(&TEXT[..TEXT.find("Last paragraph").unwrap()]), "{text:?}");
}

#[test]
fn agent_tabs_keep_their_programs_apart() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "echo first-$((1+1))\r").unwrap();
    app.wait_for_within("first-2", Duration::from_secs(10)).unwrap();
    // One program: no tab strip, so no tab named after it.
    assert!(!app.screen().texts().iter().any(|t| *t == "Shell"), "{:?}", app.screen().texts());
    // A second shell from the agent list: the shell is listed first.
    app.press_key("ctrl+shift+`").unwrap();
    app.wait_for("Start an agent").unwrap();
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "Shell 2"), "{:?}", app.screen().texts());
    assert!(app.screen().texts().iter().any(|t| *t == "Shell"), "{:?}", app.screen().texts());
    app.type_text("id:agent-terminal-2", "echo second-$((2+2))\r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "second-4")), "{:?}", app.screen().texts());
    // Back to the first tab: its screen is as it was.
    app.press_key("ctrl+pageup").unwrap();
    app.settle();
    assert!(shows(&app, "first-2"), "{:?}", app.screen().texts());
}

#[test]
fn an_ended_program_starts_again_on_enter() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "exit\r").unwrap();
    // A lone program has no tab strip: its own screen says it ended.
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "press Enter to start again")), "{:?}", app.screen().texts());
    app.type_text("id:agent-terminal-1", "\r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| !shows(a, "press Enter to start again")), "{:?}", app.screen().texts());
    app.type_text("id:agent-terminal-1", "echo again-$((1+2))\r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "again-3")), "{:?}", app.screen().texts());
}

#[test]
fn f6_moves_between_document_and_agent_and_context_is_pasted() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "").unwrap();
    app.press_key("f6").unwrap();
    app.settle();
    app.press_key("ctrl+end").unwrap();
    app.settle();
    // The shell's reference: the file and the paragraph's lines, typed
    // into its prompt as a paste and not run.
    app.press_key("ctrl+alt+r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows_across(a, "note.md:12-12")), "{:?}", app.screen().texts());
    assert!(shows(&app, "Sent a reference to lines 12-12 to Shell"), "{:?}", app.screen().texts());
    // Sending moved the focus to the agent; F6 brings it back.
    app.press_key("f6").unwrap();
    app.settle();
    app.press_key("ctrl+alt+s").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows_across(a, "From note.md, lines 12-12")), "{:?}", app.screen().texts());
}

#[test]
fn a_save_merges_what_another_program_wrote_to_other_blocks() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", " Mine.").unwrap();
    app.written_elsewhere("# Title", "# Their title");
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = app.on_disk();
    assert!(text.contains("# Their title\n"), "{text:?}");
    assert!(text.contains("[ref link][r]. Mine.\n"), "{text:?}");
    assert!(shows(&app, "Their title"), "{:?}", app.screen().texts());
}

#[test]
fn a_conflict_waits_for_a_choice_and_takes_the_file() {
    let mut app = start_manual();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", " Mine.").unwrap();
    app.written_elsewhere("Last paragraph", "Their last paragraph");
    app.press_key("ctrl+s").unwrap();
    app.wait_for("Keep mine").unwrap();
    // Their text stays on disk while the choice waits, autosave or not.
    app.fast_forward(Duration::from_millis(1500)).unwrap();
    assert!(app.on_disk().contains("Their last paragraph"), "{:?}", app.on_disk());
    app.press("id:doc::Compare").unwrap();
    app.wait_for("On disk").unwrap();
    app.press_key("escape").unwrap();
    app.settle();
    app.press("id:doc::TakeTheirs").unwrap();
    app.wait_for_gone("Keep mine", Duration::from_secs(2)).unwrap();
    assert!(shows(&app, "Their last paragraph"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "Mine."), "{:?}", app.screen().texts());
}

#[test]
fn an_ai_action_replaces_the_block_in_one_undoable_step() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "Improve Writing").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "Done")), "{:?}", app.screen().texts());
    assert!(shows(&app, "Improve Writing · lines 12-12 · Fake"), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    app.settle();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = app.on_disk();
    assert!(text.ends_with("\n\nRewritten **last** paragraph.\n"), "{text:?}");
    assert!(text.starts_with(&TEXT[..TEXT.find("Last paragraph").unwrap()]), "{text:?}");
    app.press_key("ctrl+z").unwrap();
    app.settle();
    assert!(shows(&app, "Last paragraph with snake_case and a ref link."), "{:?}", app.screen().texts());
}

#[test]
fn escape_stops_an_ai_command_that_is_still_writing() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "slow down").unwrap();
    app.settle();
    assert!(shows(&app, "Rewrite: slow down"), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Writing…")), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.settle();
    assert!(shows(&app, "Discarded the AI reply"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "Writing…"), "{:?}", app.screen().texts());
    // The command and what it started are gone (`pgrep` is Unix's).
    #[cfg(unix)]
    {
        let running = || std::process::Command::new("pgrep").args(["-f", "sleep 29.123"]).output().unwrap().status.success();
        assert!(until(&mut app, Duration::from_secs(3), |_| !running()), "the AI command still runs");
    }
}

#[test]
fn a_failing_ai_command_says_why_and_changes_nothing() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "fail please").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Failed: it ended with code 3: boom")), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "The AI command failed"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.settle();
    assert_eq!(app.on_disk(), TEXT);
}

fn title(app: &Headless) -> String {
    app.screen().texts().first().map(|t| t.to_string()).unwrap_or_default()
}

#[test]
fn quick_open_finds_a_file_of_the_workspace_by_a_few_letters() {
    let mut app = start_with_other(false);
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "sub/other.md")), "{:?}", app.screen().texts());
    app.type_text("id:palette", "sbothr").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| title(a) == "other.md"), "{:?}", app.screen().texts());
    assert!(shows(&app, "a unique needle line"), "{:?}", app.screen().texts());
}

#[test]
fn search_in_files_opens_the_file_at_the_matching_line() {
    let mut app = start_with_other(true);
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+shift+f").unwrap();
    app.settle();
    app.type_text("id:palette", "unique needle").unwrap();
    app.fast_forward(Duration::from_millis(200)).unwrap();
    assert!(
        until(&mut app, Duration::from_secs(5), |a| shows(a, "sub/other.md:5  a unique needle line")),
        "{:?}",
        app.screen().texts()
    );
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| title(a) == "other.md"), "{:?}", app.screen().texts());
    assert!(shows(&app, "sub/other.md:5"), "{:?}", app.screen().texts());
}

#[test]
fn find_highlights_matches_and_replace_all_is_saved() {
    let mut app = start_manual();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+h").unwrap();
    app.wait_for("Replace with").ok();
    app.type_text("id:find-query", "snake").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "1 of 1")), "{:?}", app.screen().texts());
    app.type_text("id:find-with", "camel").unwrap();
    app.press("id:find::ReplaceAll").unwrap();
    app.settle();
    assert!(shows(&app, "Replaced 1 match (Ctrl+Z takes it back)"), "{:?}", app.screen().texts());
    app.fast_forward(Duration::from_millis(1100)).unwrap();
    assert!(app.on_disk().contains("with camel_case"), "{:?}", app.on_disk());
    app.press("id:find::Close").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:find-bar"), Ok(0), "{:?}", app.screen().texts());
}

#[test]
fn go_to_heading_lists_the_documents_headings() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+shift+o").unwrap();
    app.settle();
    app.type_text("id:palette", "tit").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "# Title")), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    app.settle();
    assert!(!shows(&app, "# Title"), "{:?}", app.screen().texts());
}

#[test]
fn the_sidebar_shows_the_folder_and_the_outline() {
    let mut app = start_with_other(false);
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+shift+l").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "sub")), "{:?}", app.screen().texts());
    let titles = |app: &Headless| app.screen().texts().iter().filter(|t| **t == "Title").count();
    let before = titles(&app);
    app.press("id:sidebar-outline").unwrap();
    app.settle();
    // The heading, once more in the outline.
    assert_eq!(titles(&app), before + 1, "{:?}", app.screen().texts());
}

#[test]
fn table_keys_add_and_delete_rows_and_the_status_line_shows_the_markdown() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    // Ctrl+Home stops at the first line after the front matter, which shows
    // as fields; Edit Front Matter as Text puts the caret in it.
    app.press_key("ctrl+home").unwrap();
    app.settle();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "# Heading 1")), "{:?}", app.screen().texts());
    app.press_key("ctrl+shift+p").unwrap();
    app.settle();
    app.type_text("id:palette", "Edit Front Matter as Text").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    app.settle();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "--- Front matter")), "{:?}", app.screen().texts());
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+t").unwrap();
    app.settle();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "| Table |")), "{:?}", app.screen().texts());
    app.press_key("ctrl+enter").unwrap();
    app.press_key("ctrl+enter").unwrap();
    app.press_key("ctrl+shift+backspace").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let rows = app.on_disk().lines().filter(|l| l.starts_with('|')).count();
    // A header, its rule, two rows from Insert Table, one added.
    assert_eq!(rows, 5, "{}", app.on_disk());
}

#[test]
fn f8_turns_focus_mode_on_and_off() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("f8").unwrap();
    app.settle();
    assert!(shows(&app, "Focus mode: the other blocks are dimmed (F8 again ends it)"), "{:?}", app.screen().texts());
    app.press_key("f8").unwrap();
    app.settle();
    assert!(shows(&app, "Focus mode is off"), "{:?}", app.screen().texts());
}

fn document_width(app: &Headless) -> f32 {
    app.screen().layout("id:document").unwrap().expect("the document shows").bounds.size.width.0
}

#[test]
fn the_text_column_gets_wider_and_narrower() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+alt+[").unwrap();
    app.settle();
    let narrow = document_width(&app);
    app.press_key("ctrl+alt+]").unwrap();
    app.settle();
    let wide = document_width(&app);
    assert_eq!(wide - narrow, 80.0, "{:?}", app.screen().texts());
    assert!(shows(&app, "Text column:"), "{:?}", app.screen().texts());
}

#[test]
fn the_agent_panel_text_gets_larger_and_smaller() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "echo sized-$((1+1))\r").unwrap();
    app.wait_for_within("sized-2", Duration::from_secs(10)).unwrap();
    app.press_key("ctrl+alt+=").unwrap();
    app.settle();
    assert!(shows(&app, "Agent panel text: 14 points"), "{:?}", app.screen().texts());
    app.press_key("ctrl+alt+-").unwrap();
    app.settle();
    assert!(shows(&app, "Agent panel text: 13 points"), "{:?}", app.screen().texts());
    assert!(shows(&app, "sized-2"), "{:?}", app.screen().texts());
}

#[test]
fn the_agent_terminal_is_measured_again_when_its_text_size_changes() {
    let mut app = start_manual();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "echo before-$(stty size | tr ' ' x); echo before-done\r").unwrap();
    app.wait_for_within("before-done", Duration::from_secs(10)).unwrap();
    let before = grid(&app, "before-");
    for _ in 0..4 {
        app.press_key("ctrl+alt+-").unwrap();
        app.settle();
    }
    app.fast_forward(Duration::from_millis(200)).unwrap();
    app.type_text("id:agent-terminal-1", "echo after-$(stty size | tr ' ' x); echo after-done\r").unwrap();
    app.wait_for_within("after-done", Duration::from_secs(10)).unwrap();
    let after = grid(&app, "after-");
    // Smaller text: more rows and more columns in the same panel.
    assert!(after.0 > before.0 && after.1 > before.1, "{before:?} -> {after:?}");
}

/// The rows and columns a line `<label>ROWSxCOLS` on screen reports.
fn grid(app: &Run, label: &str) -> (u32, u32) {
    let line = app
        .screen()
        .texts()
        .into_iter()
        .find_map(|t| t.strip_prefix(label).filter(|r| r.contains('x') && !r.contains('$')).map(str::to_owned))
        .unwrap_or_else(|| panic!("no {label} line: {:?}", app.screen().texts()));
    let (rows, cols) = line.trim().split_once('x').unwrap();
    (rows.parse().unwrap(), cols.parse().unwrap())
}

/// Runs the real `claude -p` once. Needs claude signed in, so it only runs
/// when asked: `cargo test --test app real_claude -- --ignored --nocapture`.
#[test]
#[ignore]
fn real_claude_rewrites_a_paragraph() {
    let settings = config_home().join("marknext/settings.json");
    let fake = std::fs::read_to_string(&settings).unwrap();
    let dir = TempDir::new("real-claude");
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let mut app = {
        let _boot = START_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::write(&settings, r#"{ "ai": { "use": "Claude Code" } }"#).unwrap();
        startup::set(startup::Args { file: Some(note.clone()), help: false, config_dir: None });
        let viewport = Size::new(px(1100.0), px(760.0));
        let config = EngineConfig {
            viewport,
            environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
            data_dir: Some(dir.path().join("data")),
            ..EngineConfig::new(Root::of::<App>())
        };
        let mut app = Headless::start(config).unwrap();
        app.first_render().unwrap();
        std::fs::write(&settings, fake).unwrap();
        app
    };
    app.wait_for("Ready").unwrap();
    let mut app = Run { app, note, _dir: dir };
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "Translate this into French").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    let started = Instant::now();
    let mut seen = String::new();
    let done = until(&mut app, Duration::from_secs(180), |a| {
        let texts = a.screen().texts().join(" | ");
        if let Some(status) = a.screen().texts().iter().find(|t| t.contains("Writing") || t.contains("Done") || t.contains("Failed")) {
            if status.to_string() != seen {
                eprintln!("{:>6.1}s {status}", started.elapsed().as_secs_f32());
                seen = status.to_string();
            }
        }
        texts.contains("Done") || texts.contains("Failed")
    });
    eprintln!("screen: {:?}", app.screen().texts());
    assert!(done);
    app.press_key("enter").unwrap();
    app.settle();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    eprintln!("on disk:\n{}", app.on_disk());
    let _ = app.file();
}
