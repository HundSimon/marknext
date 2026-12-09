//! An untitled document survives the window closing: its text is kept as
//! a draft and comes back on the next start without a file.

use std::time::Duration;

use nsh_app_marknext::startup;

use crate::{TempDir, start_headless};

#[test]
fn untitled_text_comes_back_after_the_window_closes() {
    let dir = TempDir::new("draft");
    let data = dir.path().join("data");
    let draft = data.join("drafts/untitled.md");

    let mut app = start_headless(startup::Args { file: None, help: false, config_dir: None }, data.clone(), true);
    app.type_text("label:Document", "Unsaved thoughts").unwrap();
    app.fast_forward(Duration::from_millis(1100)).unwrap();
    assert_eq!(std::fs::read_to_string(&draft).unwrap(), "Unsaved thoughts\n");
    drop(app);

    let mut app = start_headless(startup::Args { file: None, help: false, config_dir: None }, data, true);
    app.wait_for("Unsaved thoughts").unwrap();
    // Still unsaved: the title carries the dot.
    assert!(app.screen().texts().iter().any(|t| t.contains("Untitled •")), "{:?}", app.screen().texts());
}
