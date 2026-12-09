//! The app driven headless: the real UI with nsh's test engine, no window.
//!
//! Every test opens the same file (`startup` is set once per process), so
//! they take turns and each starts from the same text.

use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard, Once},
    time::{Duration, Instant},
};

use nsh_app_marknext::{App, startup};
use nsh_core::{Size, platform::{Environment, Os}, prelude::px};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

const TEXT: &str = "---\ntitle: Note\n---\n\n# Title\n\n* star item\n* another\n\n[r]: https://example.com\n\nLast paragraph with snake_case and a [ref link][r].\n";

fn file() -> PathBuf {
    static INIT: Once = Once::new();
    let dir = std::env::temp_dir().join(format!("marknext-tests-{}", std::process::id()));
    let path = dir.join("note.md");
    INIT.call_once(|| {
        std::fs::create_dir_all(&dir).unwrap();
        // No user keymap or recent files from this machine.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", dir.join("config")) };
        // A stand-in for an AI command: slow or failing when asked to be.
        std::fs::create_dir_all(dir.join("config/marknext")).unwrap();
        let script = "p=$(cat); case \"$p\" in *slow*) sleep 29.123;; *fail*) echo boom >&2; exit 3;; esac; printf 'Rewritten **last** paragraph.\\n'";
        let settings = serde_json::json!({ "ai": { "use": "Fake", "runners": [ { "name": "Fake", "command": ["sh", "-c", script] } ] } });
        std::fs::write(dir.join("config/marknext/settings.json"), settings.to_string()).unwrap();
        startup::set(startup::Args { file: Some(path.clone()), help: false });
    });
    path
}

struct Run {
    app: Headless,
    _turn: MutexGuard<'static, ()>,
}

impl std::ops::Deref for Run {
    type Target = Headless;
    fn deref(&self) -> &Headless {
        &self.app
    }
}

impl std::ops::DerefMut for Run {
    fn deref_mut(&mut self) -> &mut Headless {
        &mut self.app
    }
}

fn start() -> Run {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::write(file(), TEXT).unwrap();
    let viewport = Size::new(px(1100.0), px(760.0));
    let config = EngineConfig {
        viewport,
        environment: Environment { window: viewport, os: Os::Linux, ..Environment::default() },
        ..EngineConfig::new(Root::of::<App>())
    };
    let mut app = Headless::start(config).unwrap();
    app.first_render().unwrap();
    app.wait_for("Ready").unwrap();
    Run { app, _turn: turn }
}

fn shows(app: &Headless, text: &str) -> bool {
    app.screen().texts().iter().any(|t| t.contains(text))
}

/// Whether the screen's texts, run together, hold `text`: a terminal
/// line that wrapped is two texts.
fn shows_across(app: &Headless, text: &str) -> bool {
    app.screen().texts().concat().contains(text)
}

/// Lets timers run until `done` holds, for up to `limit`.
fn until(app: &mut Headless, limit: Duration, mut done: impl FnMut(&Headless) -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        app.settle();
        if done(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn on_disk() -> String {
    std::fs::read_to_string(file()).unwrap()
}

#[test]
fn the_palette_comes_with_ctrl_shift_p() {
    let mut app = start();
    app.wait_for("Title").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.press_key("escape").unwrap();
    app.wait_for_gone("Show All Commands", Duration::from_secs(2)).unwrap();
}

#[test]
fn ctrl_p_opens_recent_files_from_the_document() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    app.settle();
    assert!(shows(&app, "note.md"), "{:?}", app.screen().texts());
}

#[test]
fn the_palette_opens_over_a_focused_terminal_and_ctrl_p_stays_with_the_shell() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    // The terminal has the keyboard focus once typed into.
    app.type_text("id:agent-terminal-1", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    app.settle();
    assert!(!shows(&app, "Open a recent file"), "ctrl+p left the terminal: {:?}", app.screen().texts());
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
}

#[test]
fn opening_and_saving_changes_no_bytes() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert_eq!(on_disk(), TEXT);
}

