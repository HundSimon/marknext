//! The menus a right click opens, and what their rows do.

use std::{path::PathBuf, time::Duration};

use nsh_core::file_dialog::FileRequest;

use super::{Headless, Run, TempDir, shows, start, start_headless, start_with_other, startup, until};

/// The note with `sub/other.md` beside it, and the file tree showing.
fn with_files() -> Run {
    let mut app = start_with_other(false);
    app.press_key("ctrl+shift+e").unwrap();
    app.wait_for("text:sub").unwrap();
    app
}

/// A document holding `text`, with the caret in it.
fn opened(text: &str) -> Run {
    let dir = TempDir::new("menus");
    let note = dir.path().join("note.md");
    std::fs::write(&note, text).unwrap();
    std::fs::write(dir.path().join("dot.png"), b"a dot").unwrap();
    std::fs::write(dir.path().join("next.md"), "# Next one\n").unwrap();
    let mut app = start_headless(startup::Args { file: Some(note.clone()), help: false, config_dir: None }, dir.path().join("data"), false);
    app.wait_for("Ready").unwrap();
    app.type_text("label:Document", "").unwrap();
    app.settle();
    Run { app, note, _dir: dir }
}

/// Right-clicks `on` and gives the rows of the menu it opens.
fn menu(app: &mut Headless, on: &str) -> Vec<String> {
    app.right_click(on).unwrap();
    app.settle();
    rows(app)
}

const ROWS: &[&str] = &[
    "New File Here", "Rename…", "Copy Path", "Show in Folder", "Send Reference to Agent", "Move to Trash", "New File", "Open Folder…",
    "Cut", "Copy", "Paste", "Format", "Ask AI…", "Send to Agent", "Select All", "Table", "Open Link", "Copy Link", "Remove Link",
    "Copy Image", "Copy Image Link", "Remove Image", "Mark as Draft", "Mark as Ready", "Copy Link to Post", "New Post…", "Close",
    "Close Others", "New Agent Tab…",
];

fn rows(app: &Headless) -> Vec<String> {
    app.screen().texts().into_iter().filter(|t| ROWS.contains(t)).map(str::to_owned).collect()
}

fn choose(app: &mut Headless, label: &str) {
    app.press(&format!("text:{label}")).unwrap();
    app.settle();
}

fn saved(app: &mut Run) -> String {
    app.press_key("ctrl+s").unwrap();
    app.settle();
    app.on_disk()
}

fn rename_to(app: &mut Headless, name: &str) {
    app.wait_for("id:rename").unwrap();
    app.clear("id:rename").unwrap();
    app.type_text("id:rename", name).unwrap();
}

#[test]
fn a_files_menu_renames_it_in_its_row() {
    let mut app = with_files();
    let found = menu(&mut app, "id:files >> text:note.md");
    assert_eq!(found, ["New File Here", "Rename…", "Copy Path", "Show in Folder", "Send Reference to Agent", "Move to Trash"]);
    choose(&mut app, "Rename…");
    rename_to(&mut app, "plan");
    app.press_key("enter").unwrap();
    app.settle();
    let renamed = app.file().with_file_name("plan.md");
    assert!(renamed.is_file() && !app.file().exists(), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:rename"), Ok(0));
    // The open document goes on in the file's new name.
    app.type_text("label:Document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", " More.").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert!(std::fs::read_to_string(&renamed).unwrap().contains(" More."));
    assert!(!app.file().exists());
}

#[test]
fn f2_renames_and_escape_or_a_taken_name_changes_nothing() {
    let mut app = with_files();
    let taken = app.file().with_file_name("taken.md");
    std::fs::write(&taken, "taken").unwrap();
    // In the document F2 is nothing of the tree's.
    app.press_key("f6").unwrap();
    app.settle();
    app.press_key("f2").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:rename"), Ok(0));
    app.press_key("ctrl+shift+e").unwrap();
    app.settle();
    app.press_key("f2").unwrap();
    rename_to(&mut app, "other");
    app.press_key("escape").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:rename"), Ok(0));
    assert!(app.file().is_file());
    // The tree has the focus again: its keys work.
    app.press_key("f2").unwrap();
    rename_to(&mut app, "taken");
    // Delete in the name is not Move to Trash.
    app.press_key("delete").unwrap();
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "There is already a file called taken.md"), "{:?}", app.screen().texts());
    assert!(app.file().is_file());
    assert_eq!(std::fs::read_to_string(&taken).unwrap(), "taken");
}

