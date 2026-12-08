# Installing

Marknext builds with Cargo and runs on Linux with GTK 4.14 or newer. To install it for your user:

```sh
packaging/install.sh
```

This builds a release, puts `marknext` in `~/.local/bin`, and adds a desktop entry and icon, so Marknext shows among
the applications and under "Open With" for Markdown files. `packaging/install.sh --default` also makes it the default
application for Markdown, and `packaging/install.sh --remove` takes everything away again. Set `PREFIX` to install
somewhere other than `~/.local`.

Marknext runs once per user: opening another file, from a file manager or with `marknext notes.md`, opens it in the
window that is already there. With no file it opens the last workspace and file.