#[test]
fn an_edit_rewrites_only_its_block() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:document", " Added").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    assert!(shows(&app, "Saved "), "{:?}", app.screen().texts());
    let expected = TEXT.replace("[ref link][r].", "[ref link][r]. Added");
    assert_eq!(on_disk(), expected);
}

#[test]
fn edits_are_saved_without_asking() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:document", " Auto").unwrap();
    let saved = until(&mut app, Duration::from_secs(5), |_| on_disk().contains("Auto"));
    assert!(saved, "not saved: {:?}", on_disk());
    assert!(!shows(&app, "note.md •"), "still marked dirty: {:?}", app.screen().texts());
}

#[test]
fn changes_on_disk_show_up_in_a_clean_document() {
    let mut app = start();
    app.wait_for("Title").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(file(), TEXT.replace("# Title", "# Renamed elsewhere")).unwrap();
    let shown = until(&mut app, Duration::from_secs(5), |app| shows(app, "Renamed elsewhere"));
    assert!(shown, "{:?}", app.screen().texts());
    assert!(shows(&app, "Reloaded"), "{:?}", app.screen().texts());
}

#[test]
fn source_mode_shows_the_markdown_and_takes_edits_back() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+/").unwrap();
    app.settle();
    assert!(shows(&app, "(source)"), "{:?}", app.screen().texts());
    app.type_text("id:source", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:source", "\nTyped as *source*.\n").unwrap();
    app.press_key("ctrl+/").unwrap();
    app.settle();
    assert!(!shows(&app, "(source)"), "{:?}", app.screen().texts());
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = on_disk();
    assert!(text.starts_with(TEXT.trim_end()), "{text:?}");
    assert!(text.contains("Typed as *source*."), "{text:?}");
}

#[test]
fn the_agent_panel_runs_a_shell_through_the_pty() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "echo marknext-$((1+1))\r").unwrap();
    app.wait_for_within("marknext-2", Duration::from_secs(10)).unwrap();
}

#[test]
fn formatting_keys_change_the_block_and_save_in_markdown() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+2").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = on_disk();
    assert!(text.ends_with("\n## Last paragraph with snake_case and a [ref link][r].\n"), "{text:?}");
    // Everything above the changed block is as it was.
    assert!(text.starts_with(&TEXT[..TEXT.find("Last paragraph").unwrap()]), "{text:?}");
}

#[test]
fn agent_tabs_keep_their_programs_apart() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "echo first-$((1+1))\r").unwrap();
    app.wait_for_within("first-2", Duration::from_secs(10)).unwrap();
    // One program: no tab strip, so no tab named after it.
    assert!(!app.screen().texts().iter().any(|t| *t == "Shell"), "{:?}", app.screen().texts());
    // A second shell from the agent list: the shell is listed first.
    app.press_key("ctrl+shift+`").unwrap();
    app.wait_for("Start an agent").unwrap();
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "Shell 2"), "{:?}", app.screen().texts());
    assert!(app.screen().texts().iter().any(|t| *t == "Shell"), "{:?}", app.screen().texts());
    app.type_text("id:agent-terminal-2", "echo second-$((2+2))\r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "second-4")), "{:?}", app.screen().texts());
    // Back to the first tab: its screen is as it was.
    app.press_key("ctrl+pageup").unwrap();
    app.settle();
    assert!(shows(&app, "first-2"), "{:?}", app.screen().texts());
}

