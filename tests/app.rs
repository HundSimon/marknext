//! The app driven headless: the real UI with nsh's test engine, no window.

use std::{path::PathBuf, sync::Once, time::Duration};

use nsh_app_marknext::{App, startup};
use nsh_core::{Size, platform::{Environment, Os}, prelude::px};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

/// The file every test opens: `startup` is set once per process.
fn file() -> PathBuf {
    static INIT: Once = Once::new();
    let dir = std::env::temp_dir().join(format!("marknext-tests-{}", std::process::id()));
    let path = dir.join("note.md");
    INIT.call_once(|| {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "# Title\n\nFirst paragraph.\n").unwrap();
        startup::set(startup::Args { file: Some(path.clone()), help: false });
    });
    path
}

fn start() -> Headless {
    file();
    let viewport = Size::new(px(1100.0), px(760.0));
    let config = EngineConfig {
        viewport,
        environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
        ..EngineConfig::new(Root::of::<App>())
    };
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    app.wait_for("Ready").unwrap();
    app
}

fn shows(app: &Headless, text: &str) -> bool {
    app.screen().texts().iter().any(|t| t.contains(text))
}

#[test]
fn the_document_opens_and_the_palette_comes_with_ctrl_shift_p() {
    let mut app = start();
    app.wait_for("Title").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Toggle Agent Panel").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("Toggle Agent Panel", Duration::from_secs(2)).unwrap();
}

#[test]
fn ctrl_p_reaches_the_app_from_the_document() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    app.settle();
    assert!(shows(&app, "Ran file::QuickOpen"), "{:?}", app.screen().texts());
}

#[test]
fn the_palette_opens_over_a_focused_terminal_and_ctrl_p_stays_with_the_shell() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    assert!(shows(&app, "Ran view::ToggleAgentPanel"), "{:?}", app.screen().texts());
    // The terminal has the keyboard focus once typed into.
    app.type_text("id:agent-terminal", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    app.settle();
    assert!(!shows(&app, "Ran file::QuickOpen"), "ctrl+p left the terminal: {:?}", app.screen().texts());
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Toggle Agent Panel").unwrap();
}

#[test]
fn typing_and_ctrl_s_write_the_file() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:document", " Added").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert!(shows(&app, "Saved "), "{:?}", app.screen().texts());
    let text = std::fs::read_to_string(file()).unwrap();
    assert!(text.contains("Added"), "{text:?}");
}

#[test]
fn the_agent_panel_runs_a_shell_through_the_pty() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal", "echo marknext-$((1+1))\r").unwrap();
    app.wait_for_within("marknext-2", Duration::from_secs(10)).unwrap();
}
