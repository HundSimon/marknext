//! Ask AI: the line in the page, from the request to the text it puts in.

use std::time::Duration;

use nsh_app_marknext::startup;
use nsh_testing::Headless;

use crate::{TEXT, TempDir, shows, start, until};

const LAST: &str = "Last paragraph with snake_case and a ref link.";
const LONG: Duration = Duration::from_secs(10);

/// Ctrl+J with the cursor at the document's end.
fn ask(app: &mut Headless) {
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.settle();
    assert!(there(app, "ask-field"), "{:?}", app.screen().texts());
}

fn there(app: &Headless, id: &str) -> bool {
    app.screen().count(&format!("id:{id}")) == Ok(1)
}

fn comes(app: &mut Headless, id: &str) {
    assert!(until(app, LONG, |a| there(a, id)), "no {id}: {:?}", app.screen().texts());
    app.settle();
}

fn asked(app: &mut Headless, words: &str, key: &str) {
    ask(app);
    app.type_text("id:ask-field", words).unwrap();
    app.press_key(key).unwrap();
}

/// Where the view is on the screen: its top and bottom.
fn spans(app: &Headless, selector: &str) -> (f32, f32) {
    let b = app.screen().layout(selector).unwrap().unwrap().bounds;
    (b.origin.y.0, b.origin.y.0 + b.size.height.0)
}

fn top(app: &Headless, id: &str) -> f32 {
    spans(app, &format!("id:{id}")).0
}

fn bottom(app: &Headless, id: &str) -> f32 {
    spans(app, &format!("id:{id}")).1
}

#[test]
fn a_request_rewrites_the_paragraph_in_one_undoable_step() {
    let mut app = start();
    ask(&mut app);
    assert!(shows(&app, "Fake") && !shows(&app, "Same as before"), "{:?}", app.screen().texts());
    // Nothing is asked with nothing typed.
    app.press_key("enter").unwrap();
    app.press_key("alt+enter").unwrap();
    app.settle();
    assert!(there(&app, "ask-field"));

    app.type_text("id:ask-field", "shorter").unwrap();
    app.settle();
    assert!(shows(&app, "Rewrite") && shows(&app, "Write below") && !shows(&app, "Fake"), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    comes(&mut app, "ask-reply");
    assert!(shows(&app, "shorter") && shows(&app, LAST), "{:?}", app.screen().texts());
    assert!(!app.on_disk().contains("Rewritten"));

    app.press_key("enter").unwrap();
    app.settle();
    assert!(!there(&app, "ask"));
    assert!(shows(&app, "Replaced. Ctrl+Z undoes it") && !shows(&app, LAST), "{:?}", app.screen().texts());
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = app.on_disk();
    assert!(text.ends_with("\n\nRewritten **last** paragraph.\n"), "{text:?}");
    assert!(text.starts_with(&TEXT[..TEXT.find("Last paragraph").unwrap()]), "{text:?}");
    app.press_key("ctrl+z").unwrap();
    app.settle();
    assert!(shows(&app, LAST), "{:?}", app.screen().texts());
}

#[test]
fn alt_enter_writes_below_and_the_reply_can_still_go_the_other_way() {
    let mut app = start();
    asked(&mut app, "go on", "alt+enter");
    comes(&mut app, "ask-reply");
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "Inserted below.") && shows(&app, LAST), "{:?}", app.screen().texts());
    app.press_key("ctrl+z").unwrap();
    app.settle();

    asked(&mut app, "go on", "alt+enter");
    comes(&mut app, "ask-reply");
    app.press_key("alt+enter").unwrap();
    app.settle();
    assert!(shows(&app, "Replaced.") && !shows(&app, LAST), "{:?}", app.screen().texts());
}

#[test]
fn the_buttons_do_what_the_keys_do() {
    let mut app = start();
    ask(&mut app);
    app.type_text("id:ask-field", "polish").unwrap();
    app.settle();
    app.press("id:ask-rewrite").unwrap();
    comes(&mut app, "ask-reply");
    // Asking again keeps the words.
    app.press("id:ask-again").unwrap();
    app.settle();
    assert_eq!(app.screen().input_text("id:ask-field").unwrap(), Some("polish"));
    app.press("id:ask-below").unwrap();
    comes(&mut app, "ask-reply");
    app.press("id:ask-put-other").unwrap();
    app.settle();
    assert!(shows(&app, "Replaced."), "{:?}", app.screen().texts());

    asked(&mut app, "once more", "enter");
    comes(&mut app, "ask-reply");
    app.press("id:ask-discard").unwrap();
    app.settle();
    assert!(!there(&app, "ask"));
}