#[test]
fn a_folders_menu_makes_a_file_in_it() {
    let mut app = with_files();
    let found = menu(&mut app, "id:files >> text:sub");
    assert_eq!(found, ["New File Here", "Copy Path", "Show in Folder"]);
    choose(&mut app, "New File Here");
    rename_to(&mut app, "fresh");
    app.press_key("enter").unwrap();
    app.settle();
    let fresh = app.file().with_file_name("sub").join("fresh.md");
    assert!(fresh.is_file(), "{:?}", app.screen().texts());
    // Named, it is ready to be written in.
    app.press_key("ctrl+end").unwrap();
    app.type_text("label:Document", "Hello").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert!(std::fs::read_to_string(&fresh).unwrap().contains("Hello"));
}

#[test]
fn the_trees_own_menu_is_for_no_file_and_a_key_asks_for_the_rows() {
    let mut app = with_files();
    assert_eq!(menu(&mut app, "id:files"), ["New File", "Open Folder…"]);
    app.press_key("escape").unwrap();
    app.settle();
    assert_eq!(rows(&app), [""; 0]);
    app.press_key("shift+f10").unwrap();
    app.settle();
    assert!(rows(&app).contains(&"Rename…".to_owned()), "{:?}", app.screen().texts());
    // The keys go through the rows, and Enter chooses one.
    app.press_key("escape").unwrap();
    app.settle();
    app.press_key("f2").unwrap();
    app.wait_for("id:rename").unwrap();
}

#[test]
fn paths_are_copied_shown_and_trashed() {
    let mut app = with_files();
    app.on_pick_save_path(None).unwrap();
    let path = std::path::absolute(app.file()).unwrap().display().to_string();
    menu(&mut app, "id:files >> text:note.md");
    choose(&mut app, "Copy Path");
    assert_eq!(app.screen().clipboard(), Some(path.as_str()));
    menu(&mut app, "id:files >> text:note.md");
    choose(&mut app, "Show in Folder");
    menu(&mut app, "id:files >> text:note.md");
    choose(&mut app, "Move to Trash");
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Moved note.md to the trash")), "{:?}", app.screen().texts());
    assert_eq!(app.screen().file_requests(), [FileRequest::RevealPath(path.clone().into()), FileRequest::MoveToTrash(path.into())]);
    // The document it was has made way for an empty one.
    assert!(!shows(&app, "star item"), "{:?}", app.screen().texts());
}

#[test]
fn a_selections_menu_formats_copies_and_cuts_it() {
    let mut app = opened("First words.\n\nSecond words.\n");
    app.press_key("ctrl+a").unwrap();
    app.settle();
    assert_eq!(menu(&mut app, "text:First words."), ["Cut", "Copy", "Paste", "Format", "Ask AI…", "Send to Agent"]);
    app.hover("text:Format").unwrap();
    app.wait_for("text:Strikethrough").unwrap();
    choose(&mut app, "Bold");
    assert_eq!(saved(&mut app), "**First words.**\n\n**Second words.**\n");
    // The click kept the selection, and so did the choice.
    menu(&mut app, "text:First words.");
    choose(&mut app, "Cut");
    let html = app.screen().clipboard_item().and_then(|i| i.html.clone()).unwrap_or_default();
    // Markdown as text, as Ctrl+C copies it.
    assert_eq!(app.screen().clipboard(), Some("**First words.**\n\n**Second words.**"));
    assert!(html.contains("<strong>First words.</strong>") && html.contains("data-pm-slice=\""), "{html}");
    assert_eq!(saved(&mut app).trim(), "");
}

#[test]
fn elsewhere_in_the_text_the_caret_moves_there_first() {
    let mut app = opened("First words.\n\nSecond words.\n");
    app.press_key("ctrl+end").unwrap();
    assert_eq!(menu(&mut app, "text:First words."), ["Paste", "Select All", "Ask AI…"]);
    app.press_key("escape").unwrap();
    app.settle();
    app.type_text("label:Document", "X").unwrap();
    let text = saved(&mut app);
    let first = text.lines().next().unwrap();
    assert!(first.contains('X') && text.contains("Second words.\n"), "{text:?}");
    menu(&mut app, "text:Second words.");
    choose(&mut app, "Select All");
    app.press_key("backspace").unwrap();
    assert_eq!(saved(&mut app).trim(), "");
}

