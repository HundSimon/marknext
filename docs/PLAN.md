# Marknext: a Typora-style Markdown editor on nsh, with CLI agents beside the document

## Context

You want a minimal WYSIWYG Markdown editor in the spirit of Typora, written in Rust on
[longbridge/nsh](https://github.com/longbridge/nsh). It should work entirely from the keyboard, open a command palette on
Ctrl+Shift+P, and get its AI from any CLI tool (Claude Code, Codex, a plain shell) running next to the document.
Dependencies come in only when truly needed. The project folder is empty and not yet a git repository.

nsh (Native Shell, v0.8.1, Apache-2.0) is a cross-platform native UI framework. On Linux it draws with GTK 4 and Pango
(this machine has GTK 4.24.2; nsh needs 4.14+). An nsh app written entirely in Rust runs with plain `cargo run` and
ships no JavaScript VM. Reading its source showed that `nsh-base` already has most of the hard parts:

| Need | nsh piece (paths in longbridge/nsh) |
|---|---|
| WYSIWYG editing | `RichEditor` (`crates/nsh-base/src/rich_editor/`): a Rust port of ProseMirror with Tiptap's extension layer. Schema, transactions, history, input rules (`# ` turns into a heading), tables, node views, decorations; long documents are virtualized past 300 top-level blocks |
| Terminal for CLI tools | `Terminal` (`crates/nsh-base/src/term/`): a VT emulator on `vte` plus a view. It runs no program; the app feeds it bytes (`TerminalApi::write_bytes`) and receives `Data` and `Resize` events |
| Command palette | `Command` (`crates/nsh-base/src/command.rs`): items with group, keywords and shortcut, virtualized rows, arrows/Enter/Escape. `filterable(false)` lets the app rank results itself |
| Shortcuts | `on_key_with` and `KeyOptions` (`crates/nsh-core/src/element/ambient.rs`); `OverFocused::Always` lets a key win over a focused editor or terminal. |
| Source mode | the code `Editor` (`crates/nsh-base/src/editor/`), which has a Markdown language config |
| The rest | `TextView` (streaming Markdown, TeX through RaTeX), `DiffView`, `ResizablePanelGroup`, `Tabs`, `Tree`, `Dialog`, `TitleBar`, `Toast`, file dialogs (`pick_paths`, `pick_save_path`), single instance, and `nsh_testing::Headless` for UI tests |

Two gaps need our own code.

1. Markdown fidelity. `RichEditor`'s `MarkdownFormat` parses with `markdown::ParseOptions::gfm()` only and reads any
   construct its schema lacks as plain text. YAML front matter (SKILL.md, Hugo, Jekyll), math, footnotes and raw HTML
   would be rewritten on the first save, and its prosemirror-markdown style writer reformats blocks nobody touched. An
   editor that works next to coding agents and git has to leave unedited bytes alone.
2. Processes. Nothing in the crates an app links spawns a pseudo-terminal or watches files.

So the codebase is mostly composition of nsh pieces, plus four modules we own: a lossless Markdown format, a PTY layer,
a file watcher with merging, and a command and keymap layer.

## How it fits together

One window, one process. nsh's engine thread owns the UI and all editor state. Blocking work (PTY reads, process
pipes, file I/O) runs on nsh's blocking pool through `blocking(..)`, awaited from `spawn(..)` tasks that write results
back on the engine thread. We add no runtime or channels of our own.

```
┌ title bar: file name, dirty dot ───────────────────────────────────────────────────────┐
│ sidebar (hidden)  │  document column: RichEditor, or the code Editor in source mode │ agent panel (hidden)
│ files / outline   │  centered, max ~760pt                                            │ Tabs of Terminals
└───────────────────┴──────────────────────────────────────────────────────────────────┴─────────────────────┘
  Dialog overlays: command palette, quick open, go to heading, AI action preview
```

By default only the document shows. Sidebar, agent panel and status line are toggled by keys and remembered.

### Lossless Markdown (`src/markdown/`)

Our own implementation of `DocFormat` (`crates/nsh-base/src/rich_editor/formats/mod.rs`: `parse`, `serialize`).

- Parse with the `markdown` crate nsh already compiles, with front matter, math (flow and text) and GFM footnotes
  turned on. Keep every top-level block's source range from the mdast positions.
- Schema: `starter::schema_spec()` plus `table_kit()`, extended with `frontMatter`, `mathBlock`, `mathInline`,
  `footnoteReference`, `footnoteDefinition`, `htmlBlock`, `htmlInline`, `linkDefinition` and a `rawBlock` fallback.
  Anything the schema cannot model becomes a raw atom holding its exact source, so no construct is lost.