#[test]
fn an_ended_program_starts_again_on_enter() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "exit\r").unwrap();
    // A lone program has no tab strip: its own screen says it ended.
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "press Enter to start again")), "{:?}", app.screen().texts());
    app.type_text("id:agent-terminal-1", "\r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| !shows(a, "press Enter to start again")), "{:?}", app.screen().texts());
    app.type_text("id:agent-terminal-1", "echo again-$((1+2))\r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "again-3")), "{:?}", app.screen().texts());
}

#[test]
fn f6_moves_between_document_and_agent_and_context_is_pasted() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "").unwrap();
    app.press_key("f6").unwrap();
    app.settle();
    app.press_key("ctrl+end").unwrap();
    app.settle();
    // The shell's reference: the file and the paragraph's lines, typed
    // into its prompt as a paste and not run.
    app.press_key("ctrl+alt+r").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows_across(a, "note.md:12-12")), "{:?}", app.screen().texts());
    assert!(shows(&app, "Sent a reference to lines 12-12 to Shell"), "{:?}", app.screen().texts());
    // Sending moved the focus to the agent; F6 brings it back.
    app.press_key("f6").unwrap();
    app.settle();
    app.press_key("ctrl+alt+s").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows_across(a, "From note.md, lines 12-12")), "{:?}", app.screen().texts());
}

/// The file as another program left it: `TEXT` with `from` made `to`.
fn written_elsewhere(from: &str, to: &str) {
    let text = TEXT.replace(from, to);
    // A new file in its place, as editors and agents write.
    let temp = file().with_extension("tmp");
    std::fs::write(&temp, text).unwrap();
    std::fs::rename(&temp, file()).unwrap();
}

#[test]
fn a_save_merges_what_another_program_wrote_to_other_blocks() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:document", " Mine.").unwrap();
    written_elsewhere("# Title", "# Their title");
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = on_disk();
    assert!(text.contains("# Their title\n"), "{text:?}");
    assert!(text.contains("[ref link][r]. Mine.\n"), "{text:?}");
    assert!(shows(&app, "Their title"), "{:?}", app.screen().texts());
}

#[test]
fn a_conflict_waits_for_a_choice_and_takes_the_file() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.type_text("id:document", " Mine.").unwrap();
    written_elsewhere("Last paragraph", "Their last paragraph");
    app.press_key("ctrl+s").unwrap();
    app.wait_for("Keep mine").unwrap();
    // Their text stays on disk while the choice waits, autosave or not.
    until(&mut app, Duration::from_millis(1500), |_| false);
    assert!(on_disk().contains("Their last paragraph"), "{:?}", on_disk());
    app.press("id:doc::Compare").unwrap();
    app.wait_for("On disk").unwrap();
    app.press_key("escape").unwrap();
    app.settle();
    app.press("id:doc::TakeTheirs").unwrap();
    app.wait_for_gone("Keep mine", Duration::from_secs(2)).unwrap();
    assert!(shows(&app, "Their last paragraph"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "Mine."), "{:?}", app.screen().texts());
}

#[test]
fn an_ai_action_replaces_the_block_in_one_undoable_step() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+shift+p").unwrap();
    app.wait_for("Show All Commands").unwrap();
    app.type_text("id:palette", "Improve Writing").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(10), |a| shows(a, "Done")), "{:?}", app.screen().texts());
    assert!(shows(&app, "Improve Writing · lines 12-12 · Fake"), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    app.settle();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let text = on_disk();
    assert!(text.ends_with("\n\nRewritten **last** paragraph.\n"), "{text:?}");
    assert!(text.starts_with(&TEXT[..TEXT.find("Last paragraph").unwrap()]), "{text:?}");
    app.press_key("ctrl+z").unwrap();
    app.settle();
    assert!(shows(&app, "Last paragraph with snake_case and a ref link."), "{:?}", app.screen().texts());
}

#[test]
fn escape_stops_an_ai_command_that_is_still_writing() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "slow down").unwrap();
    app.settle();
    assert!(shows(&app, "Rewrite: slow down"), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Writing…")), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.settle();
    assert!(shows(&app, "Discarded the AI reply"), "{:?}", app.screen().texts());
    assert!(!shows(&app, "Writing…"), "{:?}", app.screen().texts());
    // The command and what it started are gone (`pgrep` is Unix's).
    #[cfg(unix)]
    {
        let running = || std::process::Command::new("pgrep").args(["-f", "sleep 29.123"]).output().unwrap().status.success();
        assert!(until(&mut app, Duration::from_secs(3), |_| !running()), "the AI command still runs");
    }
}

