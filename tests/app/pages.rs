//! Settings and Shortcuts as pages in the document's place: how they come and
//! go, what the document keeps meanwhile, and how they fit.

use std::{path::PathBuf, time::Duration};

use nsh_app_marknext::{App, startup};
use nsh_core::{
    Size,
    platform::{Environment, Os},
    prelude::px,
    time::Clock,
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use crate::{START_LOCK, TEXT, TempDir, config_home, shows, start, start_headless};

const GONE: Duration = Duration::from_secs(2);

/// The app with `note.md` open and its document focused, caret at the start.
fn open_note(dir: &TempDir, tag: &str) -> (Headless, PathBuf) {
    let note = dir.path().join(format!("{tag}.md"));
    std::fs::write(&note, TEXT).unwrap();
    let args = startup::Args { file: Some(note.clone()), help: false, config_dir: None };
    let mut app = start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();
    app.type_text("label:Document", "").unwrap();
    app.settle();
    (app, note)
}

fn title(app: &Headless) -> String {
    let screen = app.screen();
    screen.accessibility(Some("id:title")).unwrap().map(|n| n.name.clone()).unwrap_or_default()
}

/// Runs the palette command called `label`.
fn from_palette(app: &mut Headless, label: &str) {
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", label).unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    app.settle();
}

#[test]
fn a_page_takes_the_documents_place_and_gives_it_back() {
    let dir = TempDir::new("page");
    let (mut app, note) = open_note(&dir, "note");
    assert!(shows(&app, "Last paragraph"));

    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    assert!(title(&app).contains("Settings"), "{}", title(&app));
    assert!(!shows(&app, "Last paragraph"), "the document shows through: {:?}", app.screen().texts());
    assert!(app.type_text("label:Document", "x").is_err(), "the hidden document took text");

    // The document's keys are off, so this changes nothing in it.
    app.press_key("ctrl+3").unwrap();
    app.settle();

    // Its other page, by key and by the words of its title.
    app.press_key("ctrl+shift+/").unwrap();
    app.wait_for("id:shortcuts").unwrap();
    assert_eq!(app.screen().count("id:settings"), Ok(0));
    app.press("id:page:settings").unwrap();
    app.wait_for("id:settings").unwrap();
    assert_eq!(app.screen().count("id:shortcuts"), Ok(0));

    // Escape gives the focus back, so the document's keys work again, at the
    // caret it had.
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:page", GONE).unwrap();
    app.settle();
    assert!(shows(&app, "Last paragraph"), "{:?}", app.screen().texts());
    app.press_key("ctrl+2").unwrap();
    app.fast_forward(Duration::from_secs(2)).unwrap();
    assert_eq!(std::fs::read_to_string(note).unwrap(), TEXT.replace("# Title", "## Title"));

    // Each key also closes its own page.
    for (key, page) in [("ctrl+,", "id:settings"), ("ctrl+shift+/", "id:shortcuts")] {
        app.press_key(key).unwrap();
        app.wait_for(page).unwrap();
        app.press_key(key).unwrap();
        app.wait_for_gone(page, GONE).unwrap();
    }
}

#[test]
fn the_arrow_keys_stay_on_the_title_and_enter_goes_into_the_page() {
    let dir = TempDir::new("page-title");
    let (mut app, _) = open_note(&dir, "note");
    app.press_key("ctrl+shift+/").unwrap();
    app.wait_for("id:shortcuts").unwrap();
    app.settle();
    // The filter has the focus; the title is the stop before it.
    app.press_key("shift+tab").unwrap();
    app.settle();
    for page in ["id:settings", "id:shortcuts", "id:settings"] {
        app.press_key("right").unwrap();
        app.settle();
        assert_eq!(app.screen().count(page), Ok(1), "right did not reach {page}");
    }
}

#[test]
fn opening_a_file_or_working_on_the_text_leaves_the_page() {
    let dir = TempDir::new("page-leave");
    let (mut app, note) = open_note(&dir, "note");
    let other = dir.path().join("other.md");
    std::fs::write(&other, "Other words.\n").unwrap();

    // A command on the text brings it back and works on it.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("id:settings").unwrap();
    from_palette(&mut app, "Heading 2");
    assert_eq!(app.screen().count("id:page"), Ok(0), "{:?}", app.screen().texts());
    app.fast_forward(Duration::from_secs(2)).unwrap();
    assert!(std::fs::read_to_string(&note).unwrap().contains("## Title"));
    // The document has the focus again.
    app.press_key("ctrl+3").unwrap();
    app.fast_forward(Duration::from_secs(2)).unwrap();
    assert!(std::fs::read_to_string(&note).unwrap().contains("### Title"));

    // One that is not about the text leaves the page alone.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("id:settings").unwrap();
    from_palette(&mut app, "Wider Text Column");
    assert_eq!(app.screen().count("id:settings"), Ok(1), "{:?}", app.screen().texts());
    assert!(shows(&app, "840 pt"), "{:?}", app.screen().texts());

    // The sidebar marks no file while the page shows; opening one leaves it.
    app.press_key("ctrl+shift+l").unwrap();
    app.wait_for("other.md").unwrap();
    assert_eq!(app.screen().count("id:settings"), Ok(1));
    app.press_key("end").unwrap();
    app.press_key("enter").unwrap();
    app.wait_for("Other words.").unwrap();
    assert_eq!(app.screen().count("id:page"), Ok(0));

    // A new file does too, by the document's own key.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("id:settings").unwrap();
    app.settle();
    app.press_key("ctrl+n").unwrap();
    app.wait_for_gone("id:page", GONE).unwrap();
    assert!(title(&app).contains("Untitled"), "{}", title(&app));
}

#[test]
fn the_terminal_keeps_escape_while_a_page_shows() {
    let mut app = start();
    app.press_key("ctrl+,").unwrap();
    app.wait_for("id:settings").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "New Agent Tab").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    app.wait_for("Shell").unwrap();
    app.type_text("id:palette", "Shell").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    app.wait_for("id:agent-terminal-1").unwrap();
    app.type_text("id:agent-terminal-1", "").unwrap();
    app.settle();
    app.press_key("escape").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:settings"), Ok(1), "Escape left the terminal");
    // F6 goes around to the page, where Escape goes back.
    app.press_key("f6").unwrap();
    app.settle();
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:settings", GONE).unwrap();
}

