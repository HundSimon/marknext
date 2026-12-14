//! The Settings page, each run with a config folder of its own.

use std::time::Duration;

use nsh_app_marknext::startup;
use nsh_core::Checked;
use nsh_testing::Headless;
use serde_json::{Value, json};

use crate::{TEXT, TempDir, shows, start_headless};

fn settings_in(dir: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
}

/// Picks who answers Ask AI: the item in the open list, not the trigger,
/// which reads the same name when it is already the choice.
fn choose_asking(app: &mut Headless, name: &str) {
    app.press("id:settings:ask:agent").unwrap();
    app.settle();
    app.press(&format!("role:option[{name}]")).unwrap();
    app.settle();
}

#[test]
fn the_settings_page_changes_the_look_and_the_runner_and_keeps_the_rest() {
    let dir = TempDir::new("settings");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    // "use" starts Ask AI on Echo whatever agents this computer has: with
    // none (a CI runner) the first runner found would be the choice, and
    // choosing it again would change nothing.
    let mine = json!({
        "agents": [ { "name": "aider", "command": ["aider"] } ],
        "ai": {
            "use": "Echo",
            "runners": [
                { "name": "Echo", "command": ["sh", "-c", "echo"] },
                { "name": "Fake", "command": ["sh", "-c", "cat"] }
            ]
        }
    });
    std::fs::write(config.join("settings.json"), mine.to_string()).unwrap();
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let args = startup::Args { file: Some(note), help: false, config_dir: Some(config.clone()) };
    let mut app = start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();

    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    assert!(shows(&app, "sh -c echo"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:settings:site"), Ok(0), "the blog's rows stay hidden outside a blog");
    assert_eq!(app.screen().count("id:settings:agent-text:reset"), Ok(0), "Reset stays hidden at the default size");

    app.press("id:settings:appearance:dark").unwrap();
    app.settle();
    assert!(shows(&app, "Appearance: dark"), "{:?}", app.screen().texts());
    assert_eq!(settings_in(&config)["appearance"], "dark");

    app.press("id:settings:column:more").unwrap();
    app.settle();
    assert!(shows(&app, "840 pt"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().accessibility_state("id:settings:column:preset:760").unwrap().checked, Some(Checked::False));

    app.press("id:settings:column:preset:1000").unwrap();
    app.settle();
    assert!(shows(&app, "1000 pt"), "{:?}", app.screen().texts());
    app.press("id:settings:column:preset:760").unwrap();
    app.settle();
    assert!(shows(&app, "760 pt"), "{:?}", app.screen().texts());

    app.press("id:settings:agent-text:less").unwrap();
    app.settle();
    assert!(shows(&app, "12 pt"), "{:?}", app.screen().texts());
    app.press("id:settings:agent-text:reset").unwrap();
    app.settle();
    assert!(shows(&app, "13 pt"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:settings:agent-text:reset"), Ok(0), "Reset hides again at the default size");

    choose_asking(&mut app, "Fake");
    assert!(shows(&app, "sh -c cat"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:settings:ask:model"), Ok(0), "a command of the user's own says its model itself");
    let written = settings_in(&config);
    assert_eq!(written["ai"]["use"], "Fake");
    assert_eq!(written["ai"]["runners"], mine["ai"]["runners"]);
    assert_eq!(written["agents"], mine["agents"]);

    app.press("id:settings:appearance:system").unwrap();
    app.settle();
    let written = settings_in(&config);
    assert_eq!(written.get("appearance"), None);

    app.press_key("escape").unwrap();
    app.wait_for_gone("Reading width", Duration::from_secs(2)).unwrap();

    // Ctrl+, toggles Settings open and closed.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    app.press_key("ctrl+,").unwrap();
    app.wait_for_gone("Reading width", Duration::from_secs(2)).unwrap();
}

#[test]
fn the_blog_shows_on_settings_inside_a_blog_site() {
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
    assert!(shows(&app, "Hugo"), "{:?}", app.screen().texts());
    assert!(shows(&app, "hugo --minify"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:settings:site"), Ok(1));

    app.press("id:page:back").unwrap();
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

    // The way back loses its keycap and keeps its words.
    assert!(!app.screen().texts().contains(&"Esc"), "{:?}", app.screen().texts());
    assert!(shows(&app, "Back to note.md"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.wait_for_gone("Back to note.md", Duration::from_secs(2)).unwrap();

    // Command palette omits both the footer and per-row keycaps while hidden.
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    assert_eq!(app.screen().count("id:palette-footer"), Ok(0));
    assert!(!app.screen().texts().contains(&"Ctrl"), "{:?}", app.screen().texts());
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
    assert!(app.screen().texts().contains(&"Ctrl"), "{:?}", app.screen().texts());
    drop(app);

    // Starting with `"shortcut_hints": false` loads hidden from the first frame.
    std::fs::write(config.join("settings.json"), r#"{ "shortcut_hints": false }"#).unwrap();
    let args = startup::Args { file: Some(note), help: false, config_dir: Some(config) };
    let mut app = start_headless(args, dir.path().join("data2"), true);
    app.wait_for("Ready").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    assert_eq!(app.screen().count("id:palette-footer"), Ok(0));
    assert!(!app.screen().texts().contains(&"Ctrl"), "{:?}", app.screen().texts());
}

/// A stand-in for Codex: it lists two models, and answers a prompt with the
/// arguments it was given.
#[cfg(unix)]
fn fake_codex(dir: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join("codex");
    let script = r#"#!/bin/sh
if [ "$1" = debug ]; then
  echo '{"models":[{"slug":"gpt-6-sol","visibility":"list"},{"slug":"gpt-6-luna","visibility":"list"}]}'
else
  [ "$1" = exec ] && cat >/dev/null
  echo "Got: $*"
fi
"#;
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program.to_str().unwrap().to_owned()
}

#[cfg(unix)]
fn with_fake_codex(dir: &TempDir, ai: Value) -> (Headless, std::path::PathBuf) {
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let codex = fake_codex(dir.path());
    let mut settings = json!({
        "agents": [ { "name": "Codex", "command": [codex, "--full-auto"] } ],
        "ai": { "use": "Codex", "runners": [ { "name": "Codex", "command": [codex, "exec"] }, { "name": "Fake", "command": ["cat"] } ] }
    });
    for (key, value) in ai.as_object().unwrap() {
        settings["ai"][key] = value.clone();
    }
    std::fs::write(config.join("settings.json"), settings.to_string()).unwrap();
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let args = startup::Args { file: Some(note), help: false, config_dir: Some(config.clone()) };
    let mut app = start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();
    (app, config)
}

#[cfg(unix)]
fn command_line(app: &Headless) -> String {
    let line = app.screen().texts().iter().find(|t| t.contains("/codex")).map(|t| (*t).to_owned());
    line.unwrap_or_else(|| panic!("no command in {:?}", app.screen().texts()))
}

#[cfg(unix)]
#[test]
fn an_agents_model_and_effort_are_kept_and_used() {
    let dir = TempDir::new("settings-agents");
    let (mut app, config) = with_fake_codex(&dir, json!({}));
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Ask AI with").unwrap();
    assert!(!app.screen().texts().iter().any(|t| t.contains("Not installed")), "{:?}", app.screen().texts());
    assert!(command_line(&app).ends_with("/codex exec"), "{}", command_line(&app));

    // Tab takes the rest of a model the program lists, and goes on to the effort.
    app.type_text("id:settings:agent:Codex:model", "gpt-6-l").unwrap();
    app.wait_for("una").unwrap();
    assert!(shows(&app, "Tab completes"), "{:?}", app.screen().texts());
    app.press_key("tab").unwrap();
    app.settle();
    assert_eq!(app.screen().input_field_text("id:settings:agent:Codex:model"), Ok(Some("gpt-6-luna")));
    assert_eq!(settings_in(&config)["agents"][0]["model"], "gpt-6-luna");
    assert!(shows(&app, "Up and Down step through them"), "{:?}", app.screen().texts());

    app.press_key("down").unwrap();
    app.press_key("down").unwrap();
    app.settle();
    assert_eq!(app.screen().input_field_text("id:settings:agent:Codex:effort"), Ok(Some("medium")));
    assert!(
        command_line(&app).ends_with("/codex -m gpt-6-luna -c model_reasoning_effort=medium --full-auto"),
        "{}",
        command_line(&app)
    );

    // Ask AI shows what it takes from the agent, until it has its own.
    app.type_text("id:settings:ask:effort", "l").unwrap();
    app.press_key("backspace").unwrap();
    app.settle();
    assert_eq!(settings_in(&config)["agents"][0]["effort"], "medium");
    assert!(command_line(&app).ends_with("exec -m gpt-6-luna -c model_reasoning_effort=medium"), "{}", command_line(&app));
    app.type_text("id:settings:ask:effort", "low").unwrap();
    app.press_key("enter").unwrap();
    app.settle();
    let written = settings_in(&config);
    assert_eq!(written["ai"]["effort"], "low");
    assert_eq!(written["ai"].get("model"), None);
    assert_eq!(written["agents"][0]["command"][1], "--full-auto", "the rest of the entry stays");

    // And the answer comes from that command.
    app.press_key("escape").unwrap();
    app.wait_for_gone("Ask AI with", Duration::from_secs(2)).unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.settle();
    app.type_text("id:ask-field", "shorter").unwrap();
    app.press_key("enter").unwrap();
    app.wait_for("Got: exec -m gpt-6-luna -c model_reasoning_effort=low").unwrap();
}

#[cfg(unix)]
#[test]
fn a_wrong_effort_is_said_and_not_kept() {
    let dir = TempDir::new("settings-effort");
    let (mut app, config) = with_fake_codex(&dir, json!({}));
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Ask AI with").unwrap();
    app.type_text("id:settings:agent:Codex:effort", "hgih").unwrap();
    app.settle();
    assert!(shows(&app, "Codex has no effort called “hgih”"), "{:?}", app.screen().texts());
    assert!(!command_line(&app).contains("hgih"), "{}", command_line(&app));
    app.press_key("enter").unwrap();
    app.settle();
    assert_eq!(settings_in(&config)["agents"][0].get("effort"), None);
}

#[cfg(unix)]
#[test]
fn a_choice_is_kept_when_the_page_goes_and_dropped_with_its_agent() {
    let dir = TempDir::new("settings-keep");
    let (mut app, config) = with_fake_codex(&dir, json!({ "model": "gpt-6-sol" }));
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Ask AI with").unwrap();
    assert_eq!(app.screen().input_field_text("id:settings:ask:model"), Ok(Some("gpt-6-sol")));
    app.type_text("id:settings:ask:effort", "max").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("Ask AI with", Duration::from_secs(2)).unwrap();
    assert_eq!(settings_in(&config)["ai"]["effort"], "max");

    app.press_key("ctrl+,").unwrap();
    app.wait_for("Ask AI with").unwrap();
    app.type_text("id:settings:agent:Codex:effort", "low").unwrap();
    app.settle();
    assert!(command_line(&app).contains("effort=low"), "{}", command_line(&app));
    choose_asking(&mut app, "Fake");
    assert!(shows(&app, "cat") && !app.screen().texts().iter().any(|t| t.contains("/codex")), "{:?}", app.screen().texts());
    let written = settings_in(&config);
    assert_eq!(written["ai"]["use"], "Fake");
    assert_eq!((written["ai"].get("model"), written["ai"].get("effort")), (None, None));
}
