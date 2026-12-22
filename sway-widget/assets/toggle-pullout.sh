#!/bin/sh
# Pull-out behaviour for a tiled pull-out widget on sway, run from yambar:
# - focused        -> close it
# - open elsewhere -> focus it (its current state is kept)
# - not running    -> open it as a new column at the right of the workspace
#                     (sway's for_window rule sizes it), passing "$@" through
#
# Usage: __NAME__-toggle [args for the app]   (replace __NAME__)
set -eu

APP_ID=me.olenik.__NAME__
BIN=${WIDGET_BIN:-"$HOME/.local/bin/__NAME__"}

state=$(swaymsg -t get_tree | jq -r --arg id "$APP_ID" '
  [.. | objects | select(.app_id? == $id)] | first | if . == null then "none"
  elif .focused then "focused" else "open" end')

case $state in
  focused) exec swaymsg -q "[app_id=$APP_ID] kill" ;;
  open) exec swaymsg -q "[app_id=$APP_ID] focus" ;;
esac

# Focus the last top-level column of the current workspace, so the new
# window is inserted after it, i.e. at the right edge.
last=$(swaymsg -t get_workspaces | jq -r '.[] | select(.focused) | .name' | {
  read -r ws
  swaymsg -t get_tree | jq -r --arg ws "$ws" '
    .. | objects | select(.type? == "workspace" and .name == $ws)
    | .nodes | last | .id // empty'
})
if [ -n "$last" ]; then
  swaymsg -q "[con_id=$last] focus"
fi
exec "$BIN" "$@"