#[test]
fn a_key_opens_the_menu_at_the_caret() {
    let mut app = opened("First words.\n\nSecond words.\n");
    app.press_key("shift+f10").unwrap();
    app.settle();
    assert_eq!(rows(&app), ["Paste", "Select All", "Ask AI…"]);
    choose(&mut app, "Select All");
    app.press_key("shift+f10").unwrap();
    app.settle();
    assert_eq!(rows(&app), ["Cut", "Copy", "Paste", "Format", "Ask AI…", "Send to Agent"]);
    app.press_key("escape").unwrap();
    app.settle();
    assert_eq!(rows(&app), [""; 0]);
    // Source mode has the plain ones.
    app.press_key("ctrl+/").unwrap();
    app.settle();
    app.press_key("shift+f10").unwrap();
    app.settle();
    assert_eq!(rows(&app), ["Cut", "Copy", "Paste", "Select All"]);
}

#[test]
fn a_links_menu_opens_copies_and_removes_it() {
    // Clicks go to the middle of the column: links that reach it.
    const AWAY: &str = "away over the hills and further than the middle of this whole column of text";
    const BESIDE: &str = "beside the hills and further than the middle of this whole column of text";
    let mut app = opened(&format!("[{AWAY}](https://example.com/a)\n\n[{BESIDE}](next.md#part)\n\n[short](https://example.com/b)\n"));
    let (away, beside) = (format!("text:{AWAY} >> nth=0"), format!("text:{BESIDE} >> nth=0"));
    assert_eq!(menu(&mut app, &away), ["Open Link", "Copy Link", "Remove Link", "Paste", "Select All", "Ask AI…"]);
    choose(&mut app, "Copy Link");
    assert_eq!(app.screen().clipboard(), Some("https://example.com/a"));
    menu(&mut app, &away);
    choose(&mut app, "Open Link");
    assert_eq!(app.screen().opened_urls(), ["https://example.com/a"]);
    // The space after a link is not the link.
    assert_eq!(menu(&mut app, "text:short >> nth=0"), ["Paste", "Select All", "Ask AI…"]);
    app.press_key("escape").unwrap();
    app.settle();
    menu(&mut app, &away);
    choose(&mut app, "Remove Link");
    assert_eq!(saved(&mut app), format!("{AWAY}\n\n[{BESIDE}](next.md#part)\n\n[short](https://example.com/b)\n"));
    // A Markdown file opens here.
    menu(&mut app, &beside);
    choose(&mut app, "Open Link");
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Next one")), "{:?}", app.screen().texts());
}

#[test]
fn a_tables_menu_adds_and_deletes_rows() {
    let mut app = opened("| A | B |\n| --- | --- |\n| one | two |\n");
    assert_eq!(menu(&mut app, "text:one"), ["Paste", "Select All", "Table", "Ask AI…"]);
    app.hover("text:Table").unwrap();
    app.wait_for("text:Add Row Below").unwrap();
    choose(&mut app, "Add Row Below");
    assert_eq!(saved(&mut app).lines().count(), 4, "{:?}", app.on_disk());
    menu(&mut app, "text:two");
    app.hover("text:Table").unwrap();
    app.wait_for("text:Delete Column").unwrap();
    choose(&mut app, "Delete Column");
    let text = saved(&mut app);
    assert!(text.contains("one") && !text.contains("two"), "{text:?}");
}

#[test]
fn an_images_menu_copies_shows_and_removes_it() {
    // The headless engine loads no images: their place says so.
    const DOT_VIEW: &str = "text:Image not found: dot.png";
    let mut app = opened("Before.\n\n![a dot](dot.png)\n\nAfter.\n");
    app.on_pick_save_path(None).unwrap();
    assert_eq!(menu(&mut app, DOT_VIEW), ["Copy Image", "Show in Folder", "Remove Image"]);
    choose(&mut app, "Show in Folder");
    let file = std::path::absolute(app.file().with_file_name("dot.png")).unwrap();
    assert_eq!(app.screen().file_requests(), [FileRequest::RevealPath(file)]);
    menu(&mut app, DOT_VIEW);
    choose(&mut app, "Copy Image");
    assert!(shows(&app, "Copied the image"), "{:?}", app.screen().texts());
    menu(&mut app, DOT_VIEW);
    choose(&mut app, "Remove Image");
    let text = saved(&mut app);
    assert!(!text.contains("dot.png") && text.contains("Before.") && text.contains("After."), "{text:?}");
}

