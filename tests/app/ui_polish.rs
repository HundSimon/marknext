//! Headless UI tests for interactive chrome controls, debounced stats,
//! and compact-viewport overlays.

use std::time::Duration;

use nsh_app_marknext::{App, startup};
use nsh_core::{
    Size,
    platform::{Environment, Os},
    prelude::px,
    time::Clock,
};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use crate::{START_LOCK, TEXT, TempDir, config_home, shows, start, start_manual, until};

#[test]
fn find_bar_prev_and_next_buttons_step_through_matches() {
    let dir = TempDir::new("find-nav");
    let note = dir.path().join("note.md");
    std::fs::write(&note, "cat one\n\ncat two\n\ncat three\n").unwrap();
    let mut app = crate::start_headless(startup::Args { file: Some(note), help: false, config_dir: None }, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+f").unwrap();
    app.settle();
    app.type_text("id:find-query", "cat").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "1 of 3")), "{:?}", app.screen().texts());
    app.press("id:find::Next").unwrap();
    app.settle();
    assert!(shows(&app, "2 of 3"), "{:?}", app.screen().texts());
    app.press("id:find::Previous").unwrap();
    app.settle();
    assert!(shows(&app, "1 of 3"), "{:?}", app.screen().texts());
}

#[test]
fn ai_preview_apply_and_discard_buttons_work_with_pointer() {
    let mut app = start();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "polish").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "Done")), "{:?}", app.screen().texts());
    app.press("id:ai::Apply").unwrap();
    app.settle();
    assert!(shows(&app, "Rewritten last paragraph."), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:ai-preview"), Ok(0));

    // Discard button cancels a pending reply without changing the document.
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "slow check").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Writing…")), "{:?}", app.screen().texts());
    app.press("id:ai::Cancel").unwrap();
    app.settle();
    assert!(shows(&app, "Discarded the AI reply"), "{:?}", app.screen().texts());
}

#[test]
fn conflict_compare_modal_can_resolve_directly() {
    let mut app = start_manual();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", " Local.").unwrap();
    app.written_elsewhere("Last paragraph", "Remote paragraph");
    app.press_key("ctrl+s").unwrap();
    app.wait_for("Keep mine").unwrap();
    app.press("id:doc::Compare").unwrap();
    app.wait_for("On disk").unwrap();
    app.press("id:compare::TakeTheirs").unwrap();
    app.wait_for_gone("On disk", Duration::from_secs(2)).unwrap();
    assert!(shows(&app, "Remote paragraph"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "Local."), "{:?}", app.screen().texts());
}

