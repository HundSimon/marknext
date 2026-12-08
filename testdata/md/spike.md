# Milestone 0 spike report

Measured on 2026-12-08 on Linux 7.3 (CachyOS), KDE Plasma on Wayland, GTK 4.24.2, 32 threads, rustc 1.102 nightly,
nsh 0.8.1 with the trimmed feature set in `Cargo.toml`.

## What runs

- The app opens a GTK window, shows the file named on the command line in `RichEditor`, and Ctrl+S writes it back
  (with nsh's `MarkdownFormat` for now).
- Ctrl+Shift+P opens the command palette from the document and from a focused terminal. Ctrl+` toggles the agent
  panel.
- The agent panel runs `$SHELL` (or Claude Code, Codex, opencode from the palette) on our own PTY layer, about 330
  lines of FFI with no new crate.
- `cargo test` covers the PTY (size, controlling terminal, input, resize, cwd) and five headless UI tests: palette by
  key, Ctrl+P from the document, Ctrl+P staying with a focused shell, type and save, and a shell command echoing
  through the PTY.
- Two manual tests, run with `--ignored --nocapture`: `agents_spike` starts the installed agents in the built-in
  emulator, and `perf_spike` times a 6,000-line document.

## Numbers

| Measure | Result |
|---|---|
| Clean debug build | 93 s |
| Incremental debug build (one app file touched) | 6.5 s |
| Clean release build (thin LTO) | 107 s |
| Release binary, stripped | 25.3 MB |
| Window CPU time, first 4 s | 0.59 s empty, 0.48 s with a 6,000-line file |
| Resident memory, window open | 185 MB empty, 203 MB with a 6,000-line file |
| Parse 6,000 lines (82 KB) into an editor session | 40 ms |
| Serialize the same document | 1.7 ms |
| Headless start to first screen, 6,000-line file | 100 ms |
| Keystroke to settled frame, headless, near the top | median 1.2 ms, worst 25 ms of 50 |
| Keystroke to settled frame, headless, at the end | median 1.8 ms, worst 2.9 ms of 50 |

The keystroke numbers come from nsh's headless engine and leave out GTK drawing, so they are a floor. I could not watch
the real window from this session, so startup is given as CPU time instead of time to first paint, and typing in the
real window still needs a check by hand. Most of the memory is GTK, GL and fonts; the larger file adds about 18 MB.

## Risks

| Risk | Verdict | Finding |
|---|---|---|
| nsh churn | go | 0.8.1 built with no extra system packages. Three API surprises came up (no `press_char`, `run_for` needs a manual clock, `nsh_base::term` is private), each fixed in minutes. Exact pins stay. |
| Key precedence | go | A focused `RichEditor` claims every keystroke, so app keys with the default `OverFocused::Never` never fire over it. Document keys are now bound with `OverFocused::Always` only while the editor has the focus. That gives the VS Code behavior: Ctrl+P and Ctrl+S reach the app from the document and stay with the shell in the terminal, and Ctrl+Shift+P works everywhere. The keymap layer in milestone 1 follows the same pattern per focus region. |
| `RichEditor` on GTK, large files | go | Parsing, serializing and typing in a 6,000-line file are far below a frame, and memory grows modestly. Input methods are untested. |
| Lossless saving | go, work as planned | nsh's own format already changes the sample on a plain open and save (82,390 bytes in, 82,389 out), which confirms that milestone 1 needs our own format. |
| Terminal emulation for agent TUIs | go with a known gap | All three agents start and draw readable screens. They also ask for features the emulator lacks: mouse reporting (codex, opencode), synchronized output 2026, focus events 1004, kitty keyboard flags, OSC 10/11 color queries, OSC 8 links, DECRQM and XTGETTCAP. Each degrades quietly, so the agents stay usable from the keyboard, but there is no mouse and no kitty key encoding. |
| File dialogs | not tested | `xdg-desktop-portal` with the GTK and KDE backends runs here. `pick_paths` gets its first use in milestone 1. |

## What changes in the plan

- Milestones 1 and 2 stay as planned.
- The per-agent feature list above becomes the checklist for the terminal work in milestone 2. The first choice is to
  add mouse reporting, focus events, mode 2026 and color query replies through our own `TerminalEmulator` on `vte`;
  sending them upstream to nsh is the alternative.
- The keymap layer binds per focus region from the start, as described under key precedence.
- Typing latency in the real window and input methods go on the keyboard-only checklist for milestone 1.
