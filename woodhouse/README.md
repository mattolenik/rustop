# Woodhouse

A resident launcher and Alt+Tab window switcher for sway (swayfx), written in Rust with
egui on a Wayland layer-shell overlay. Sway starts one daemon per session; it appears
instantly, covers fullscreen windows, and shows live window thumbnails.

Design: [docs/superpowers/specs/2026-12-08-woodhouse-design.md](docs/superpowers/specs/2026-12-08-woodhouse-design.md)

## Commands

| Command | What it does |
|---|---|
| `woodhouse daemon` | The resident process (run by sway; a second copy on the same compositor exits 0) |
| `woodhouse apps` | Show the launcher; toggles it closed if already showing |
| `woodhouse windows` | Show the switcher, or step to the next window if showing |
| `woodhouse windows --prev` | Same, stepping backwards |
| `woodhouse clipboard` | Show the clipboard history (the launcher with `;` typed); sway binds it to Super+Shift+V |

Clients talk to their compositor's daemon over `$XDG_RUNTIME_DIR/woodhouse-$WAYLAND_DISPLAY.sock`;
if it is not running they ask sway to start `woodhouse daemon` (or start it directly if that fails) and retry.

## Features

### Launcher

Super+Space, Super+D or the bar's Apps button opens it. An empty search lists the apps
you opened most recently (`recent_items_count`, see [Configuration](#configuration)),
a faint line, then every other app by how often you open it. The pane on the right
shows the selected app's icon and description, and at its foot the prefixes below (on an
empty search) or the selected row's keys. Hover selects a row, a click opens it, and the
wheel scrolls the list. When there are more rows than fit, a scroll bar at the list's right
edge shows where you are in it.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/launcher-dark.png"><img alt="The launcher on an empty search: five recent apps above a divider, then the rest, and the prefixes" src="docs/screenshots/launcher-light.png"></picture>

The launcher and the switcher always have the accent edge above the card: its shape in the theme's
accent, 3 px higher. Their corners (8 px until something is saved) and shadow are as saved on the
Windows page of [system-settings](../README.md#system-settings), with no shadow while **Shadows** is
switched off there.

| Typed first | Lists |
|---|---|
| `=` | [The calculator](#calculator) only |
| `:` | [Emoji](#emoji) |
| `;` | [The clipboard history](#clipboard-history) |
| `~` or `/` | [Files in a folder](#files) |
| `'` | [Files found by name](#files) |

### Search

Typing fuzzy-searches installed apps, running windows (by title), [snippets](#snippets) and
[session commands](#session-commands) (these two from the second letter), then lists up to five
commands on `$PATH` that start with the text, and ends with a row that searches the web with
DuckDuckGo in Firefox. A command typed with arguments gets a "Run …" row. Matched letters are highlighted. `!w`, `!aw`,
`!yt` and other DuckDuckGo bangs work in the web row.

Among equally good matches, apps you open often come first, and that fades: a use counts half as much after 30
days. Woodhouse also learns what you type for what: once you have picked an app twice
after typing the start of a word (`fi` → Files), that app leads whenever you type it again;
the habit fades over a few weeks if you stop.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/search-dark.png"><img alt="Searching &quot;nvim&quot;: the Neovim app, other apps that match, three open nvim windows, the nvim command and a web search" src="docs/screenshots/search-light.png"></picture>

### Running apps and windows

Enter on an app that is already running focuses it, bringing it out of the scratchpad
if it was hidden; Shift+Enter opens a second instance. A running window's row shows its
workspace, and the right pane a live thumbnail of it.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/window-dark.png"><img alt="The &quot;nvim calc.rs&quot; window selected, with a live thumbnail of it" src="docs/screenshots/window-light.png"></picture>

### Calculator

Maths shows its result as the first row, evaluated by [numbat](https://numbat.dev/):
arithmetic (`3*3+2`), functions (`sqrt(2)*pi`, `sin(30°)`) and units with conversions
(`5 km/h -> mph`, `100 °F to °C`, `30 min + 2 h`). Enter copies the result to the
clipboard; the row below searches the web for the text instead.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/calc-dark.png"><img alt="5 km/h -&gt; mph: the result 3.10685596119 mph, then a web-search row" src="docs/screenshots/calc-light.png"></picture>

Text needs an operator, a call or a conversion to count, so `42`, `e` or an app name
search as usual. A leading `=` always calculates (`=e`, `=5 km`) and lists nothing else.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/equals-dark.png"><img alt="=sqrt(2)*pi: only the result row" src="docs/screenshots/equals-light.png"></picture>

Currencies (`10 USD -> EUR`) use the European Central Bank's daily rates (29
currencies), downloaded in the background when the daemon starts and retried every
minute until it works. Until they arrive, currency text searches the web.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/currency-dark.png"><img alt="10 USD -&gt; EUR: the result in euros, then a web-search row" src="docs/screenshots/currency-light.png"></picture>

### Clipboard history

Woodhouse keeps what you copy: text (up to 1 MiB) and PNG images (up to 16 MiB), newest
first, with pinned entries at the top. `;` (or `woodhouse clipboard`, Super+Shift+V) lists
it; words after the `;` filter it by each text's first 200 characters (images never match). Enter copies an entry back, Ctrl+S pins or unpins it,
Ctrl+D deletes it. The right pane shows the image, or the text's first 16 lines (only its
first 200 characters when it is over 64 KiB). Copying something
again moves it to the top.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/clipboard-dark.png"><img alt="The clipboard history: a pinned note at the top, then four entries; the note shown whole on the right" src="docs/screenshots/clipboard-light.png"></picture>

Entries are kept for `clipboard_days` (30) up to `clipboard_max_items` (200); pinned ones
stay. They live in `$XDG_STATE_HOME/woodhouse/clipboard/` (files 0600, folder 0700).
Copies that a password manager marks as secret (`x-kde-passwordManagerHint`, as KeePassXC
and `wl-copy --sensitive` do) are never read or stored; managers that do not mark them
(Bitwarden, browsers) are recorded like anything else, so set `clipboard_max_items = 0`
if that matters to you. Only the regular clipboard is kept, not the
middle-click (primary) selection.

### Emoji

`:` then a name or a GitHub shortcode (`:tada`, `:thumbs`, `:red heart`) lists emoji; Enter
copies one. A bare `:` lists the ones you use first. They are drawn in one colour here;
the copy is the real emoji. Ones egui cannot draw (very new ones, families and other joined
sequences) show a smiley but copy fine.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/emoji-dark.png"><img alt=":heart lists red heart, heart suit, smiling face with heart-eyes and more, with their shortcodes" src="docs/screenshots/emoji-light.png"></picture>

### Files

`~/…` or `/…` lists that folder, the last part filtering it (folders first; hidden ones
only once you type a dot). Tab goes into the selected folder. `'` then words finds files
by name: in your home folder with `fd` (it skips git-ignored files, and hidden ones unless the search has
a dot), elsewhere with plocate's database; at most 50 are listed. Enter opens with the default app,
Shift+Enter opens the containing folder, Alt+Enter copies the path, and Ctrl+Enter runs
the typed text as a command.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/files-dark.png"><img alt="~/ lists Documents, Downloads, Music and the other folders, then files" src="docs/screenshots/files-light.png"></picture>

### Session commands

Lock, Log out, Suspend, Hibernate (when the system supports it), Reboot, Power off and
Reload sway appear when you type their names (or `shutdown`, `restart`, `sleep`, `logout`…).
Log out, Reboot and Power off need a second Enter; any other key cancels.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/system-dark.png"><img alt="reboot: the Reboot row, with &quot;Enter twice to confirm&quot; under the empty preview" src="docs/screenshots/system-light.png"></picture>

### Snippets

Text you paste often goes in the `[snippets]` section of
[woodhouse.ini](#configuration), one `name = text` per line (`\n` starts a new line).
Typing a snippet's name lists it (an exact name comes first); Enter copies the text.

```ini
[snippets]
sig = Matt\nSent from my desk
shrug = ¯\_(ツ)_/¯
```

### Search history

Up on an empty search lists past searches, most recent first; Up and Down step through
them, Enter puts one back in the search box, and Esc returns to the search.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/history-dark.png"><img alt="Up on an empty search: five past searches" src="docs/screenshots/history-light.png"></picture>

### Window switcher

Alt+Tab (Alt+Shift+Tab backwards) shows every window as a live thumbnail, most recently
used first and minimized ones last. Hold Alt and press Tab to step; release Alt to
switch. A quick Alt+Tab goes straight to the previous window. When the selected window
is on screen, it stays undimmed behind the switcher and gets an outline in the accent colour.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/switcher-dark.png"><img alt="The window switcher with four window thumbnails, the second selected" src="docs/screenshots/switcher-light.png"></picture>

## Keys

Launcher:

| Key | What it does |
|---|---|
| Enter | Launch the app (or focus it if running), switch to the window, run the command, search the web, open the file, or copy the calculator result, emoji, snippet or clipboard entry |
| Shift+Enter | Open a second instance of a running app; open a file's folder |
| Ctrl+Enter | Run the typed text as a shell command (not in the clipboard and emoji lists) |
| Alt+Enter | Copy a file's path |
| Tab | Go into the selected folder; elsewhere the same as Down |
| Ctrl+S / Ctrl+D | Pin or unpin / delete a clipboard entry |
| Up / Down | Move the selection; Up on an empty search shows past searches |
| Shift+Tab, Ctrl+P / Ctrl+N | Same as Up / Down |
| Ctrl+V, Shift+Insert | Paste the clipboard into the search |
| Esc | Clear the typed text; on an empty search, close |
| Click outside | Close |

Switcher: Alt+Tab / Alt+Shift+Tab or the arrow keys to step while Alt is held; release Alt or press
Enter to switch; Esc or a click outside cancels.

## Configuration

`$XDG_CONFIG_HOME/woodhouse/woodhouse.ini` (usually `~/.config/woodhouse/woodhouse.ini`),
written with the defaults on first start and read when the daemon starts, so restart it after editing
(`pkill -f 'woodhouse daemon'`; the next `apps`/`windows` starts it again).

| Key | Default | What it does |
|---|---|---|
| `recent_items_count` | `6` | Recently opened apps listed first on an empty search; `0` lists none |
| `clipboard_max_items` | `200` | Clipboard entries kept (pinned ones count but are never dropped); `0` records nothing and deletes the unpinned ones at the next start |
| `clipboard_days` | `30` | Days an unpinned clipboard entry is kept |
| `[snippets]` | | `name = text` lines, see [Snippets](#snippets) |

Recently opened apps, usage and search history are kept in `$XDG_STATE_HOME/woodhouse/`
(`recents.txt`, `history.tsv`, `adaptive.tsv`, `queries.txt`), the clipboard history in
its `clipboard/` folder. With two sway sessions, the first daemon saves launch history; the other ranks with it but doesn't add to it.
The same goes for the clipboard: only the first records, pins and deletes.

## Install

```sh
make install        # into ~/.local/bin
```

## Starting

sway starts it with `exec /home/matt/.local/bin/woodhouse daemon`, so each sway (the local
session, the headless VNC one) has its own daemon with that sway's environment. If it dies,
the next `apps`/`windows` starts it again. Its stderr goes wherever sway's does.

## Testing

```sh
cargo test
cargo clippy --all-targets
```

Visual and input tests run on the headless sway (`~/widgets/rustop/statusbar/scripts/headless`,
see [its AGENTS.md](../statusbar/AGENTS.md)), never on the live session. `examples/keys.rs` types,
clicks and scrolls there.