#[test]
fn escape_stops_a_command_that_is_still_writing() {
    let mut app = start();
    asked(&mut app, "slow down", "enter");
    comes(&mut app, "ask-stop");
    assert!(shows(&app, "slow down") && shows(&app, "Fake"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.settle();
    assert!(!there(&app, "ask"));
    // The command and what it started are gone (`pgrep` is Unix's).
    #[cfg(unix)]
    {
        let running = || std::process::Command::new("pgrep").args(["-f", "sleep 29.123"]).output().unwrap().status.success();
        assert!(until(&mut app, Duration::from_secs(3), |_| !running()), "the AI command still runs");
    }
    assert_eq!(app.on_disk(), TEXT);
}

#[test]
fn a_failing_command_says_why_and_can_be_tried_again() {
    let mut app = start();
    asked(&mut app, "fail please", "enter");
    comes(&mut app, "ask-why");
    assert!(shows(&app, "Fake stopped: “boom”"), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    comes(&mut app, "ask-retry");
    app.press_key("escape").unwrap();
    app.settle();
    assert!(!there(&app, "ask"));
    assert_eq!(app.on_disk(), TEXT);
}

#[test]
fn up_brings_back_the_last_request() {
    let mut app = start();
    asked(&mut app, "shorter", "enter");
    comes(&mut app, "ask-reply");
    app.press_key("escape").unwrap();
    app.settle();
    ask(&mut app);
    assert!(shows(&app, "Same as before"), "{:?}", app.screen().texts());
    app.press_key("up").unwrap();
    app.settle();
    assert_eq!(app.screen().input_text("id:ask-field").unwrap(), Some("shorter"));
}

#[test]
fn the_line_fits_between_its_text_and_the_next() {
    let dir = TempDir::new("ask-room");
    let note = dir.path().join("note.md");
    for block in ["one two", "# heading", "- item\n- item", "```\ncode\n```", "| a |\n| --- |\n| b |", "> quote", "$$\nx\n$$"] {
        std::fs::write(&note, format!("{block}\n\nthe next paragraph\n")).unwrap();
        let mut app = crate::start_headless(
            startup::Args { file: Some(note.clone()), help: false, config_dir: None },
            dir.path().join("data"),
            true,
        );
        app.wait_for("Ready").unwrap();
        app.type_text("label:Document", "").unwrap();
        app.press_key("ctrl+home").unwrap();
        app.settle();
        let before = spans(&app, "the next paragraph").0;
        app.press_key("ctrl+j").unwrap();
        app.settle();
        app.settle();
        let next = spans(&app, "the next paragraph").0;
        assert!(next > before + 20.0, "{block:?}: {before} to {next}");
        assert!(bottom(&app, "ask-line") <= next && next - bottom(&app, "ask-line") < 24.0, "{block:?}: {} {next}", bottom(&app, "ask-line"));
        assert!(top(&app, "ask-line") > top(&app, "ask"), "{block:?}");
        // A longer request takes more rows, and the text makes way.
        let rows = bottom(&app, "ask-line") - top(&app, "ask-line");
        app.type_text("id:ask-field", &"a long request ".repeat(16)).unwrap();
        app.settle();
        app.settle();
        let next = spans(&app, "the next paragraph").0;
        assert!(bottom(&app, "ask-line") - top(&app, "ask-line") > rows, "{block:?}");
        assert!(bottom(&app, "ask-line") <= next, "{block:?}");
        app.press_key("escape").unwrap();
        app.settle();
        app.settle();
        assert!(!there(&app, "ask"), "{block:?}: {:?}", app.screen().texts());
        assert_eq!(spans(&app, "the next paragraph").0, before, "{block:?}");
    }
}

#[test]
fn going_back_to_the_text_keeps_a_typed_request_only() {
    let mut app = start();
    ask(&mut app);
    app.type_text("label:Document", "").unwrap();
    app.settle();
    assert!(!there(&app, "ask"), "an empty line stays");

    ask(&mut app);
    app.type_text("id:ask-field", "warmer").unwrap();
    app.type_text("label:Document", "").unwrap();
    app.settle();
    assert!(there(&app, "ask-field"), "a typed request went");
    // Ctrl+J goes back to it, and Escape in the text closes it.
    app.press_key("ctrl+j").unwrap();
    app.settle();
    assert_eq!(app.screen().input_text("id:ask-field").unwrap(), Some("warmer"));
    app.type_text("label:Document", "").unwrap();
    app.press_key("escape").unwrap();
    app.settle();
    assert!(!there(&app, "ask"));
}

#[test]
fn text_changed_meanwhile_is_not_replaced() {
    let mut app = start();
    asked(&mut app, "shorter", "enter");
    comes(&mut app, "ask-reply");
    app.type_text("label:Document", " More").unwrap();
    app.settle();
    assert!(shows(&app, "can only go below it"), "{:?}", app.screen().texts());
    app.press("id:ask-put").unwrap();
    app.settle();
    assert!(shows(&app, "ref link. More") && shows(&app, "Inserted below."), "{:?}", app.screen().texts());
}

#[test]
fn an_empty_line_takes_what_the_ai_writes() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("enter").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.settle();
    app.type_text("id:ask-field", "a closing line").unwrap();
    app.settle();
    assert!(!shows(&app, "Write below"), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    comes(&mut app, "ask-reply");
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "Inserted. Ctrl+Z undoes it") && shows(&app, LAST), "{:?}", app.screen().texts());
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert_eq!(app.on_disk(), format!("{TEXT}\nRewritten **last** paragraph.\n"));
}

#[test]
fn the_palette_asks_and_lists_no_actions_but_the_users() {
    let dir = TempDir::new("ask-actions");
    let (note, config) = (dir.path().join("note.md"), dir.path().join("config"));
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(&note, TEXT).unwrap();
    let settings = serde_json::json!({ "ai": {
        "use": "Echo",
        "runners": [ { "name": "Echo", "command": ["sh", "-c", "cat >/dev/null; echo formal text"] } ],
        "actions": [ { "name": "Formal", "instruction": "Be formal." } ],
    } });
    std::fs::write(config.join("settings.json"), settings.to_string()).unwrap();
    let mut app =
        crate::start_headless(startup::Args { file: Some(note), help: false, config_dir: Some(config) }, dir.path().join("data"), false);
    app.wait_for("Ready").unwrap();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "AI: ").unwrap();
    app.settle();
    assert!(shows(&app, "AI: Formal") && !shows(&app, "Improve Writing"), "{:?}", app.screen().texts());
    app.type_text("id:palette", "Formal").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    comes(&mut app, "ask-reply");
    assert!(shows(&app, "formal text"), "{:?}", app.screen().texts());
    // The line has the keys, not the palette that closed.
    app.press_key("escape").unwrap();
    app.settle();
    assert!(!there(&app, "ask"));

    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "Ask AI").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    comes(&mut app, "ask-field");
    app.press_key("up").unwrap();
    app.settle();
    assert_eq!(app.screen().input_text("id:ask-field").unwrap(), Some("Be formal."));
}

#[test]
fn keys_stay_with_the_input_method_until_the_word_is_done() {
    let mut app = start();
    ask(&mut app);
    app.compose("id:ask-field", "geng duan").unwrap();
    for key in ["alt+enter", "escape"] {
        app.press_key(key).unwrap();
        app.settle();
        assert!(there(&app, "ask-field"), "{key} took the line away mid-word");
    }
}

#[test]
fn the_line_scrolls_into_view() {
    let dir = TempDir::new("ask-scroll");
    let note = dir.path().join("note.md");
    let text: Vec<String> = (1..=40).map(|n| format!("paragraph {n}.")).collect();
    std::fs::write(&note, text.join("\n\n")).unwrap();
    let mut app =
        crate::start_headless(startup::Args { file: Some(note), help: false, config_dir: None }, dir.path().join("data"), false);
    app.wait_for("Ready").unwrap();
    ask(&mut app);
    assert!(until(&mut app, LONG, |a| bottom(a, "ask-line") <= 736.0 && top(a, "ask-line") > 40.0), "{}", bottom(&app, "ask-line"));
}
