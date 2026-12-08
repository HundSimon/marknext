//! The app driven headless: the real UI with nsh's test engine, no window.
//!
//! Every test opens the same file (`startup` is set once per process), so
//! they take turns and each starts from the same text.

use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard, Once},
    time::{Duration, Instant},
};

use nsh_app_marknext::{App, startup};
use nsh_core::{Size, platform::{Environment, Os}, prelude::px};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

const TEXT: &str = "---\ntitle: Note\n---\n\n# Title\n\n* star item\n* another\n\n[r]: https://example.com\n\nLast paragraph with snake_case and a [ref link][r].\n";

fn file() -> PathBuf {
    static INIT: Once = Once::new();
    let dir = std::env::temp_dir().join(format!("marknext-tests-{}", std::process::id()));
    let path = dir.join("note.md");
    INIT.call_once(|| {
        std::fs::create_dir_all(&dir).unwrap();
        // No user keymap or recent files from this machine.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", dir.join("config")) };
        startup::set(startup::Args { file: Some(path.clone()), help: false });
    });
    path
}

struct Run {
    app: Headless,
    _turn: MutexGuard<'static, ()>,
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

fn start() -> Run {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::write(file(), TEXT).unwrap();
    let viewport = Size::new(px(1100.0), px(760.0));
    let config = EngineConfig {
        viewport,
        environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
        ..EngineConfig::new(Root::of::<App>())
    };
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    app.wait_for("Ready").unwrap();
    Run { app, _turn: turn }
}

fn shows(app: &Headless, text: &str) -> bool {
    app.screen().texts().iter().any(|t| t.contains(text))
}

/// Lets timers run until `done` holds, for up to `limit`.
fn until(app: &mut Headless, limit: Duration, mut done: impl FnMut(&Headless) -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        app.settle();
        if done(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn on_disk() -> String {
    std::fs::read_to_string(file()).unwrap()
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
    app.type_text("id:document", "").unwrap();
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
    app.type_text("id:agent-terminal", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    app.settle();
    assert!(!shows(&app, "Open a recent file"), "ctrl+p left the terminal: {:?}", app.screen().texts());
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
}

#[test]
fn opening_and_saving_changes_no_bytes() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert_eq!(on_disk(), TEXT);
}

#[test]
fn an_edit_rewrites_only_its_block() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:document", " Added").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert!(shows(&app, "Saved "), "{:?}", app.screen().texts());
    let expected = TEXT.replace("[ref link][r].", "[ref link][r]. Added");
    assert_eq!(on_disk(), expected);
}

#[test]
fn edits_are_saved_without_asking() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:document", " Auto").unwrap();
    let saved = until(&mut app, Duration::from_secs(5), |_| on_disk().contains("Auto"));
    assert!(saved, "not saved: {:?}", on_disk());
    assert!(!shows(&app, "note.md •"), "still marked dirty: {:?}", app.screen().texts());
}

#[test]
fn changes_on_disk_show_up_in_a_clean_document() {
    let mut app = start();
    app.wait_for("Title").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(file(), TEXT.replace("# Title", "# Renamed elsewhere")).unwrap();
    let shown = until(&mut app, Duration::from_secs(5), |app| shows(app, "Renamed elsewhere"));
    assert!(shown, "{:?}", app.screen().texts());
    assert!(shows(&app, "Reloaded"), "{:?}", app.screen().texts());
}

#[test]
fn source_mode_shows_the_markdown_and_takes_edits_back() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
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
    let text = on_disk();
    assert!(text.starts_with(TEXT.trim_end()), "{text:?}");
    assert!(text.contains("Typed as *source*."), "{text:?}");
}

#[test]
fn the_agent_panel_runs_a_shell_through_the_pty() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal", "echo marknext-$((1+1))\r").unwrap();
    app.wait_for_within("marknext-2", Duration::from_secs(10)).unwrap();
}

#[test]
fn formatting_keys_change_the_block_and_save_in_markdown() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+2").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = on_disk();
    assert!(text.ends_with("\n## Last paragraph with snake_case and a [ref link][r].\n"), "{text:?}");
    // Everything above the changed block is as it was.
    assert!(text.starts_with(&TEXT[..TEXT.find("Last paragraph").unwrap()]), "{text:?}");
}
