# Woodhouse launcher features, round 2: design

Date: 2026-12-10. Matt asked for features chosen from research on other launchers, then
said: plan it, use agents for review, drive it to completion without asking, test on the
headless sway.

## Research basis

A deep-research run (Alfred, Raycast, Spotlight, LaunchBar, Ulauncher, Albert, rofi, wofi,
fuzzel, KRunner, Walker, Anyrun, Vicinae; 24 sources, adversarially verified) found:

- The Wayland-native competitors (Walker, Vicinae) ship clipboard history, file search,
  emoji/symbols, snippets, calculator, web search, a runner and windows as built-ins, each
  reachable by a one-character prefix (Walker: `:` clipboard, `/` files, `.` symbols,
  `=` calc). Woodhouse has calc, web, runner and windows; it lacks the rest.
- Clipboard history is the best-specified and most clearly worthwhile addition: text and
  images, pinning, a retention limit, and privacy by default (never record password
  managers' copies; on Linux the hint is the `x-kde-passwordManagerHint` MIME type, which
  KeePassXC sets).
- Ranking: Firefox's frecency (use count with a 30-day half-life) plus "adaptive history"
  (typed text → what was picked, `use = use*0.9 + 1`, decayed by 0.975 a day, forgotten after
  ~90 days unused, ranked above other matches) is the documented model to copy.
- Complaints that survived verification: memory growth in resident launchers (cap every
  cache), and Wayland hotkey trouble (not ours: sway owns the keys).
- The cheap extension route is a dmenu mode (stdin items, selection on stdout), not a JS
  plugin runtime.
- Verified usage numbers do not exist; the priorities come from what competitors ship.

## What we build

1. **System commands** in normal search: Lock, Log out, Suspend, Hibernate, Reboot, Power
   off, Reload sway. Same argv as `~/widgets/power-button` (`swaylock -f -c 000000`,
   `swaymsg exit`, `systemctl suspend|hibernate|reboot|poweroff`, `swaymsg reload`). Matched
   by name and aliases (shutdown, restart, sleep, logout…). Log out, Reboot and Power off
   need a second Enter ("Enter again to power off"); any key or edit disarms.
2. **Copying through Wayland**: one way to set the clipboard, an `ext-data-control-v1`
   source owned by the daemon (sway 1.12 offers it), used by the calculator, emoji,
   snippets, file paths and clipboard history. Replaces `wl-copy` argv (which also limits a
   copy to 128 KiB).
3. **Clipboard history**, prefix `;`, also `woodhouse clipboard` (sway `$mod+Shift+v`).
   Records the regular selection (not primary): UTF-8 text up to 1 MiB and `image/png` up to
   16 MiB; skips offers carrying `x-kde-passwordManagerHint`; de-duplicates (a repeat moves
   to the top). Kept on disk 0600 under `$XDG_STATE_HOME/woodhouse/clipboard/`, pruned to
   `clipboard_max_items` (default 200) and `clipboard_days` (default 30); pinned entries are
   never pruned. `clipboard_max_items = 0` turns recording off. Pins first, then newest.
   Enter copies the entry back; Ctrl+S pins/unpins; Ctrl+D deletes. The right pane shows
   the text (wrapped) or the image.
4. **Emoji**, prefix `:` (Slack/GitHub habit): name and shortcode search over the `emojis`
   crate's table (Unicode 15+, no network). Bare `:` lists recently used ones first. Enter
   copies. Drawn with egui's built-in monochrome emoji font; the copy is the real emoji.
5. **Files**:
   - **Path browsing**, query starting `/` or `~`: entries of the typed directory matching
     the last segment (fuzzy), directories first, hidden ones only when the segment starts
     with `.`. Tab completes the selected directory into the query.
   - **Find**, prefix `'` (Alfred's): `plocate` basename search, home first, then shorter
     paths, 50 at most, paths under hidden directories dropped unless the query has a `.`.
   - Enter opens with `xdg-open`; Shift+Enter opens the containing folder; Ctrl+Enter
     copies the path. Directory reads and plocate run on a worker thread, never the UI's.
6. **Ranking**: frecency replaces raw counts; adaptive history maps typed text to the row
   picked and ranks those first among matching apps.
7. **Snippets**: a `[snippets]` section in `woodhouse.ini` (`name = text`, `\n` escapes).
   Matching snippets appear in normal search after windows; Enter copies the text.
8. **dmenu mode**: `woodhouse dmenu [-p PROMPT]` reads lines from stdin, shows them in the
   launcher (fuzzy filter), prints the chosen line (Ctrl+Enter: the typed text) and exits
   0; Esc or closing prints nothing and exits 1.
9. **Discoverability**: on an empty query the right pane's foot lists the prefixes; for a
   selected row it lists that row's keys.

## Not built (and why)

- JS/Raycast-extension runtime, AI, store: cost and bloat are the genre's complaints.
- Text expansion (typing a keyword anywhere expands it): needs global input capture.
- Auto-paste into the previous window: Ctrl+V vs Ctrl+Shift+V differs per app; copy only.
- Browser tabs/bookmarks: needs SQLite and Firefox's locked profile; revisit later.
- Package install, Bluetooth, audio switching: Matt has widgets for these.
- Skin-tone selection for emoji; clipboard type filter; keeping the clipboard alive after
  the source app quits.
</content>
</invoke>