- Style attributes recorded while parsing: bullet character, ordered delimiter, tight or loose, fence character and
  length, ATX or setext heading, emphasis marker, hard-break style, reference links (label and kind), table alignment.
  New nodes take defaults from settings.
- Save walks the current top-level blocks. A block that is the same `Node` we parsed (`Node::ptr_eq`, then structural
  `==`, which also catches undo) writes its original bytes, and the gap between two untouched neighbors is copied as it
  was. Only edited blocks are serialized, with minimal escaping. Line endings, BOM and the final newline are kept.
- Opening and saving a file changes no bytes, and an edit rewrites only the blocks you touched, so `git diff` and
  agent diffs stay small. Preserving single list items inside a changed list comes later.

### Files, autosave and external edits (`src/doc/`, `src/workspace/watch.rs`)

- Atomic save: temp file in the same directory, fsync, rename, permissions kept.
- Autosave is on by default (1 s after the last edit, and when the window loses focus), because agents read the file
  from disk.
- Watcher: poll `stat` (mtime, size, inode) every ~400 ms for open files. A change must hold for two polls before it is
  read, which covers writers that truncate and then write. Our own saves are recognized by content hash. Polling needs
  no dependency and keeps working when a tool replaces the file by rename, which an inotify watch on the file loses.
- Reload: parse the disk text, diff top-level blocks against the current document (a small Myers diff over block
  hashes) and replace only the changed blocks, as one undoable transaction. Cursor and scroll stay put; the changed
  blocks flash briefly through node decorations.
- With unsaved edits, merge three ways at block level against the last synced text. Disjoint changes merge on their
  own; overlapping ones show a banner with Keep mine, Take theirs and Compare (`DiffView`).

### Agent panel (`src/term/`, `src/agent/`)

- PTY layer, Unix first: `posix_openpt`, `grantpt`, `unlockpt`, `ptsname_r` and `ioctl(TIOCSWINSZ)` from our own
  `extern "C"` block (about ten symbols, per-OS constants). The child starts through `std::process::Command`, with
  `pre_exec` calling `setsid` and `TIOCSCTTY`. On Windows it is a pseudoconsole (ConPTY) with two pipes, declared the
  same way from `kernel32`.
- Bridge: a read loop on the blocking pool feeds `TerminalApi::write_bytes`; `TerminalEvent::Data` goes to the PTY;
  `TerminalEvent::Resize` sets the window size. An exited process shows its status and restarts on Enter. Closing the
  tab closes the master, which hangs up the session.
- Agent profiles in settings (`claude`, `codex`, `opencode`, `$SHELL`, or any command); the palette lists those found
  on `PATH`. Each starts in the workspace root with `TERM=xterm-256color`, `COLORTERM=truecolor`, `MARKNEXT_FILE` and
  `MARKNEXT_WORKSPACE` set.
- Context commands: send the selection, the file reference or the current section to the active agent as a bracketed
  paste, following a per-agent template such as `@{relfile}#L{start}-{end}` or a fenced quote. Line numbers come from
  the serialized text, which matches the file on disk thanks to autosave.

### Inline AI actions (`src/agent/actions.rs`)

Templates in settings run a CLI once, with pipes instead of a PTY: `["claude", "-p"]`, `["codex", "exec"]`, or any
command that reads a prompt and prints Markdown. The selection or section is substituted into the prompt, and stdout
streams into a `TextView` preview anchored at the selection. Enter applies it (replace, or insert below) as one
undoable step through our parser; Escape cancels and kills the process; a custom instruction can be typed in the
palette. The app stores no API keys and makes no network calls.

### Commands, keymap, palette and focus (`src/commands/`)

- A registry of commands named in nsh's action style (`file::Save`, `editor::ToggleBold`, `agent::SendSelection`),
  each with label, group, keywords, context and handler. The palette is built from it, so every command is reachable
  without remembering its shortcut.
