//! The settings modal, each run with a config folder of its own.

use std::time::Duration;

use nsh_app_marknext::startup;
use serde_json::{Value, json};

use crate::{TEXT, TempDir, shows, start_headless};

fn settings_in(dir: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
}

#[test]
fn the_settings_dialog_changes_the_look_and_the_runner_and_keeps_the_rest() {
    let dir = TempDir::new("settings");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let mine = json!({
        "agents": [ { "name": "aider", "command": ["aider"] } ],
        "ai": { "runners": [ { "name": "Fake", "command": ["sh", "-c", "cat"] } ] }
    });
    std::fs::write(config.join("settings.json"), mine.to_string()).unwrap();
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let args = startup::Args { file: Some(note), help: false, config_dir: Some(config.clone()) };
    let mut app = start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();

    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    assert_eq!(app.screen().count("id:settings:tab:blog"), Ok(0), "Blog tab should stay hidden outside a blog");
    assert_eq!(app.screen().count("id:settings:column:reset"), Ok(0), "Reset stays hidden at default column width");

    app.press("id:settings:appearance:dark").unwrap();
    app.settle();
    assert!(shows(&app, "Appearance: dark"), "{:?}", app.screen().texts());
    assert_eq!(settings_in(&config)["appearance"], "dark");

    app.press("id:settings:column:more").unwrap();
    app.settle();
    assert!(shows(&app, "840 pt"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:settings:column:reset"), Ok(1), "Reset appears after modifying width");
    app.press("id:settings:column:reset").unwrap();
    app.settle();
    assert!(shows(&app, "760 pt"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:settings:column:reset"), Ok(0), "Reset hides again at default width");

    app.press("id:settings:column:preset:1000").unwrap();
    app.settle();
    assert!(shows(&app, "1000 pt"), "{:?}", app.screen().texts());
    app.press("id:settings:column:preset:760").unwrap();
    app.settle();
    assert!(shows(&app, "760 pt"), "{:?}", app.screen().texts());

    app.press("id:settings:agent-text:less").unwrap();
    app.settle();
    assert!(shows(&app, "12 pt"), "{:?}", app.screen().texts());

    app.press("id:settings:tab:ai").unwrap();
    app.settle();
    assert!(shows(&app, "Fake"), "{:?}", app.screen().texts());
    assert!(shows(&app, "sh -c cat"), "{:?}", app.screen().texts());

    app.press("id:settings:runner:Fake").unwrap();
    app.settle();
    let written = settings_in(&config);
    assert_eq!(written["ai"]["use"], "Fake");
    assert_eq!(written["ai"]["runners"], mine["ai"]["runners"]);
    assert_eq!(written["agents"], mine["agents"]);

    app.press("id:settings:runner:auto").unwrap();
    app.press("id:settings:tab:appearance").unwrap();
    app.settle();
    app.press("id:settings:appearance:system").unwrap();
    app.settle();
    let written = settings_in(&config);
    assert_eq!(written.get("appearance"), None);
    assert_eq!(written["ai"].get("use"), None);

    app.press_key("escape").unwrap();
    app.wait_for_gone("Reading width", Duration::from_secs(2)).unwrap();

    // Ctrl+, toggles Settings open and closed.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    app.press_key("ctrl+,").unwrap();
    app.wait_for_gone("Reading width", Duration::from_secs(2)).unwrap();
}

#[test]
fn blog_tab_appears_when_inside_a_blog_site() {
    let dir = TempDir::new("settings-blog");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let cfg = json!({ "blog": { "publish": ["hugo", "--minify"] } });
    std::fs::write(config.join("settings.json"), cfg.to_string()).unwrap();

    let site = dir.path().join("site");
    let post = site.join("content/posts/hello.md");
    std::fs::create_dir_all(post.parent().unwrap()).unwrap();
    std::fs::write(site.join("hugo.toml"), "title = 'Journal'\n").unwrap();
    std::fs::write(&post, "---\ntitle: Hello\n---\n\nBody.\n").unwrap();

    let args = startup::Args { file: Some(post), help: false, config_dir: Some(config) };
    let mut app = start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();

    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    assert_eq!(app.screen().count("id:settings:tab:blog"), Ok(1), "Blog tab should appear inside a blog");

    app.press("id:settings:tab:blog").unwrap();
    app.settle();
    assert!(shows(&app, "Hugo"), "{:?}", app.screen().texts());
    assert!(shows(&app, "hugo --minify"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:settings:site"), Ok(1));

    app.press("id:settings:close").unwrap();
    app.wait_for_gone("hugo --minify", Duration::from_secs(2)).unwrap();
}

#[test]
fn a_broken_settings_file_is_left_alone() {
    let dir = TempDir::new("settings-broken");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("settings.json"), "{ \"ai\": ").unwrap();
    let args = startup::Args { file: None, help: false, config_dir: Some(config.clone()) };
    let mut app = start_headless(args, dir.path().join("data"), true);
    app.settle();
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    app.press("id:settings:appearance:light").unwrap();
    app.settle();
    assert!(shows(&app, "Not saved: settings.json has a mistake"), "{:?}", app.screen().texts());
    assert_eq!(std::fs::read_to_string(config.join("settings.json")).unwrap(), "{ \"ai\": ");
}

#[test]
fn shortcut_hints_setting_toggles_visual_hints_and_persists() {
    let dir = TempDir::new("settings-hints");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let args = startup::Args { file: Some(note.clone()), help: false, config_dir: Some(config.clone()) };
    let mut app = start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();

    // Enabled by default: palette shows individual keycaps and navigation footer.
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    assert_eq!(app.screen().count("id:palette-footer"), Ok(1));
    assert!(shows(&app, "Ctrl") && shows(&app, "Shift"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.wait_for_gone("Show All Commands", Duration::from_secs(2)).unwrap();

    // Hide shortcut hints in Settings and verify persistence in settings.json.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Shortcut hints").unwrap();
    app.press("id:settings:shortcut-hints:hide").unwrap();
    app.settle();
    assert!(shows(&app, "Shortcut hints hidden"), "{:?}", app.screen().texts());
    assert_eq!(settings_in(&config)["shortcut_hints"], false);

    // AI tab omits the Ask AI keycap hint while hints are hidden.
    app.press("id:settings:tab:ai").unwrap();
    app.settle();
    assert!(!shows(&app, "Ask AI"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.wait_for_gone("Inline AI runner", Duration::from_secs(2)).unwrap();

    // Command palette omits both the footer and per-row keycaps while hidden.
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    assert_eq!(app.screen().count("id:palette-footer"), Ok(0));
    assert!(!app.screen().texts().iter().any(|t| *t == "Ctrl"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.wait_for_gone("Show All Commands", Duration::from_secs(2)).unwrap();

    // Re-enabling restores hints and removes the key from settings.json.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Shortcut hints").unwrap();
    app.press("id:settings:shortcut-hints:show").unwrap();
    app.settle();
    assert!(shows(&app, "Shortcut hints shown"), "{:?}", app.screen().texts());
    assert_eq!(settings_in(&config).get("shortcut_hints"), None);
    app.press_key("escape").unwrap();
    app.wait_for_gone("Shortcut hints", Duration::from_secs(2)).unwrap();

    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    assert_eq!(app.screen().count("id:palette-footer"), Ok(1));
    assert!(app.screen().texts().iter().any(|t| *t == "Ctrl"), "{:?}", app.screen().texts());
    drop(app);

    // Starting with `"shortcut_hints": false` loads hidden from the first frame.
    std::fs::write(config.join("settings.json"), r#"{ "shortcut_hints": false }"#).unwrap();
    let args = startup::Args { file: Some(note), help: false, config_dir: Some(config) };
    let mut app = start_headless(args, dir.path().join("data2"), true);
    app.wait_for("Ready").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    assert_eq!(app.screen().count("id:palette-footer"), Ok(0));
    assert!(!app.screen().texts().iter().any(|t| *t == "Ctrl"), "{:?}", app.screen().texts());
}
