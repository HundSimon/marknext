//! The window's layout: the document, the agent panel beside it, the
//! command palette over both, and the app-wide keys.

use std::path::PathBuf;

use nsh_base::{
    CommandItem, Terminal, TerminalApi, command, dialog, h_resizable, resizable_panel,
    rich_editor::view::rich_editor, theme,
};
use nsh_core::{
    element::{KeyOptions, KeyScope},
    keymap::OverFocused,
    prelude::*,
};

use crate::{
    editor::Document,
    term::{pty::PtyCommand, session::terminal_session},
};

/// What the palette offers: (id, label, group, shortcut).
const COMMANDS: &[(&str, &str, &str, Option<&str>)] = &[
    ("file::Save", "Save", "File", Some("mod+s")),
    ("view::ToggleAgentPanel", "Toggle Agent Panel", "View", Some("ctrl+`")),
    ("view::FocusDocument", "Focus Document", "View", None),
    ("view::FocusAgentPanel", "Focus Agent Panel", "View", None),
    ("agent::StartShell", "Start Shell", "Agent", None),
    ("agent::StartClaude", "Start Claude Code", "Agent", None),
    ("agent::StartCodex", "Start Codex", "Agent", None),
    ("agent::StartOpencode", "Start opencode", "Agent", None),
];

fn shell_program() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned())
}

/// The command an agent id starts, in `cwd`.
fn agent_command(program: &str, cwd: Option<&PathBuf>) -> PtyCommand {
    let mut command = PtyCommand::new(program)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("MARKNEXT", "1");
    if let Some(cwd) = cwd {
        command = command.cwd(cwd);
    }
    command
}

