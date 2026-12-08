# Keys

`mod` is Ctrl on Linux and Windows and Cmd on macOS. Every command is also in the palette (Ctrl+Shift+P), so a command
without a key is one search away.

## Anywhere

These work whether the document or the agent panel has the focus.

| Key | Command |
|---|---|
| mod+shift+p | Show all commands |
| ctrl+` | Toggle the agent panel |

## In the document

These work while the document (rich text or source) has the focus. In the agent panel the same keys go to the program
running there, so Ctrl+P, Ctrl+S or Ctrl+O reach the shell or the agent untouched.

| Key | Command |
|---|---|
| mod+n | New file |
| mod+o | Open file |
| mod+s | Save |
| mod+shift+s | Save as |
| mod+p | Open a recent file |
| mod+/ | Toggle source mode |
| mod+0 | Paragraph |
| mod+1 to mod+6 | Heading 1 to 6 |
| mod+b | Bold |
| mod+i | Italic |
| alt+shift+5 | Strikethrough |
| mod+shift+` | Inline code |
| mod+shift+k | Code block |
| mod+shift+q | Quote |
| mod+shift+] | Bullet list |
| mod+shift+[ | Ordered list |
| mod+shift+x | Task list |
| mod+t | Insert a table |

The editor's own keys (arrows, Home and End, undo and redo, Enter and Backspace in lists) work as usual.

## Changing keys

Put a `keymap.json` in the config folder (`~/.config/marknext/`, or `$XDG_CONFIG_HOME/marknext/`; the palette's "Open
Settings Folder" opens it). It holds a list of bindings read over the defaults when the app starts:

```json
[
  { "key": "ctrl+alt+s", "command": "file::SaveAs" },
  { "key": "mod+p", "command": "-file::QuickOpen" }
]
```

A binding gives a key to a command and takes that key from any command that had it. A command with a leading `-`
removes that key from it. Command names are the ids in `src/commands/mod.rs`, such as `file::Save`, `edit::Heading2`
and `view::ToggleAgentPanel`. A broken file or an unknown command is reported in the status line, and the defaults stay.