- Default keys live in the registry, and the user's `keymap.json` (a list of `{ "key", "command" }`, a leading `-`
  unbinds) loads over them. nsh 0.8.1 has no keymap file format of its own, so this one is ours; `docs/KEYS.md`
  describes it. Every binding is installed with `on_key_with(.., KeyScope::App)` and `OverFocused::Always`. Global
  ones (palette, agent panel) are always installed; document ones only while the document has the focus, because a
  focused `RichEditor` claims every keystroke (milestone 0 finding). All other keys reach a focused terminal untouched
  (Ctrl+P, Ctrl+R and Esc stay the shell's), as in VS Code's integrated terminal.
- One `Command` dialog with modes: Ctrl+Shift+P for commands (`>`), Ctrl+P for files, `@` for headings. Our fuzzy
  ranker (subsequence scoring, about 100 lines) feeds `items` with `filterable(false)`; recent commands rank first;
  rows show `shortcut_label`.
- Default keys follow Typora for editing (Ctrl+1..6 headings, Ctrl+0 paragraph, Ctrl+B/I/U, Ctrl+K link, Ctrl+T table,
  Ctrl+Shift+K code block, Ctrl+Shift+M math block, Ctrl+/ source mode, F8 focus mode, F9 typewriter mode,
  Ctrl+Shift+L sidebar) and VS Code for the app (Ctrl+Shift+P, Ctrl+P, Ctrl+` agent panel, F6 and Shift+F6 to cycle
  sidebar, document and panel, Ctrl+, settings). Shift+F10 opens a block menu (turn into, duplicate, move, delete), the
  keyboard path to what a right-click would offer.

### Look

nsh's guides ask for an app `ui/` layer, and it stays small: theme tokens in `theme.json` (shadcn `cssVars`, light
and dark following the system), document typography tokens (font, h1 to h6 sizes, line height, column width), and the
few styled controls the chrome needs. `RichEditor` part classes style the document: headings, quotes, code, tables,
task checkboxes, links, selection and caret. The system title bar is hidden in favor of a slim `TitleBar` (file name,
dirty marker, window controls), and there is no toolbar. `docs/DESIGN.md` holds the motion inventory nsh's design
guide requires (panel slide, palette fade, reload flash).

### Settings (`src/settings/`)

`$XDG_CONFIG_HOME/marknext/settings.json` and `keymap.json`, reloaded when saved and opened from the palette in the
code `Editor`. Session state (last workspace and file, cursor, open panels) lives in `nsh_core::data_dir()`.

## Dependency budget

nsh is the one large dependency, and the Linux backend brings GTK, Pango, Cairo and tokio with it. We turn off the
default features of `nsh-base` and `nsh-platform-linux` and enable only `rich-editor`, `editor`, `term`, `highlight`,
`math` and `svg`. That leaves out QuickJS, wgpu and naga, rustls and ring, websocket, updater, sound and plot.
Resolved against crates.io, the graph shrinks from 575 crates to 339 (counted across all targets).

Direct dependencies, pinned exactly (`=0.8.1`) and upgraded on purpose between milestones:

| Crate | Why | New to the build? |
|---|---|---|
| `nsh-core`, `nsh-base`, `nsh-platform-linux` | the framework | no |
| `markdown` | our parser needs source positions and extension options | no, nsh-base uses it |
| `serde_json`, `serde` with derive | node attributes are `serde_json::Value`; settings and keymap files | no |
| `log` | nsh logs through it | no |
| `unicode-normalization` | the plain letters of accented ones, for searching | no, nsh-base's math uses it |
| `nsh-testing`, `nsh-engine` (dev only) | headless UI tests | test builds only |

Written in-house instead: the PTY layer (about 200 lines of FFI over symbols the C library already exports), file
watching by polling, a stderr logger (replacing the template's `env_logger`), argument parsing, XDG paths, fuzzy
matching, block diff and merge, and error types. `libc` is already in the graph through GTK; we use it directly only
if hand-written constants become a burden on new targets.

## Project layout

```
Cargo.toml       package nsh-app-marknext, [[bin]] marknext, pinned trimmed nsh, release profile (thin LTO, strip)
nsh.json         { "name": "Marknext", "rust": ".", "root": "App", "theme": "theme.json", "appearance": "system" }
theme.json
src/main.rs      args, logger, run_app on the platform backend (as in nsh's Rust template)
src/lib.rs       mod lines, #[native_module], the App root and nothing else (nsh convention)
src/shell.rs     window, title bar, panels, focus regions
src/ui/          theme tokens and styled wrappers over nsh-base
src/commands/    registry, default-{linux,macos,windows}.json, palette
src/matching/    fuzzy ranking, pinyin and other readings, misspellings
src/doc/         document lifecycle, save, autosave, reload, merge
src/markdown/    schema, parse, write, style attributes, source map
src/editor/      RichEditor wiring, node views, keymap plugin, source mode, focus and typewriter modes
src/term/        pty/{unix,windows}.rs, PTY-to-Terminal bridge, panel
src/agent/       profiles, context sending, inline actions
src/workspace/   folder, file tree, quick-open index, watcher
src/settings/    paths, settings, keymap loading, live reload
tests/app.rs     Headless UI tests (one test binary, nsh convention)
testdata/md/     round-trip corpus
docs/            PLAN.md (this plan), DESIGN.md, KEYS.md, spike notes
```

Markdown, merge, fuzzy, PTY and keymap code is plain Rust that needs no engine, so `cargo test` covers it directly.

## Milestones

Each one ends with something you can run.

0. Skeleton and spikes. `git init`; scaffold the Rust app by hand from nsh's template (the `nsh` CLI is not needed
   until packaging); a window opens on GTK; `RichEditor` opens a file given on the command line and Ctrl+S writes it
   (nsh's own format for now); `$SHELL`, `claude`, `codex` and `opencode` run in a `Terminal` through our PTY;
   Ctrl+Shift+P opens a palette while either the editor or the terminal has the focus, and Ctrl+P still reaches the
   shell. Measure clean and incremental build times, binary size, startup, memory, and typing latency in a
   5,000-line file. Exit: `docs/spike.md` with a go or no-go for each risk below.
1. Editor core. Lossless format with corpus tests; new, open, save, save as, recent files; autosave and atomic writes;
   theme, typography and title bar; command registry, palette and keymap with `keymap.json`; source mode; reload of
   external changes into a clean buffer.
2. Agent panel. Terminal tabs, agent profiles, process lifecycle, context sending, focus regions, the changed-block
   flash, undoable reloads, and three-way merge with `DiffView` for conflicts.
3. Inline AI actions. Templates, streaming preview, apply, cancel, custom instruction.
4. Workspace. Open folder, file tree and outline (`Tree`), quick open, go to heading, find and replace (decorations),
   workspace search through `rg`, single instance and open-with, session restore.
5. Rich content and polish. Math and footnotes as node views, images (pasted or dropped into an `assets/` folder with
   relative links), table commands, Typora-style syntax hints at the caret, focus and typewriter modes, HTML export, a
   `.desktop` file with MIME association, packaging.
6. macOS and Windows. PTY constants for macOS, ConPTY on Windows, platform keymaps, CI on all three.

After you approve, I start milestone 0 and stop at its exit with the spike report, since its results can change
milestones 1 and 2.

## Risks

| Risk | Mitigation |
|---|---|
| nsh is pre-1.0 and ships about weekly (0.3.0 on Oct 26, 0.8.1 on Dec 4), so APIs will move | exact pins; nsh calls kept inside `ui/`, `editor/` and `term/`; logic in plain Rust; each upgrade its own change |
| The built-in emulator lacks mouse reporting, synchronized output (mode 2026), focus events, OSC 8 links and OSC 52 clipboard, and agent TUIs redraw heavily | tested with real agents in milestone 0; if it falls short, our own `TerminalEmulator` on `vte` (already compiled) through `TerminalEmulatorFactory`, or fixes sent upstream |
| Lossless saving has subtle cases (nested containers, escaping) | byte-identical round trips over a corpus (CommonMark and GFM spec examples, real READMEs, front-matter files), plus edit-locality and re-parse stability tests |
| Key precedence between global bindings, the editor keymap and the terminal | verified in milestone 0 before the keymap layer depends on it |
| `RichEditor` on GTK (input methods, large files) | measured in milestone 0; long documents are already virtualized |

## Decisions I made (tell me which to change)

- Editing model: true WYSIWYG on `RichEditor`, with Ctrl+/ for source mode; lossless saving comes from our format.
- Autosave on by default, so agents always read current text.
- Agent panel on the right by default; bottom is a setting.
- Typora's editing keys and VS Code's app keys.
- One document per window, as in Typora; Ctrl+P switches files and Ctrl+Shift+N opens another window.
- Linux first; macOS and Windows in milestone 6.
- The name is `marknext`; the reverse-DNS app id is still open.

## Verification

- `cargo test`: the format corpus (byte-identical open and save, edit locality, re-parse stability), merge, fuzzy
  ranking, keymap loading, the PTY (spawn `sh -c 'stty size; tty'` and check the size and the controlling terminal),
  the watcher, and `Headless` UI tests (type and save, palette by key, panel toggling and focus, reload after the file
  is rewritten on disk).
- `cargo run -- testdata/md/sample.md`, edit one paragraph, save: `git diff` shows only that paragraph.
- Agent loop: start Claude Code in the panel, ask it to edit the open file, watch the changed blocks reload in place,
  then take the change back with Ctrl+Z.
- A keyboard-only run at each milestone: create, format, table, link, palette, region switching, agent, send
  selection, AI action, save, quit.
- Screenshots in light and dark for every visible change, as nsh's design guide asks.