#[test]
fn a_failing_ai_command_says_why_and_changes_nothing() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "fail please").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "Failed: it ended with code 3: boom")), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    app.settle();
    assert!(shows(&app, "The AI command failed"), "{:?}", app.screen().texts());
    app.press_key("escape").unwrap();
    app.settle();
    assert_eq!(on_disk(), TEXT);
}

/// A second Markdown file in the workspace (the test file's folder).
fn other_file() -> PathBuf {
    let path = file().parent().unwrap().join("sub/other.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "# Other\n\nfirst line\n\na unique needle line\n").unwrap();
    path
}

fn title(app: &Headless) -> String {
    app.screen().texts().first().map(|t| t.to_string()).unwrap_or_default()
}

#[test]
fn quick_open_finds_a_file_of_the_workspace_by_a_few_letters() {
    other_file();
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+p").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "sub/other.md")), "{:?}", app.screen().texts());
    app.type_text("id:palette", "sbothr").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| title(a) == "other.md"), "{:?}", app.screen().texts());
    assert!(shows(&app, "a unique needle line"), "{:?}", app.screen().texts());
}

#[test]
fn search_in_files_opens_the_file_at_the_matching_line() {
    other_file();
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+shift+f").unwrap();
    app.settle();
    app.type_text("id:palette", "unique needle").unwrap();
    assert!(
        until(&mut app, Duration::from_secs(5), |a| shows(a, "sub/other.md:5  a unique needle line")),
        "{:?}",
        app.screen().texts()
    );
    app.press_key("enter").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| title(a) == "other.md"), "{:?}", app.screen().texts());
    assert!(shows(&app, "sub/other.md:5"), "{:?}", app.screen().texts());
}

#[test]
fn find_highlights_matches_and_replace_all_is_saved() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+h").unwrap();
    app.wait_for("Replace with").ok();
    app.type_text("id:find-query", "snake").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "1 of 1")), "{:?}", app.screen().texts());
    app.type_text("id:find-with", "camel").unwrap();
    app.press("id:find::ReplaceAll").unwrap();
    app.settle();
    assert!(shows(&app, "Replaced 1 match (Ctrl+Z takes it back)"), "{:?}", app.screen().texts());
    assert!(until(&mut app, Duration::from_secs(3), |_| on_disk().contains("with camel_case")), "{:?}", on_disk());
    app.press("id:find::Close").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:find-bar"), Ok(0), "{:?}", app.screen().texts());
}

#[test]
fn go_to_heading_lists_the_documents_headings() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+shift+o").unwrap();
    app.settle();
    app.type_text("id:palette", "tit").unwrap();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "# Title")), "{:?}", app.screen().texts());
    app.press_key("enter").unwrap();
    app.settle();
    assert!(!shows(&app, "# Title"), "{:?}", app.screen().texts());
}

#[test]
fn the_sidebar_shows_the_folder_and_the_outline() {
    other_file();
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+shift+l").unwrap();
    assert!(until(&mut app, Duration::from_secs(5), |a| shows(a, "sub")), "{:?}", app.screen().texts());
    app.press("id:sidebar-outline").unwrap();
    app.settle();
    let titles = app.screen().texts().iter().filter(|t| **t == "Title").count();
    assert_eq!(titles, 2, "{:?}", app.screen().texts());
}

#[test]
fn table_keys_add_and_delete_rows_and_the_status_line_shows_the_markdown() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+home").unwrap();
    app.settle();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "--- Front matter")), "{:?}", app.screen().texts());
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+t").unwrap();
    app.settle();
    assert!(until(&mut app, Duration::from_secs(2), |a| shows(a, "| Table |")), "{:?}", app.screen().texts());
    app.press_key("ctrl+enter").unwrap();
    app.press_key("ctrl+enter").unwrap();
    app.press_key("ctrl+shift+backspace").unwrap();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    let rows = on_disk().lines().filter(|l| l.starts_with('|')).count();
    // A header, its rule, two rows from Insert Table, one added.
    assert_eq!(rows, 5, "{}", on_disk());
}