/// The main window's content.
pub fn shell() -> impl IntoElement {
    let args = crate::startup::args();
    let document = match args.file.clone().map(Document::open) {
        Some(Ok(doc)) => doc,
        Some(Err(e)) => {
            log::error!("{e}");
            Document::from_markdown(None, "").expect("an empty document reads")
        }
        None => Document::from_markdown(None, "").expect("an empty document reads"),
    };
    let cwd = document
        .path
        .as_ref()
        .and_then(|p| p.canonicalize().ok())
        .and_then(|p| p.parent().map(PathBuf::from));
    let title = document
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".to_owned());

    let palette_open = signal(false);
    let panel_shown = signal(false);
    // The program the panel runs; a new one remakes the terminal.
    let agent = signal(shell_program());
    let status = signal(SharedString::from("Ready"));
    let terminal_ref = component_ref::<Terminal>();

    let session = document.session.clone();
    let focus_document = move || session.focus();
    let focus_terminal = {
        let terminal_ref = terminal_ref.clone();
        move || {
            if let Some(api) = terminal_ref.api::<TerminalApi>() {
                api.focus();
            }
        }
    };

    let run = {
        let document = document.clone();
        let focus_document = focus_document.clone();
        let focus_terminal = focus_terminal.clone();
        move |id: &str| {
            status.set(SharedString::from(format!("Ran {id}")));
            let start = |program: String| {
                agent.set(program);
                panel_shown.set(true);
            };
            match id {
                "file::Save" => match document.save() {
                    Ok(path) => status.set(format!("Saved {}", path.display()).into()),
                    Err(e) => status.set(e.into()),
                },
                "view::ToggleAgentPanel" => {
                    let shown = !panel_shown.get_untracked();
                    panel_shown.set(shown);
                    if shown {
                        focus_terminal();
                    } else {
                        focus_document();
                    }
                }
                "view::FocusDocument" => focus_document(),
                "view::FocusAgentPanel" => {
                    panel_shown.set(true);
                    focus_terminal();
                }
                "agent::StartShell" => start(shell_program()),
                "agent::StartClaude" => start("claude".into()),
                "agent::StartCodex" => start("codex".into()),
                "agent::StartOpencode" => start("opencode".into()),
                // Quick open lands in milestone 4; the spike records that
                // the key reached the app rather than a focused terminal.
                "file::QuickOpen" => {}
                _ => log::warn!("unknown command {id}"),
            }
        }
    };

    let global = KeyOptions {
        scope: KeyScope::App,
        over_focused: OverFocused::Always,
        ..KeyOptions::default()
    };
    on_key_with("mod+shift+p", global, move |_| palette_open.set(!palette_open.get_untracked()));
    {
        let run = run.clone();
        on_key_with("ctrl+`", global, move |_| run("view::ToggleAgentPanel"));
    }
    // A focused RichEditor claims every keystroke, so the document's keys
    // must come over it. They are bound only while it has the focus, which
    // leaves them to the program when a terminal has it.
    let editor_focused = signal(false);
    let document_keys = {
        let run = run.clone();
        move || {
            for (keys, id) in [("mod+s", "file::Save"), ("mod+p", "file::QuickOpen")] {
                let run = run.clone();
                on_key_with(keys, global, move |_| run(id));
            }
            view()
        }
    };

    let items: Vec<CommandItem> = COMMANDS
        .iter()
        .map(|&(id, label, group, shortcut)| {
            let item = CommandItem::new(id, label).group(group);
            match shortcut {
                Some(keys) => item.shortcut(keys),
                None => item,
            }
        })
        .collect();

    let editor = rich_editor()
        .editor(document.session.clone())
        .test_id("document")
        .on_focus(move || editor_focused.set(true))
        .on_blur(move || editor_focused.set(false))
        .flex_1()
        .min_w(px(0.0));

    let panel = move || {
        let terminal_ref = terminal_ref.clone();
        let cwd = cwd.clone();
        view().flex_1().child(dynamic(move || {
            let program = agent.get();
            let command = agent_command(&program, cwd.as_ref());
            untracked(|| {
                terminal_session(command, terminal_ref.clone(), move |code| {
                    log::info!("agent exited: {code:?}");
                })
                .into_element()
            })
        }))
    };

    let palette = {
        let run = run.clone();
        move || {
            let run = run.clone();
            dialog()
                .on_cancel(move || palette_open.set(false))
                .child(
                    view().flex_1().items_center().pt(px(80.0)).child(
                        command()
                            .items(items.clone())
                            .placeholder("Type a command")
                            .accessibility_label("Commands")
                            .auto_focus(true)
                            .test_id("palette")
                            .on_select(move |id: &SharedString| {
                                palette_open.set(false);
                                run(id);
                            })
                            .on_cancel(move || palette_open.set(false))
                            .w(px(520.0))
                            .rounded(move || theme().radius)
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().popover)
                            .search_class("h-10 px-3 text-sm text-foreground")
                            .list_class("max-h-80 p-1")
                            .group_class("px-2 py-1 text-xs text-muted-foreground")
                            .item_class("h-8 px-2 justify-center rounded-md focus:bg-accent"),
                    ),
                )
        }
    };

    view()
        .flex_1()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            view()
                .h(px(32.0))
                .flex_row()
                .items_center()
                .justify_center()
                .window_drag(true)
                .child(text(title).text_sm().text_color(move || theme().muted_foreground)),
        )
        .child(
            h_resizable()
                .flex_1()
                .child(
                    resizable_panel().child(
                        view()
                            .flex_1()
                            .items_center()
                            .child(view().flex_1().w_full().max_w(px(760.0)).px_6().child(editor)),
                    ),
                )
                .child(
                    resizable_panel()
                        .size(px(460.0))
                        .min_size(px(240.0))
                        .visible(panel_shown)
                        .child(panel()),
                ),
        )
        .child(
            text(status)
                .test_id("status")
                .text_xs()
                .px_3()
                .py_1()
                .text_color(move || theme().muted_foreground),
        )
        .child(when(editor_focused, document_keys))
        .child(when(palette_open, palette))
}
