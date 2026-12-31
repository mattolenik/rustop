# Source this on the first line of EVERY shell call that starts a window, clicks, takes a
# screenshot or talks to sway or D-Bus:   . file-explorer/dev/offscreen.sh   (by its full path)
# It points the shell at an off-screen sway with a home folder, a bus address and XDG folders of
# its own, and ends the shell if any of them would still be the live session's. It leaves the
# shell in the checkout's root.
here="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/../.." && pwd)" || exit 1
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
# One off-screen session a checkout, named after its folder, so two checkouts can test at once.
export STATUSBAR_HEADLESS_DIR="/run/user/$(id -u)/$(basename "$here")-test"
cd "$here/statusbar" || exit 1
scripts/headless start >/dev/null && eval "$(scripts/headless env)"
case "$SWAYSOCK" in "$STATUSBAR_HEADLESS_DIR"/*) ;; *) echo 'offscreen.sh: not the off-screen sway' >&2; exit 1 ;; esac
case "$XDG_RUNTIME_DIR" in "$STATUSBAR_HEADLESS_DIR"/*) ;; *) echo 'offscreen.sh: the live runtime folder' >&2; exit 1 ;; esac
case "$DBUS_SESSION_BUS_ADDRESS" in *"$STATUSBAR_HEADLESS_DIR"/*) ;; *) echo 'offscreen.sh: the live bus' >&2; exit 1 ;; esac
unset DISPLAY
# A home of its own: bookmarks, Trash, thumbnails, recent files and settings never touch the real ones.
# It is in memory (/run/user): put large test files on a disk and open that folder instead.
export HOME="$STATUSBAR_HEADLESS_DIR/home"
export XDG_STATE_HOME="$HOME/.local/state" XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share" XDG_CACHE_HOME="$HOME/.cache"
mkdir -p "$XDG_STATE_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME"
# No mounted volume is known here: their trashes would be the real ones, and Empty Trash empties every one it finds.
export FILE_EXPLORER_MOUNTS=/dev/null
# What would ask the live session's services for a window is not to be run from here.
zenity() { echo 'offscreen.sh: zenity is not to be run here' >&2; return 1; }
kdialog() { echo 'offscreen.sh: kdialog is not to be run here' >&2; return 1; }
xdg-open() { echo 'offscreen.sh: xdg-open is not to be run here' >&2; return 1; }
cd "$here" || exit 1
