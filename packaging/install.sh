#!/bin/sh
# Installs Marknext for the current user: the program in ~/.local/bin, and a
# desktop entry and icon so it shows among the applications and in "Open
# With" for Markdown files.
#
#   packaging/install.sh             build (release) and install
#   packaging/install.sh --default   also make it the default for Markdown
#   packaging/install.sh --remove    take it away again
#
# PREFIX (default ~/.local) changes where it goes; MARKNEXT_BIN installs a
# program already built instead of building one.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
id=dev.marknext.Marknext
bin="$prefix/bin/marknext"
desktop="$prefix/share/applications/$id.desktop"
icon="$prefix/share/icons/hicolor/scalable/apps/$id.svg"

refresh() {
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$prefix/share/applications" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" || true
}

case "${1:-}" in
--remove)
    rm -f "$bin" "$desktop" "$icon"
    refresh
    echo "Removed Marknext from $prefix"
    exit 0
    ;;
--default | "") ;;
*)
    echo "usage: $0 [--default | --remove]" >&2
    exit 2
    ;;
esac

if [ -z "${MARKNEXT_BIN:-}" ]; then
    (cd "$here/.." && cargo build --release --locked)
    MARKNEXT_BIN="$here/../target/release/marknext"
fi

install -Dm755 "$MARKNEXT_BIN" "$bin"
install -Dm644 "$here/$id.desktop" "$desktop"
install -Dm644 "$here/$id.svg" "$icon"
refresh

if [ "${1:-}" = "--default" ]; then
    xdg-mime default "$id.desktop" text/markdown text/x-markdown
    echo "Marknext opens Markdown files now"
fi
echo "Installed Marknext in $prefix (run marknext, or find it among the applications)"
case ":$PATH:" in
*":$prefix/bin:"*) ;;
*) echo "Note: $prefix/bin is not on PATH" ;;
esac
