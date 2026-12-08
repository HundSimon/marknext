//! An untitled document survives the window closing: its text is kept as
//! a draft and comes back on the next start without a file.

use std::time::{Duration, Instant};

use nsh_app_marknext::{App, startup};
use nsh_core::{Size, platform::{Environment, Os}, prelude::px};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

fn start(data_dir: &std::path::Path) -> Headless {
    let viewport = Size::new(px(1100.0), px(760.0));
    let config = EngineConfig {
        viewport,
        environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
        data_dir: Some(data_dir.to_path_buf()),
        ..EngineConfig::new(Root::of::<App>())
    };
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    app
}

#[test]
fn untitled_text_comes_back_after_the_window_closes() {
    let dir = std::env::temp_dir().join(format!("marknext-draft-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    unsafe { std::env::set_var("XDG_CONFIG_HOME", dir.join("config")) };
    startup::set(startup::Args { file: None, help: false });
    let draft = dir.join("drafts/untitled.md");

    let mut app = start(&dir);
    app.type_text("id:document", "Unsaved thoughts").unwrap();
    let started = Instant::now();
    while !draft.exists() && started.elapsed() < Duration::from_secs(5) {
        app.settle();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(std::fs::read_to_string(&draft).unwrap(), "Unsaved thoughts\n");
    drop(app);

    let mut app = start(&dir);
    app.wait_for("Unsaved thoughts").unwrap();
    // Still unsaved: the title carries the dot.
    assert!(app.screen().texts().iter().any(|t| t.contains("Untitled •")), "{:?}", app.screen().texts());
    std::fs::remove_dir_all(&dir).unwrap();
}
