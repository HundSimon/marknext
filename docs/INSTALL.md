# Installing

Marknext builds with Cargo (Rust 1.97 or newer) on Linux, macOS and Windows:

```sh
cargo build --release
```

The program is `target/release/marknext` (`marknext.exe` on Windows). It takes a file or a folder to open.

## Linux

Marknext needs GTK 4.14 or newer (on Debian and Ubuntu, `libgtk-4-dev` to build). To install it for your user:

```sh
packaging/install.sh
```

This builds a release, puts `marknext` in `~/.local/bin`, and adds a desktop entry and icon, so Marknext shows among
the applications and under "Open With" for Markdown files. `packaging/install.sh --default` also makes it the default
application for Markdown, and `packaging/install.sh --remove` takes everything away again. Set `PREFIX` to install
somewhere other than `~/.local`.

Marknext runs once per user: opening another file, from a file manager or with `marknext notes.md`, opens it in the
window that is already there. With no file it opens the last workspace and file.

To type Chinese, Japanese or Korean with fcitx5 on Plasma Wayland, choose Fcitx 5 under Virtual Keyboard in System
Settings. Marknext then reaches fcitx5 through KWin, even with `GTK_IM_MODULE=fcitx` set, and fcitx5 draws the candidate
window itself. Otherwise `GTK_IM_MODULE=fcitx` uses fcitx5's GTK module, whose candidate window can show thin lines at
fractional display scales.

## macOS

Run the program from `target/release`, or put it somewhere on your `PATH`. There is no app bundle yet, so Marknext is
not in Launchpad or under "Open With", and each `marknext FILE` starts a window of its own. The PTY code uses the
macOS constants from the SDK headers; it has been type-checked but not yet run on a Mac.

## Windows

The agent panel needs Windows 10 version 1809 or later, which brought the pseudoconsole (ConPTY). The shell tab starts
PowerShell (`pwsh` when installed). Agents installed with npm, such as `claude.cmd`, are found on `PATH` and run
through `cmd.exe`. Search in files finds text as typed with `rg` when it is on `PATH`, and reads the files itself otherwise, as on every system.

The config folder is `%APPDATA%\marknext` (or `$XDG_CONFIG_HOME\marknext` when that is set). As on Linux, a second
`marknext FILE` hands the file to the window that is already open. There is no installer yet. Like the macOS build,
this one has been type-checked from Linux but not yet run on Windows; the CI workflow builds and tests both.
