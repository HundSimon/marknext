# Marknext

A minimal, native WYSIWYG Markdown editor written in Rust on [nsh](https://github.com/longbridge/nsh), with CLI AI agents beside the document.

Marknext combines Typora's distraction-free writing experience with VS Code's keyboard-first workflow and first-class interoperability with Git and command-line coding agents. There is no Electron, no embedded browser, and no JavaScript runtime — and Marknext holds no API keys and makes no network requests of its own.

```text
┌ sidebar (hidden)        ┬ title bar: file name, unsaved indicator ─────┬ agent panel (hidden) ┐
│ files / outline / posts │ centered document column (WYSIWYG or source) │ multi-tab native PTY │
├─────────────────────────┴──────────────────────────────────────────────┴──────────────────────┤
│ status bar: messages, live syntax hint, word count / reading time                             │
└───────────────────────────────────────────────────────────────────────────────────────────────┘
  In the document's place: settings, shortcuts
  Overlays: command palette, quick open, heading jump, search
```

By default, only the document is shown. The sidebar, agent panel, and search/find chrome appear on demand and remember their state across sessions.

---

## Features

### Distraction-Free WYSIWYG & Instant Source Mode
- **Clean writing surface** — Centered reading column (adjustable width from 480–2400 pt via `Ctrl+Alt+]` / `Ctrl+Alt+[`), app-drawn title bar with no toolbars, and light/dark/system appearance configurable live in Settings (`Ctrl+,`).
- **Instant Source Mode (`Ctrl+/`)** — Switch seamlessly between rich WYSIWYG editing and raw Markdown source without losing undo history or formatting.
- **Live syntax hints** — The status line displays the Markdown structure around the caret (for example, `> Quote · ## Heading 2 · **Bold**`) so the underlying syntax stays visible while writing formatted text.
- **Focus Mode (`F8`)** — Dims every top-level block except the one you are currently writing.

### Lossless, Diff-Friendly Markdown
- **Zero-byte round trips** — Opening and saving a file changes zero bytes. Editing rewrites only the top-level blocks you touched, keeping `git diff` and agent patches minimal.
- **Preserves your file's style** — Keeps untouched blank lines/gaps, UTF-8 BOM, `LF`/`CRLF` line endings, final newline presence, and original Markdown spelling (ATX vs. setext headings, bullet and list delimiters, emphasis markers, fence styles, reference links, and table alignment).
- **Non-destructive on rich extensions** — YAML/TOML front matter, TeX math, GFM footnotes, raw HTML, and link definitions survive editing untouched rather than being stripped or reformatted.

### Live Disk Reload & Three-Way Block Merge
Built for editing the same file alongside coding agents or external tools:
- **Atomic autosave** — Writes 1 second after edits via temp file + `fsync` + rename (preserving file permissions and following symlinks) so external tools always read a complete file.
- **In-place reload with flash & undo** — Watches the open file on disk (handling atomic renames and truncate-then-write tools). When the buffer is clean, only changed top-level blocks swap in place, briefly flash, preserve your cursor/scroll position, and undo in a single `Ctrl+Z`.
- **Automatic three-way block merge** — If you and an external tool edit different blocks simultaneously, Marknext merges both sets of changes automatically.
- **Safe conflict resolution** — If both sides modify the same block, Marknext never overwrites silently. A conflict bar lets you **Compare** both versions side-by-side, **Take the Version on Disk**, or **Keep My Version**.

### Built-In CLI Agent Panel
- **Native multi-tab PTY (`` Ctrl+` ``)** — Runs any CLI agent or shell in a resizable panel beside your document using a lightweight native PTY layer (POSIX PTY on Unix, ConPTY on Windows). The tab strip stays hidden until a second program opens, and terminal text size adjusts with `Ctrl+Alt+=` / `Ctrl+Alt+-` / `Ctrl+Alt+0`.
- **Tuned for modern agent TUIs** — Wraps the terminal emulator to handle synchronized output (mode 2026) for flicker-free redraws, OSC 10/11/12 theme color queries, DECRQM mode reports, XTVERSION, and bracketed paste tracking (mode 2004).
- **Zero-config agent profiles** — Finds **Claude Code**, **Codex**, **opencode**, **pi**, **Gemini CLI**, **GitHub Copilot**, **Cursor**, **Amp**, **Droid**, and your default shell on `PATH`, and lets you add or override profiles in `settings.json`.
- **A model and effort for each agent** — Set them in Settings, where `Tab` completes the models the agent lists and the command that will run shows as you type. Ask AI can use a different agent, model, or effort than the panel.
- **Send document context directly** — `Ctrl+Alt+R` saves the file and pastes an agent-native file+line reference (such as `@note.md#L12-14` for Claude Code) into the active prompt without pressing Enter; `Ctrl+Alt+S` sends the selected text or current block in a fenced excerpt with its line range.
- **Region-aware shortcuts** — Document shortcuts work while editing, while terminal keys (`Ctrl+P`, `Ctrl+S`, `Ctrl+R`, `Esc`) pass through untouched when the agent panel has focus.

### Ask AI in the Page (Bring Your Own CLI)
- **One line under your text (`Ctrl+J`)** — Opens right below the selected blocks, or the block at the cursor, and takes any request in your own words. `Enter` asks for a rewrite, `Alt+Enter` for something to go below; `↑` brings back the last request. On an empty line it writes something new there.
- **See it before it goes in** — The reply appears in place, in the page's own type, with the text it would replace dimmed. `Enter` puts it in as one undoable step, `Alt+Enter` puts it in the other way, and `Esc` discards it (or stops the command while it runs). If you edited the text in the meantime, the reply can only go below it.
- **Your own actions** — Requests you use often can be saved under a name in `settings.json` and run from the command palette.
- **No keys, no lock-in** — Automatically uses the first of those agents on `PATH` (`claude -p`, `codex exec`, `opencode run`, `pi -p`, …) or any custom command defined in `settings.json`.

### Rich Content & Export
- **Typeset TeX math blocks (`$$ … $$`)** — Render as typeset formulas; click a formula or move the caret into it to edit the source with a live preview underneath. Inline math and footnote references keep distinct styling.
- **Portable image assets** — Pasting, dropping, or inserting (`Ctrl+Shift+I`) an external image copies it into an `assets/` folder beside the document under a clean, collision-free name and links it with a relative path (or into the site's static/bundle image directory when writing inside a blog). Images already inside the document folder are linked in place. Dropping a Markdown file onto the window opens it.
- **Tables** — Insert tables (`Ctrl+T`), add/delete rows (`Ctrl+Enter` / `Ctrl+Shift+Backspace`), and manage columns and headers from the command palette.
- **Standalone HTML export** — Export the current document as a self-contained HTML file with adaptive light/dark styling, GFM tables, task lists, footnotes, and preserved relative image links.

### Blog Writing Mode
Automatically activates when opening a folder or file inside a supported static-site generator and stays out of the way for ordinary Markdown files.

| Generator | Detected by | New posts go in |
| --- | --- | --- |
| Hugo | `hugo.toml`/`.yaml`/`.yml`/`.json`, `config/_default/`, or an older `config.*` beside `content/` | `content/posts`, or an existing `content/post`, `blog` or `articles` |
| Hexo | `_config.yml` with `scaffolds/`, `source/_posts/`, or `hexo` in `package.json` | `source/_drafts`, then `source/_posts` once published |
| Jekyll | any other `_config.yml` | `_drafts`, then `_posts` once published |
| Zola | `config.toml` with `base_url`, beside `content/` | `content/blog`, `posts` or `post` if one exists, else `content` |
| Astro | `astro.config.*` | `src/content/blog`, or a similar existing folder |
| Eleventy | `.eleventy.js` or `eleventy.config.*` | `posts`, or an existing folder such as `src/posts` or `blog` |
| Docusaurus | `docusaurus.config.*` | `blog` |

In a blog you get:
- **Lossless front matter header** — Shows the front matter at the top of the page as a borderless title and compact metadata strip (Draft/Published status pill, short date, inline `#tags`, and a collapsible **Details** drawer for full date with one-click *Now*, slug, tags and categories with site-wide counts and Tab completion, description, any other keys, and *Edit as text*) in both YAML (`---`) and TOML (`+++`). Edits update only the changed lines, preserving comments, key order, and quoting style.
- **New Post (`Ctrl+Alt+N`) & Publish Post** — Creates posts following generator conventions (Hugo/Zola page bundles, Hugo archetypes, Hexo scaffolds, Hexo/Jekyll `_drafts`). Publishing flips `draft` off, updates the date, moves `_drafts` into posts when needed, and optionally runs a configured `blog.publish` command in the agent panel.
- **Cross-post linking (`[[` or `Ctrl+Alt+K`)** — Fuzzy-pick another post to insert generator-native links (`{{< ref ... >}}`, `@/blog/...`, `{% post_link ... %}`, `{% post_url ... %}`, or relative paths).
- **Shortcodes & summary dividers** — Preserves Hugo (`{{< >}}`, `{{% %}}`) and Liquid/Zola (`{% %}`, `{{ }}`) shortcodes verbatim without escaping; **Insert Shortcode (`Ctrl+Alt+T`)** discovers built-in, site, and theme shortcodes. **Summary Divider (`Ctrl+Alt+M`)** inserts the generator's excerpt marker (`<!--more-->`, `<!-- more -->`, `<!-- truncate -->`) rendered as a labeled rule.
- **Site-aware images, Posts sidebar & reading time** — Places images in page bundles or site image folders (and previews root-relative `/...` paths), adds a filterable **Posts** sidebar tab (title, `#tag`, `draft`), and shows word count and reading time in the status line (excluding front matter and shortcodes).

### Workspace & Keyboard-First Navigation
- **Command palette & jump modes** — Fuzzy-ranked command palette (`Ctrl+Shift+P`) with live individual keycap badges and navigation hints, a **Shortcuts** page (`Ctrl+Shift+/`) that groups every key by the keys you hold down and filters as you type, quick file switcher (`Ctrl+P`, recent files + workspace), heading jump (`Ctrl+Shift+O`), and workspace-wide search (`Ctrl+Shift+F`, powered by `rg` with a built-in Rust fallback). Shortcut keycaps and tooltips stay in sync with `keymap.json` and can be hidden in Settings (`shortcut_hints`).
- **Workspace sidebar (`Ctrl+Shift+L`)** — Switch between the Git-aware Markdown file tree (`Ctrl+Shift+E`, respecting `.gitignore`), a live document outline, and (in blogs) the filterable posts list.
- **Right-click menus** — Selected text, links, tables, images, files, folders, posts and agent tabs each have a short menu with the shortcuts beside the commands. Files are renamed in place in the sidebar (`F2`) and deleted to the system trash (`Delete`).
- **Find & Replace (`Ctrl+F` / `Ctrl+H`)** — Smart-case search with live match highlighting, match counts, and single-step undoable Replace All (`Ctrl+Alt+Enter`).
- **Search without switching input methods** — Every search finds Chinese by pinyin or its first letters (`beijing` or `bj` for 北京), Japanese by romaji, Korean by romanization or two-set keys, and accented words without their accents. Misspelled words are found when nothing else matches.
- **Draft recovery, session restore & single instance** — Untitled documents are continuously backed up as drafts; launching with no arguments restores your last workspace, file, cursor position, sidebar, column width, and agent text size. On Linux and Windows, opening another file with `marknext FILE` reuses the existing window.

---

## Installation & Usage

### Prerequisites
- **Rust 1.97+** (edition 2024)
- **Linux**: GTK 4.14+ (`libgtk-4-dev` on Debian/Ubuntu)
- **Windows**: Windows 10 version 1809+ (for ConPTY)

### Build from Source

```sh
cargo build --locked --release
./target/release/marknext [FILE | FOLDER]
```

### Linux Desktop Install

[`packaging/install.sh`](packaging/install.sh) builds a release binary and installs `marknext`, its desktop entry, and icon under `~/.local` (override with `PREFIX=...`):

```sh
packaging/install.sh             # build and install to ~/.local
packaging/install.sh --default   # also set Marknext as default for Markdown files
packaging/install.sh --remove    # uninstall
```

### In a Terminal or a Browser (Experimental)

The [`nsh` CLI](https://crates.io/crates/nsh-cli) runs Marknext on nsh's other backends. Install the version that matches the app's nsh with `cargo install nsh-cli --version =0.10.0 --locked`, then:

```sh
nsh run --target tui .                      # the editor drawn in this terminal
nsh package --target web -o /tmp/site .     # a static site to serve from any web server
```

The terminal build has everything the desktop one has except GTK-only parts such as the input-method handling. The browser build is the editor alone: a browser starts no programs and has no real filesystem, so the agent panel, Ask AI, and opening or saving files on disk do not work there.

See [`docs/INSTALL.md`](docs/INSTALL.md) for platform-specific notes on Linux, macOS, Windows, the terminal, and the browser.

---

## Essential Shortcuts

`mod` is `Ctrl` on Linux and Windows, and `Cmd` on macOS. On macOS, **Find and Replace** is `Cmd+Alt+F` and **Inline Code** is `Cmd+E` to avoid system shortcuts. Every command is also reachable from the palette (`mod+shift+p`).

| Shortcut | Action |
|---|---|
| `mod+shift+p` | Show all commands |
| `mod+shift+/` | Show Shortcuts, or go back |
| `mod+,` | Show Settings, or go back |
| `mod+p` | Go to file (recent + workspace) |
| `mod+shift+o` | Go to heading |
| `mod+shift+f` | Search in workspace Markdown files |
| `mod+f` / `mod+h` | Find / Find and replace (`Cmd+Alt+F` on macOS) |
| `mod+/` | Toggle source mode |
| `F8` | Toggle focus mode |
| `mod+shift+l` | Toggle sidebar (files / outline) |
| `mod+alt+]` / `mod+alt+[` | Wider / narrower text column |
| `` ctrl+` `` / `` ctrl+shift+` `` | Toggle agent panel / start a new agent tab |
| `mod+alt+=` / `mod+alt+-` / `mod+alt+0` | Larger / smaller / reset agent panel text |
| `mod+alt+r` / `mod+alt+s` | Send file+line reference / selection to active agent |
| `mod+j` | Ask AI about the selected text or current block |
| `mod+alt+n` / `[[` (`mod+alt+k`) | New post / link to another post (in a blog) |
| `mod+alt+t` / `mod+alt+m` | Insert shortcode / insert summary divider (in a blog) |
| `F6` / `Shift+F6` | Cycle focus between sidebar, document, and agent panel |

See [`docs/KEYS.md`](docs/KEYS.md) for the complete shortcut reference, formatting keys, table commands, and keymap details.

---

## Configuration

Press `mod+,` (or run **Settings…** from the command palette) to show Settings in the document's place, in the same text column, so you can watch the reading width and theme change as you set them. It also has the agent panel's text size, shortcut hints (`shortcut_hints`), the model and effort of each installed agent, the agent that answers Ask AI and, inside a blog, the site and its publish command. The page's title switches to Shortcuts, and `Esc` goes back to the document where you left it. The pages link to `settings.json` and `keymap.json`.

For deeper customization, Marknext reads optional configuration files from your config directory (also reachable via **Open Settings Folder** in the palette):

- **Linux / macOS**: `$XDG_CONFIG_HOME/marknext/` (defaults to `~/.config/marknext/`)
- **Windows**: `%APPDATA%\marknext\`

### `settings.json`

Configure appearance (`appearance`), agent panel profiles and their models (`agents`), inline AI runners or actions (`ai`), and blog publish commands (`blog.publish`):

```json
{
  "appearance": "system",
  "agents": [
    {
      "name": "aider",
      "command": ["aider", "--no-pretty"],
      "reference": "/add {file} "
    },
    { "name": "Codex", "model": "gpt-6-sol", "effort": "high" }
  ],
  "ai": {
    "use": "llm",
    "runners": [
      { "name": "llm", "command": ["llm", "-m", "gpt-4o"] }
    ],
    "actions": [
      {
        "name": "Make Formal",
        "instruction": "Rewrite the text in a formal tone.",
        "mode": "replace"
      }
    ]
  },
  "blog": {
    "publish": ["sh", "-c", "git add -A && git commit -m 'Publish {title}' && git push"]
  }
}
```

- Agent `reference` templates support `{file}` (relative to the workspace), `{path}` (absolute), `{start}`, and `{end}` (1-based line numbers).
- `model` and `effort` work for the agents Marknext knows, and for a `command` of your own that starts one of them (`["codex", "--full-auto"]`). Leave them out to use the agent's own default. Each agent has its own efforts; Settings lists them, and an unknown one is reported at startup.
- `ai` takes a `model` and an `effort` too, for the agent in `use`. Without them, Ask AI uses that agent's values from `agents`. A runner with any other command sets its model in the command, as `llm` does above.
- Inline AI runners substitute `{prompt}` into an argument if present, or otherwise write the prompt to `stdin`. Action `mode` is `"replace"` or `"below"`.
- Blog `publish` commands run in the agent panel from the site root and support `{title}`, `{file}`, and `{path}`.

### `keymap.json`

Override or unbind (prefix with `-`) any command ID from [`src/commands/mod.rs`](src/commands/mod.rs):

```json
[
  { "key": "ctrl+alt+s", "command": "file::SaveAs" },
  { "key": "mod+p", "command": "-file::QuickOpen" }
]
```

Set `MARKNEXT_LOG` (`error`, `warn`, `info`, `debug`, `trace`) to control diagnostic logging to `stderr`.

---

## Development

Marknext keeps a strict dependency budget: `default-features = false` on all `nsh-*` crates (omitting QuickJS, `wgpu`, updater, and network stacks), with in-house modules for lossless Markdown (`src/markdown/`), block diff/merge and atomic disk watching (`src/doc/`), static-site blog workflows (`src/blog/`), native PTY and agent-TUI terminal emulation (`src/term/`), agent profiles and inline AI actions (`src/agent/`), commands/keymaps (`src/commands/`), workspace indexing/search (`src/workspace/`), and fuzzy and pinyin matching (`src/matching/`).

```sh
cargo test --locked --lib     # fast unit tests
cargo test --locked           # full suite: unit + headless UI + hygiene guardrails
cargo build --locked --release
```

Contributors and coding agents should read [`AGENTS.md`](AGENTS.md) for build, dependency, testing, and documentation guidelines.

---

## License

Licensed under the [GNU General Public License v3.0 or later](LICENSE).