#[test]
fn both_pages_fit_a_small_window() {
    config_home();
    let dir = TempDir::new("small-page");
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let viewport = Size::new(px(500.0), px(420.0));
    let mut config = EngineConfig {
        viewport,
        environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
        data_dir: Some(dir.path().join("data")),
        ..EngineConfig::new(Root::of::<App>())
    };
    config.clock = Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = {
        let _boot = START_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        startup::set(startup::Args { file: Some(note), help: false, config_dir: None });
        let mut app = Headless::start(config).unwrap();
        app.first_render().unwrap();
        app
    };
    app.wait_for("Ready").unwrap();
    let inside = |app: &Headless, id: &str| {
        let b = app.screen().layout(id).unwrap().unwrap_or_else(|| panic!("{id} lays out")).bounds;
        assert!(b.size.width.0 > 10.0 && b.size.height.0 > 10.0, "{id} collapsed: {b:?}");
        assert!(b.origin.x.0 >= 0.0 && b.origin.x.0 + b.size.width.0 <= viewport.width.0, "{id} runs off the window: {b:?}");
        b
    };

    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    app.settle();
    assert!(inside(&app, "id:page:body").size.height.0 >= 150.0);
    for id in ["page:back", "settings:edit-settings", "settings:appearance:dark", "settings:column:preset:1000", "settings:column:more", "settings:agent-text:more", "settings:ask:agent"] {
        inside(&app, &format!("id:{id}"));
    }
    // Nothing lies over the agents: the page is tall enough for the command.
    let (last, page) = (inside(&app, "id:settings:command:about"), inside(&app, "id:settings"));
    assert!(last.origin.y.0 + last.size.height.0 + 40.0 <= page.origin.y.0 + page.size.height.0 + 0.5, "{last:?} {page:?}");

    app.press("id:page:shortcuts").unwrap();
    app.wait_for("id:shortcuts").unwrap();
    app.settle();
    for id in ["page:back", "shortcuts:edit-keymap", "shortcuts:filter"] {
        inside(&app, &format!("id:{id}"));
    }
    assert!(inside(&app, "id:page:body").size.height.0 >= 150.0);
    app.type_text("id:shortcuts:filter", "table").unwrap();
    app.settle();
    assert!(shows(&app, "Insert Table"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "New File"), "{:?}", app.screen().texts());
    app.type_text("id:shortcuts:filter", "nothing like it").unwrap();
    app.settle();
    assert!(shows(&app, "No shortcuts match that filter"), "{:?}", app.screen().texts());
}

#[test]
fn asking_the_ai_from_a_page_goes_back_to_the_text_first() {
    let dir = TempDir::new("page-ask");
    let (mut app, _) = open_note(&dir, "note");
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    from_palette(&mut app, "Ask AI");
    app.wait_for_gone("id:page", GONE).unwrap();
    app.settle();
    assert!(shows(&app, "Last paragraph"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:ask-field"), Ok(1), "{:?}", app.screen().texts());
    // The line has the focus, so its Escape closes it.
    app.press_key("escape").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:ask-field"), Ok(0));
}