#[test]
fn agent_tab_strip_supports_new_and_close_buttons() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.press_key("ctrl+shift+`").unwrap();
    app.wait_for("Start an agent").unwrap();
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "Shell 2"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:agent-tab-new"), Ok(1));
    // Closing the second tab leaves one program and hides the tab strip again.
    app.press("id:agent-tab-close-2").unwrap();
    app.settle();
    assert!(!shows(&app, "Shell 2"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:agent-tab-new"), Ok(0));
}

#[test]
fn debounced_word_count_updates_and_heading_jump_stays_fresh() {
    let mut app = start_manual();
    assert!(shows(&app, "12 words · 1 min read"), "{:?}", app.screen().texts());
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", " extra words").unwrap();
    // Debounced: before 200 ms the old count stays; after 250 ms it catches up.
    assert!(shows(&app, "12 words · 1 min read"), "{:?}", app.screen().texts());
    app.fast_forward(Duration::from_millis(250)).unwrap();
    assert!(shows(&app, "14 words · 1 min read"), "{:?}", app.screen().texts());

    // Immediately after inserting a heading, Go to Heading refreshes eagerly.
    app.press_key("enter").unwrap();
    app.type_text("label:Document", "## Fresh Heading").unwrap();
    app.press_key("ctrl+shift+o").unwrap();
    app.settle();
    assert!(shows(&app, "## Fresh Heading"), "{:?}", app.screen().texts());
}

#[test]
fn settings_dialog_fits_inside_a_compact_viewport() {
    config_home();
    let dir = TempDir::new("compact-settings");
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
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();

    let close = app.screen().layout("id:settings:close").unwrap().expect("Close button lays out");
    assert!(close.bounds.origin.y.0 + close.bounds.size.height.0 <= viewport.height.0, "Close button clipped off compact viewport: {close:?}");
    let dialog = app.screen().layout("id:settings").unwrap().expect("Settings dialog lays out");
    assert!(dialog.bounds.size.width.0 <= viewport.width.0, "Settings dialog overflowed narrow viewport: {dialog:?}");
    assert!(dialog.bounds.size.height.0 <= viewport.height.0, "Settings dialog overflowed compact viewport: {dialog:?}");
    let body = app.screen().layout("id:settings:body").unwrap().expect("Settings body lays out");
    assert!(body.bounds.size.height.0 >= 150.0, "Settings body collapsed in compact viewport: {body:?}");
    // Compact viewport collapses the left rail into a top bar above the body.
    let ai_tab = app.screen().layout("id:settings:tab:ai").unwrap().expect("AI tab lays out");
    assert!(
        ai_tab.bounds.origin.y.0 + ai_tab.bounds.size.height.0 <= body.bounds.origin.y.0 + 1.0,
        "Expected top tab bar in compact viewport: ai_tab={ai_tab:?}, body={body:?}"
    );
    let edit_settings = app.screen().layout("id:settings:edit-settings").unwrap().expect("Config link lays out");
    assert!(edit_settings.bounds.size.width.0 >= 40.0, "Inline config link collapsed horizontally: {edit_settings:?}");
    assert!(
        app.screen().layout("id:settings:status").unwrap().is_none(),
        "Settings dialog should not display the document status bar text"
    );

    app.press("id:settings:close").unwrap();
    app.wait_for_gone("Reading width", Duration::from_secs(2)).unwrap();
}

#[test]
fn settings_dialog_body_is_visible_in_a_normal_viewport() {
    config_home();
    let dir = TempDir::new("normal-settings");
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let args = startup::Args { file: Some(note), help: false, config_dir: None };
    let mut app = crate::start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();

    let dialog = app.screen().layout("id:settings").unwrap().expect("Settings dialog lays out");
    let body = app.screen().layout("id:settings:body").unwrap().expect("Settings body lays out");
    let system_card = app.screen().layout("id:settings:appearance:system").unwrap().expect("System theme card lays out");
    let light_card = app.screen().layout("id:settings:appearance:light").unwrap().expect("Light theme card lays out");
    let dark_card = app.screen().layout("id:settings:appearance:dark").unwrap().expect("Dark theme card lays out");
    let ai_tab = app.screen().layout("id:settings:tab:ai").unwrap().expect("AI nav tab lays out");
    let edit_settings = app.screen().layout("id:settings:edit-settings").unwrap().expect("Rail config link lays out");
    assert!(body.bounds.size.height.0 >= 300.0, "Settings body collapsed in normal viewport: {body:?}");
    assert!(
        ai_tab.bounds.origin.x.0 + ai_tab.bounds.size.width.0 <= body.bounds.origin.x.0 + 1.0,
        "Expected two-pane left rail beside body on desktop viewport: ai_tab={ai_tab:?}, body={body:?}"
    );
    assert!(edit_settings.bounds.size.width.0 >= 100.0, "Rail config link collapsed: {edit_settings:?}");
    // Three theme preview cards sit side by side inside the body without overlapping.
    for card in [&system_card, &light_card, &dark_card] {
        assert!(card.bounds.size.width.0 >= 80.0 && card.bounds.size.height.0 >= 50.0, "Theme card collapsed: {card:?}");
        assert!(
            card.bounds.origin.y.0 >= body.bounds.origin.y.0
                && card.bounds.origin.y.0 + card.bounds.size.height.0
                    <= body.bounds.origin.y.0 + body.bounds.size.height.0,
            "Theme card fell outside settings body: card={card:?}, body={body:?}, dialog={dialog:?}"
        );
    }
    assert!(system_card.bounds.origin.x.0 + system_card.bounds.size.width.0 <= light_card.bounds.origin.x.0 + 0.5);
    assert!(light_card.bounds.origin.x.0 + light_card.bounds.size.width.0 <= dark_card.bounds.origin.x.0 + 0.5);
    assert!(
        app.screen().layout("id:settings:status").unwrap().is_none(),
        "Settings dialog should not display the document status bar text"
    );

    // AI Actions tab lays out full-width radio rows and non-collapsed inline config link.
    app.press("id:settings:tab:ai").unwrap();
    app.settle();
    let auto_row = app.screen().layout("id:settings:runner:auto").unwrap().expect("Auto runner row lays out");
    assert!(auto_row.bounds.size.width.0 >= 250.0 && auto_row.bounds.size.height.0 >= 30.0, "Runner row collapsed: {auto_row:?}");
    let ai_cfg_link = app.screen().layout("id:settings:ai:edit-settings").unwrap().expect("AI config link lays out");
    assert!(ai_cfg_link.bounds.size.width.0 >= 60.0, "AI config link collapsed: {ai_cfg_link:?}");

    app.press("id:settings:close").unwrap();
    app.wait_for_gone("Inline AI runner", Duration::from_secs(2)).unwrap();
}

#[test]
fn command_palette_and_shortcuts_overlay_reflect_custom_keymap() {
    let dir = TempDir::new("custom-keymap-ui");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("keymap.json"),
        r#"[
            { "key": "ctrl+alt+s", "command": "file::SaveAs" },
            { "key": "mod+p", "command": "-file::QuickOpen" }
        ]"#,
    )
    .unwrap();
    let note = dir.path().join("note.md");
    std::fs::write(&note, TEXT).unwrap();
    let args = startup::Args { file: Some(note), help: false, config_dir: Some(config) };
    let mut app = crate::start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();

    // Command palette renders the custom rebinding as individual keycaps.
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "Save As").unwrap();
    app.settle();
    assert!(shows(&app, "Save As…"), "{:?}", app.screen().texts());
    let texts = app.screen().texts();
    assert!(texts.iter().any(|t| *t == "Ctrl"), "{texts:?}");
    assert!(texts.iter().any(|t| *t == "Alt"), "{texts:?}");
    assert!(texts.iter().any(|t| *t == "S"), "{texts:?}");
    app.press_key("escape").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("Show All Commands", Duration::from_secs(2)).unwrap();

    // Keyboard Shortcuts overlay reflects both the rebinding and unbinding.
    app.press_key("ctrl+shift+/").unwrap();
    app.wait_for("Keyboard Shortcuts").unwrap();
    app.type_text("id:shortcuts:filter", "Go to File").unwrap();
    app.settle();
    assert!(shows(&app, "Go to File…"), "{:?}", app.screen().texts());
    assert!(shows(&app, "Palette only"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.settle();
    // First Escape clears the filter without closing the overlay.
    assert!(shows(&app, "Keyboard Shortcuts"), "{:?}", app.screen().texts());
    assert!(shows(&app, "New File"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.wait_for_gone("Keyboard Shortcuts", Duration::from_secs(2)).unwrap();
}

#[test]
fn keyboard_shortcuts_dialog_filters_and_fits_compact_viewport() {
    config_home();
    let dir = TempDir::new("compact-shortcuts");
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

    // Open Keyboard Shortcuts directly from Settings' shortcut action.
    app.press_key("ctrl+,").unwrap();
    app.wait_for("Reading width").unwrap();
    app.press("id:settings:open-shortcuts").unwrap();
    app.wait_for("Keyboard Shortcuts").unwrap();
    assert_eq!(app.screen().count("id:settings"), Ok(0), "Settings should close when opening Shortcuts");

    let dialog = app.screen().layout("id:shortcuts").unwrap().expect("Shortcuts dialog lays out");
    let body = app.screen().layout("id:shortcuts:body").unwrap().expect("Shortcuts body lays out");
    let close = app.screen().layout("id:shortcuts:close").unwrap().expect("Close button lays out");
    let keymap_link = app.screen().layout("id:shortcuts:edit-keymap").unwrap().expect("Keymap link lays out");
    assert!(dialog.bounds.size.width.0 <= viewport.width.0, "Shortcuts dialog overflowed width: {dialog:?}");
    assert!(dialog.bounds.size.height.0 <= viewport.height.0, "Shortcuts dialog overflowed height: {dialog:?}");
    assert!(body.bounds.size.height.0 >= 150.0, "Shortcuts body collapsed: {body:?}");
    assert!(close.bounds.origin.y.0 + close.bounds.size.height.0 <= viewport.height.0, "Close button clipped: {close:?}");
    assert!(keymap_link.bounds.size.width.0 >= 40.0, "Keymap link collapsed: {keymap_link:?}");

    // Filtering narrows the list live.
    app.type_text("id:shortcuts:filter", "table").unwrap();
    app.settle();
    assert!(shows(&app, "Insert Table"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "New File"), "{:?}", app.screen().texts());

    app.press("id:shortcuts:close").unwrap();
    app.wait_for_gone("Keyboard Shortcuts", Duration::from_secs(2)).unwrap();
}

#[test]
fn full_height_sidebar_aligns_tabs_and_posts_filter() {
    let dir = TempDir::new("sidebar-redesign");
    let site = dir.path().join("site");
    let posts = site.join("content/posts");
    std::fs::create_dir_all(&posts).unwrap();
    std::fs::write(site.join("hugo.toml"), "title = 'Journal'\n").unwrap();
    let hello = posts.join("hello.md");
    std::fs::write(&hello, "---\ntitle: Hello Draft\ndate: 2026-01-02\ndraft: true\ntags: [rust]\n---\n\nFirst words.\n").unwrap();
    std::fs::write(posts.join("older.md"), "---\ntitle: Older Post\ndate: 2025-05-06\ntags: [go]\n---\n\nSecond words.\n").unwrap();

    let args = startup::Args { file: Some(hello), help: false, config_dir: None };
    let mut app = crate::start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();

    // Open the Posts sidebar via command palette.
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "Show Posts").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(3), |a| shows(a, "Older Post")), "{:?}", app.screen().texts());

    // Sidebar runs full-height from the very top edge, beside the editor title bar.
    let sidebar = app.screen().layout("id:sidebar").unwrap().expect("Sidebar lays out");
    let title = app.screen().layout("id:title").unwrap().expect("Editor title lays out");
    assert!(sidebar.bounds.origin.y.0 <= 0.5, "Expected full-height sidebar starting at top edge: {sidebar:?}");
    assert!(
        title.bounds.origin.x.0 >= sidebar.bounds.origin.x.0 + sidebar.bounds.size.width.0 - 0.5,
        "Expected editor title beside full-height sidebar: sidebar={sidebar:?}, title={title:?}"
    );

    // The three words sit side by side in the title bar row, centred on the
    // editor title's line (no leading window controls headless).
    let files_tab = app.screen().layout("id:sidebar-files").unwrap().expect("Files tab lays out");
    let outline_tab = app.screen().layout("id:sidebar-outline").unwrap().expect("Outline tab lays out");
    let posts_tab = app.screen().layout("id:sidebar-posts").unwrap().expect("Posts tab lays out");
    let tab_center = files_tab.bounds.origin.y.0 + files_tab.bounds.size.height.0 / 2.0;
    let title_center = title.bounds.origin.y.0 + title.bounds.size.height.0 / 2.0;
    assert!(
        (tab_center - title_center).abs() <= 0.5,
        "Tabs should share the title bar's center line: tab={files_tab:?}, title={title:?}"
    );
    assert!((files_tab.bounds.origin.y.0 - posts_tab.bounds.origin.y.0).abs() <= 0.5, "Tabs should share one row");
    let left = |app: &Headless, selector: &str| {
        app.screen().layout(selector).unwrap().unwrap_or_else(|| panic!("{selector} lays out")).bounds.origin.x.0
    };
    // The first word starts where the posts' titles do, and the gaps between words are even.
    let (word, row) = (left(&app, "id:sidebar-files >> text:Files"), left(&app, "id:sidebar >> text:Older Post"));
    assert!((word - row).abs() <= 0.5, "Tabs should start at the rows' text edge: {word} and {row}");
    for (tab, next) in [(&files_tab, &outline_tab), (&outline_tab, &posts_tab)] {
        let end = tab.bounds.origin.x.0 + tab.bounds.size.width.0;
        assert!((end - next.bounds.origin.x.0).abs() <= 0.5, "Tabs should touch: {tab:?}, {next:?}");
    }

    // Filter pill aligns beneath the tabs, filters live, and clears cleanly via its clear button.
    let filter = app.screen().layout("id:posts-filter").unwrap().expect("Posts filter lays out");
    assert!(filter.bounds.origin.x.0 >= 12.0, "Filter input should respect left margin: {filter:?}");
    assert!(
        filter.bounds.origin.y.0 >= posts_tab.bounds.origin.y.0 + posts_tab.bounds.size.height.0,
        "Filter should sit below the tabs: tab={posts_tab:?}, filter={filter:?}"
    );
    assert!(shows(&app, "2026-01-02"), "{:?}", app.screen().texts());
    assert!(shows(&app, "Draft"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:posts-filter-clear"), Ok(0));

    app.type_text("id:posts-filter", "Older").unwrap();
    app.settle();
    assert!(shows(&app, "Older Post"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "Hello Draft"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:posts-filter-clear"), Ok(1));

    app.press("id:posts-filter-clear").unwrap();
    app.settle();
    assert!(shows(&app, "Hello Draft"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:posts-filter-clear"), Ok(0));
}

#[test]
fn sidebar_tabs_stay_put_and_follow_the_arrow_keys() {
    let dir = TempDir::new("sidebar-tabs");
    let site = dir.path().join("site");
    let posts = site.join("content/posts");
    std::fs::create_dir_all(&posts).unwrap();
    std::fs::write(site.join("hugo.toml"), "title = 'Journal'\n").unwrap();
    let hello = posts.join("hello.md");
    std::fs::write(&hello, "---\ntitle: Hello\ndate: 2026-01-02\n---\n\n# Heading\n").unwrap();

    let args = startup::Args { file: Some(hello), help: false, config_dir: None };
    let mut app = crate::start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+shift+e").unwrap();
    app.wait_for("id:sidebar-posts").unwrap();

    const TABS: [&str; 3] = ["id:sidebar-files", "id:sidebar-outline", "id:sidebar-posts"];
    let places = |app: &Headless| TABS.map(|t| app.screen().layout(t).unwrap().expect("the tab lays out").bounds);
    let selected = |app: &Headless| {
        let of = |t: &&str| app.screen().accessibility(Some(t)).unwrap().is_some_and(|n| n.selected);
        TABS.iter().filter(|t| of(t)).copied().collect::<Vec<_>>()
    };
    let before = places(&app);
    assert_eq!(selected(&app), [TABS[0]]);

    // A press shows the view and moves no tab.
    for tab in [TABS[2], TABS[1], TABS[0]] {
        app.press(tab).unwrap();
        app.settle();
        assert_eq!(selected(&app), [tab]);
        assert_eq!(places(&app), before, "{tab} moved the tabs");
    }

    // The press put the focus in the list. Shift+Tab goes back to the tabs, one
    // stop of the focus, where each arrow key shows the next view.
    app.press_key("shift+tab").unwrap();
    app.settle();
    for tab in [TABS[1], TABS[2], TABS[0]] {
        app.press_key("right").unwrap();
        app.fast_forward(Duration::from_millis(50)).unwrap();
        assert_eq!(selected(&app), [tab]);
    }
    // Enter goes into the list, whose own arrow keys leave the tabs alone.
    app.press_key("enter").unwrap();
    app.fast_forward(Duration::from_millis(50)).unwrap();
    app.press_key("right").unwrap();
    app.settle();
    assert_eq!(selected(&app), [TABS[0]]);
}

#[test]
fn showing_a_sidebar_view_focuses_its_list() {
    let dir = TempDir::new("sidebar-focus");
    let site = dir.path().join("site");
    let posts = site.join("content/posts");
    std::fs::create_dir_all(&posts).unwrap();
    std::fs::write(site.join("hugo.toml"), "title = 'Journal'\n").unwrap();
    let hello = posts.join("hello.md");
    std::fs::write(&hello, "---\ntitle: Hello\ndate: 2026-01-02\n---\n\n# Heading\n").unwrap();

    let args = startup::Args { file: Some(hello), help: false, config_dir: None };
    let mut app = crate::start_headless(args, dir.path().join("data"), true);
    app.wait_for("Ready").unwrap();
    let is_selected =
        |app: &Headless, tab: &str| app.screen().accessibility(Some(tab)).unwrap().is_some_and(|n| n.selected);
    // With the focus in the list, `back` Shift+Tabs reach the tabs and Left shows
    // the tab before. From the document they would not.
    let in_list = |app: &mut Headless, back: usize, before: &str| {
        for _ in 0..back {
            app.press_key("shift+tab").unwrap();
            app.settle();
        }
        app.press_key("left").unwrap();
        app.settle();
        assert!(is_selected(app, before), "the focus was not in the list: expected {before}");
    };

    // The shortcut, with the sidebar hidden and then with another view shown.
    app.type_text("label:Document", "").unwrap();
    for _ in 0..2 {
        app.press_key("ctrl+shift+e").unwrap();
        app.wait_for("id:sidebar-posts").unwrap();
        app.settle();
        in_list(&mut app, 1, "id:sidebar-posts");
        app.press_key("f6").unwrap();
        app.settle();
    }

    // The toggle, back on the view it had.
    app.press("id:sidebar-files").unwrap();
    app.settle();
    app.press_key("ctrl+shift+l").unwrap();
    app.wait_for_gone("id:sidebar-files", Duration::from_secs(2)).unwrap();
    app.press_key("ctrl+shift+l").unwrap();
    app.wait_for("id:sidebar-files").unwrap();
    app.settle();
    in_list(&mut app, 1, "id:sidebar-posts");

    // The palette, which gives the focus back to the document as it closes. The
    // posts' filter is a stop between the list and the tabs.
    app.press("id:sidebar-files").unwrap();
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "Show Posts").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    app.wait_for("id:posts-filter").unwrap();
    app.settle();
    in_list(&mut app, 2, "id:sidebar-outline");
}
