//! Searches in the running app by how text is typed, and with slips.

use std::time::Duration;

use nsh_app_marknext::startup;

use crate::{Run, TempDir, shows, title, until};

const NOTE: &str = "# 旅行计划\n\n先去北京，再去上海。\n\n## 预算\n\nWe receive AI news. 爱。\n";

/// The app with `note.md` open beside `会议记录.md`.
fn start_chinese() -> Run {
    let dir = TempDir::new("search");
    let note = dir.path().join("note.md");
    std::fs::write(&note, NOTE).unwrap();
    std::fs::write(dir.path().join("会议记录.md"), "第一行\n\n重庆的会议\n").unwrap();
    let args = startup::Args { file: Some(note.clone()), help: false, config_dir: None };
    let mut app = crate::start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();
    app.type_text("label:Document", "").unwrap();
    Run { app, note, _dir: dir }
}

#[track_caller]
fn wait(app: &mut Run, text: &str) {
    assert!(until(app, Duration::from_secs(5), |a| shows(a, text)), "no {text:?} in {:?}", app.screen().texts());
}

#[test]
fn files_and_headings_open_by_pinyin() {
    let mut app = start_chinese();
    app.press_key("ctrl+p").unwrap();
    wait(&mut app, "会议记录.md");
    app.type_text("id:palette", "hyjl").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| title(a) == "会议记录.md"), "{:?}", app.screen().texts());

    let mut app = start_chinese();
    app.press_key("ctrl+shift+o").unwrap();
    wait(&mut app, "# 旅行计划");
    app.type_text("id:palette", "yusuan").unwrap();
    app.settle();
    assert!(shows(&app, "## 预算") && !shows(&app, "# 旅行计划"), "{:?}", app.screen().texts());
}

#[test]
fn search_in_files_selects_what_matched() {
    let mut app = start_chinese();
    app.press_key("ctrl+shift+f").unwrap();
    app.settle();
    app.type_text("id:palette", "chongqing").unwrap();
    app.fast_forward(Duration::from_millis(200)).unwrap();
    wait(&mut app, "会议记录.md:3  重庆的会议");
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| title(a) == "会议记录.md"), "{:?}", app.screen().texts());
    // The find bar takes the selected text.
    app.press_key("ctrl+f").unwrap();
    wait(&mut app, "1 of 1");
    assert!(shows(&app, "重庆"), "{:?}", app.screen().texts());
}

#[test]
fn commands_are_ranked_and_a_slip_is_forgiven() {
    let mut app = start_chinese();
    app.press_key("ctrl+shift+p").unwrap();
    app.settle();
    app.type_text("id:palette", "gthead").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    wait(&mut app, "## 预算");
    app.press_key("escape").unwrap();
    app.settle();
    app.press_key("ctrl+shift+p").unwrap();
    app.settle();
    app.type_text("id:palette", "shortcust").unwrap();
    app.settle();
    assert!(app.screen().texts().iter().any(|t| t.contains("Shortcuts")), "{:?}", app.screen().texts());
}

#[test]
fn find_goes_by_sound_but_replace_only_by_what_is_typed() {
    let mut app = start_chinese();
    app.press_key("ctrl+f").unwrap();
    app.settle();
    app.type_text("id:find-query", "beijing").unwrap();
    wait(&mut app, "1 of 1");
    app.press("id:find::Close").unwrap();
    app.settle();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+h").unwrap();
    wait(&mut app, "No results");
    app.press("id:find::Close").unwrap();
    app.settle();
    assert_eq!(app.on_disk(), NOTE);
}

#[test]
fn find_marks_matches_that_are_only_close() {
    let mut app = start_chinese();
    app.press_key("ctrl+f").unwrap();
    app.settle();
    app.type_text("id:find-query", "recieve").unwrap();
    wait(&mut app, "≈ 1 of 1");
}