#[test]
fn f8_turns_focus_mode_on_and_off() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("f8").unwrap();
    app.settle();
    assert!(shows(&app, "Focus mode: the other blocks are dimmed (F8 again ends it)"), "{:?}", app.screen().texts());
    app.press_key("f8").unwrap();
    app.settle();
    assert!(shows(&app, "Focus mode is off"), "{:?}", app.screen().texts());
}

fn document_width(app: &Headless) -> f32 {
    app.screen().layout("id:document").unwrap().expect("the document shows").bounds.size.width.0
}

#[test]
fn the_text_column_gets_wider_and_narrower() {
    let mut app = start();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+alt+[").unwrap();
    app.settle();
    let narrow = document_width(&app);
    app.press_key("ctrl+alt+]").unwrap();
    app.settle();
    let wide = document_width(&app);
    assert_eq!(wide - narrow, 80.0, "{:?}", app.screen().texts());
    assert!(shows(&app, "Text column:"), "{:?}", app.screen().texts());
}

#[test]
fn the_agent_panel_text_gets_larger_and_smaller() {
    let mut app = start();
    app.press_key("ctrl+`").unwrap();
    app.settle();
    app.type_text("id:agent-terminal-1", "echo sized-$((1+1))\r").unwrap();
    app.wait_for_within("sized-2", Duration::from_secs(10)).unwrap();
    app.press_key("ctrl+alt+=").unwrap();
    app.settle();
    assert!(shows(&app, "Agent panel text: 14 points"), "{:?}", app.screen().texts());
    // Back to the default, so the next run starts as this one did.
    app.press_key("ctrl+alt+-").unwrap();
    app.settle();
    assert!(shows(&app, "Agent panel text: 13 points"), "{:?}", app.screen().texts());
    assert!(shows(&app, "sized-2"), "{:?}", app.screen().texts());
}

/// Runs the real `claude -p` once. Needs claude signed in, so it only runs
/// when asked: `cargo test --test app real_claude -- --ignored --nocapture`.
#[test]
#[ignore]
fn real_claude_rewrites_a_paragraph() {
    let dir = file().parent().unwrap().to_owned();
    let settings = dir.join("config/marknext/settings.json");
    let fake = std::fs::read_to_string(&settings).unwrap();
    std::fs::write(&settings, r#"{ "ai": { "use": "Claude Code" } }"#).unwrap();
    let mut app = start();
    std::fs::write(&settings, fake).unwrap();
    app.type_text("id:document", "").unwrap();
    app.press_key("ctrl+end").unwrap();
    app.press_key("ctrl+j").unwrap();
    app.wait_for("Tell the AI what to do with this text").unwrap();
    app.type_text("id:palette", "Translate this into French").unwrap();
    app.settle();
    app.press_key("enter").unwrap();
    let started = Instant::now();
    let mut seen = String::new();
    let done = until(&mut app, Duration::from_secs(180), |a| {
        let texts = a.screen().texts().join(" | ");
        if let Some(status) = a.screen().texts().iter().find(|t| t.contains("Writing") || t.contains("Done") || t.contains("Failed")) {
            if status.to_string() != seen {
                eprintln!("{:>6.1}s {status}", started.elapsed().as_secs_f32());
                seen = status.to_string();
            }
        }
        texts.contains("Done") || texts.contains("Failed")
    });
    eprintln!("screen: {:?}", app.screen().texts());
    assert!(done);
    app.press_key("enter").unwrap();
    app.settle();
    app.press_key("ctrl+s").unwrap();
    app.settle();
    eprintln!("on disk:\n{}", on_disk());
}
