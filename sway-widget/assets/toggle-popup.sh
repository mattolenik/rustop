#!/bin/sh
# Toggle a floating popup widget: close it if open, else launch it.
# Run from a yambar on-click and/or a sway bindsym. Replace __NAME__.
set -eu

APP_ID=me.olenik.__NAME__

if swaymsg -t get_tree | jq -e --arg id "$APP_ID" '[.. | objects | select(.app_id? == $id)] | length > 0' >/dev/null; then
  exec swaymsg -q "[app_id=$APP_ID] kill"
fi
exec "${WIDGET_BIN:-$HOME/.local/bin/__NAME__}"