#[test]
fn front_matter_fields_keep_their_own_menus() {
    let mut app = start();
    assert_eq!(menu(&mut app, "text:Details"), [""; 0]);
}

#[test]
fn posts_are_marked_linked_and_renamed_from_their_rows() {
    let dir = TempDir::new("menus-posts");
    let root = dir.path().join("site");
    let posts = root.join("content/posts");
    std::fs::create_dir_all(&posts).unwrap();
    std::fs::write(root.join("hugo.toml"), "baseURL = 'https://example.org/'\n").unwrap();
    let post = |title: &str| format!("---\ntitle: {title}\ndate: 2026-01-02\n---\n\nWords of {title}.\n");
    std::fs::write(posts.join("open.md"), post("Open one")).unwrap();
    std::fs::write(posts.join("other.md"), post("Other one")).unwrap();
    let file: PathBuf = posts.join("open.md");
    let mut app = start_headless(startup::Args { file: Some(file), help: false, config_dir: None }, dir.path().join("data"), false);
    app.wait_for("Ready").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.settle();
    app.type_text("id:palette", "Show Posts").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Other one")), "{:?}", app.screen().texts());
    for (row, name) in [("Other one", "other.md"), ("Open one", "open.md")] {
        let on = format!("id:posts >> text:{row}");
        let found = menu(&mut app, &on);
        assert_eq!(
            found,
            ["Mark as Draft", "Copy Link to Post", "Rename…", "Copy Path", "Show in Folder", "Send Reference to Agent", "Move to Trash"]
        );
        choose(&mut app, "Mark as Draft");
        let text = std::fs::read_to_string(posts.join(name)).unwrap();
        assert!(text.contains("draft: true") && text.contains(&format!("Words of {row}.")), "{text:?}");
        assert!(until(&mut app, Duration::from_secs(5), |a| {
            a.screen().texts().iter().filter(|t| **t == "Draft").count() >= 1
        }));
        assert!(until(&mut app, Duration::from_secs(5), |a| !shows(a, "Marked as ready") && rows(a).is_empty()));
        let mut found = menu(&mut app, &on);
        assert!(until(&mut app, Duration::from_secs(5), |a| { found = rows(a); !found.is_empty() }));
        assert_eq!(found[0], "Mark as Ready");
        choose(&mut app, "Mark as Ready");
        assert!(std::fs::read_to_string(posts.join(name)).unwrap().contains("draft: false"));
    }
    menu(&mut app, "id:posts >> text:Other one");
    choose(&mut app, "Copy Link to Post");
    assert_eq!(app.screen().clipboard(), Some("[Other one]({{< ref \"posts/other.md\" >}})"));
    // Renaming goes on in the file tree.
    menu(&mut app, "id:posts >> text:Other one");
    choose(&mut app, "Rename…");
    rename_to(&mut app, "another");
    app.press_key("enter").unwrap();
    app.settle();
    assert!(posts.join("another.md").is_file() && !posts.join("other.md").exists(), "{:?}", app.screen().texts());
}

#[test]
fn agent_tabs_close_from_their_menu() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    for _ in 0..2 {
        app.press_key("ctrl+shift+`").unwrap();
        app.wait_for("Start an agent").unwrap();
        app.press_key("enter").unwrap();
        app.settle();
    }
    assert_eq!(menu(&mut app, "id:agent-tab-2"), ["Close", "Close Others", "New Agent Tab…"]);
    choose(&mut app, "Close");
    assert_eq!((app.screen().count("id:agent-tab-2"), app.screen().count("id:agent-tab-3")), (Ok(0), Ok(1)));
    menu(&mut app, "id:agent-tab-1");
    choose(&mut app, "Close Others");
    // One program is left, with no strip.
    assert_eq!((app.screen().count("id:agent-terminal-1"), app.screen().count("id:agent-terminal-3")), (Ok(1), Ok(0)));
}
