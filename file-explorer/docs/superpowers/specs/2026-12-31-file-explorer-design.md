# file-explorer: design

2026-12-31. Matt asked for a file explorer for rustop, "like an explorer.exe or Finder analog",
full featured, using the XDG portals wherever one fits, designed from a study of Dolphin, Windows
File Explorer and the macOS Finder. He handed every decision over: everything below that is not
in that sentence is my call, made without asking, and is his to overturn.

## Intent

rustop has a bar, a launcher, settings, dialogs and an image viewer, but opening a folder still
means Dolphin or Nautilus, which look and behave like another desktop. The explorer is the missing
everyday program: the thing "Show in folder" opens, the thing a folder opens in, and the place
where files are copied, renamed, found and thrown away, in rustop's look and at rustop's cost
(quick to appear, nothing while idle).

## Goals

- The daily work of a file manager without reaching for another one: browse, find, open, copy,
  move, rename, delete and restore, with progress, conflicts and undo.
- The best-liked parts of the three studied: Explorer's breadcrumb that turns into a path field,
  its rename flow, its progress and conflict handling; Finder's Quick Look, column view and
  batch rename; Dolphin's split view, tabs, filter bar and undo.
- Part of the desktop: it answers `org.freedesktop.FileManager1` ("Show in folder"), is offered
  for `inode/directory`, uses every XDG portal that does something for a file manager (open,
  choose, e-mail, print, hand files to sandboxed programs, hold off sleep, notify), shares GTK's
  bookmarks with rustop-dialog's picker, and reads and writes the shared thumbnail cache and the
  Trash folders other programs use.
- rustop's rules: one view, colours from `rustop_common::cur()`, one worker never blocking the UI,
  about 0 % CPU while idle, bounded memory after hours of use.

## Non-goals

Left out, each because its cost is far above its use on this desktop. The README lists them as
limits.

- Remote protocols of its own (sftp://, smb://, mtp://) and "Connect to server": no KIO or gvfs
  client is written. Whatever is mounted (a kernel cifs/nfs/sshfs mount, gvfs's folder under
  `/run/user/<uid>/gvfs`) is browsed as the folder it is.
- A search index, tags, ratings, comments, smart folders.
- An embedded terminal; "Open terminal here" starts the session's terminal instead.
- Browsing inside archives; they are extracted.
- Plugins: service menus, version-control badges, cloud status.
- A toolbar, shortcut or context-menu editor.
- A tree inside the list view (expandable folders), the folders-only tree panel, a compact view,
  a gallery view. The column view is the tree.
- Acting as root, ACLs, checksums.
- A menu bar.

## Anti-goals

- Losing a file. No operation replaces, merges into or deletes anything without the user having
  asked for exactly that; a failed or cancelled copy leaves no half file under the final name; a
  crash mid-move leaves the source.
- Freezing: a hung mount, a folder of 200 000 entries or a 50 GB copy never stops the window from
  drawing or answering.
- Touching the live desktop while testing.

## Approaches

**What it is built from.**

1. *Grow rustop-dialog's picker* (`rustop_common::dialog::files::Picker`) into the explorer. It
   already has a sidebar, a toolbar, a sorted list and a worker. But its model is the picker's
   question (one folder, one answer, five modes), it has one view and one selection rule, and
   every dialog would carry the explorer's weight. Rejected.
2. *A new program with its own model*, taking from `rustop-common` what is the same thing in both
   (places, bookmarks, devices, URIs, path completion, `absolute`, the picture loader, icon
   lookup), and moving there whatever a second program now needs (the natural name order, which
   the picker and file-preview each have a copy of). **Picked**: the explorer's state (tabs,
   panes, three views, a selection with an anchor, jobs, undo) has little in common with a
   dialog's, and the shared parts stay shared.
3. *A front for existing tools*: `gio copy`, `gio trash`, `gio list` and friends behind a window.
   Little code, but no progress inside a file, no pause, no conflict questions per item, no undo
   records, and a process per action. Rejected for the operations; kept where a tool does one
   whole job well (`bsdtar` for archives, `gio mime` and `gio launch` for applications,
   thumbnailers' own commands, UDisks2 for mounting).

**Windows.** One process with several windows (eframe viewports), or one window per process.
Picked: one window per process. The first process holds the single-instance lock and takes what
later launches hand over (as tabs); **New window** starts another process with `--new-window`,
which takes nothing over. No shared state has to be invented: the clipboard is the system's, and
undo is per window as in the three studied.

**Drag and drop.** winit has none on Wayland, in either direction. Picked: drive
`wl_data_device` on the window's own Wayland connection from the program (the display and surface
pointers come from eframe), so one mechanism serves drags inside the window, to other programs and
from them. It is tried in a spike before anything is built on it. If the spike fails, drags work
inside the window only, through egui, and the README says so.

## The program

| | |
|---|---|
| Folder, binary | `file-explorer` |
| Name in the launcher | Files |
| App id | `me.olenik.app.file-explorer` (an app only: no popup, no toggle, no sway rule; it tiles) |
| Size while floating | 1100 × 700, at least 520 × 360 |
| Key | Super+Shift+F: see "Wiring" |
| Launch | `file-explorer [--new-window] [--select] [PATH…]` |

`PATH…` are folders to open, each in a tab; a file opens its folder with the file selected, and
`--select` does the same for a folder. `--service` is how D-Bus starts it: no tab of its own, it
shows what the call that started it asks for (Home if none comes within two seconds). Without a path: the last session's tabs if that setting is
on, else Home. A second launch hands its paths to the open window as tabs and focuses it;
`--new-window` opens its own.

### What the window shows

```
┌───────────────────────────────────────────────────────────────────────────────┐
│ Downloads ×   rustop ×   +                                                    │ tabs: only with two or more
│ ‹ › ↑   Home › widgets › rustop                    ▦ ☰ ▥    ⌕ Search      ⋯  │ toolbar
├────────────┬───────────────────────────────────────────────┬─────────────────┤
│ Home       │ Name                  Size     Modified   Kind │                 │
│ Desktop    │ ▸ src              12 items    14:02    Folder │   (preview)     │
│ Documents  │   Cargo.toml         1.2 kB    Dec 30   TOML   │                 │
│ Downloads  │   README.md         48.1 kB    Dec 30   Markdown│  README.md     │
│ Recent     │                                                │  Markdown · 48 kB│
│ Trash      │                                                │  Modified Dec 30│
│ BOOKMARKS  │                                                │                 │
│ rustop     │                                                │                 │
│ DEVICES    │                                                │                 │
│ backup   ⏏ │                                                │                 │
├────────────┴───────────────────────────────────────────────┴─────────────────┤
│ Copying 14 of 230 · big.iso · 82 MB/s · 0:41 left      ▮▮▮▮▯▯▯   ⏸  ✕        │ jobs: only while there are any
│ 24 items · 3 selected, 4.1 MB                                    212 GB free  │ status
└───────────────────────────────────────────────────────────────────────────────┘
```

- **Tabs.** A tab holds one pane, or two with Split; each pane is a place with its own history,
  view, sort and selection. The row is hidden with one tab. Middle-click or × closes, + opens the current folder again, dragging reorders, a drag
  of files held over a tab switches to it.
- **Toolbar.** Back, Forward (a long press or right-click lists the history), Up; the location;
  the three view buttons; Search; a ⋯ menu with everything that has no button (sort, group,
  hidden files, split, preview pane, new folder, settings…).
- **Location.** Crumbs, each a button and a drop target; a crumb's ▸ lists its sub-folders. A
  click on the blank part, Ctrl+L, or typing `/` or `~` turns it into a path field with Tab
  completion (the picker's `Model::complete`); Enter goes, Escape restores the crumbs. A path to a
  file goes to its folder and selects it. In a narrow window the first crumbs fold into `…`.
- **Sidebar** (F9). Places (Home and the XDG user folders), Recent, Trash; Bookmarks (GTK's file,
  shared with the picker): add with Ctrl+D or by dropping a folder, remove and rename from the
  right-click menu, reorder by dragging; Devices: mounted and unmounted volumes, a click mounts
  and opens, ⏏ unmounts or ejects, with a thin bar of the space used. Every entry is a drop
  target. Its width is dragged and remembered.
- **The view**, once, or twice side by side with **Split** (F3), which opens the second pane at
  the first one's folder; F3 again closes the pane without the focus. Split belongs to the tab.
  There is one toolbar: its buttons, its location and the keys act on the pane with the focus
  (a click or F6 gives it). While split, each pane has a thin header with its folder's name, in
  the accent on the focused one. Copy and Move "to the other pane" are in the context menu.
- **Preview pane** (F11): the selected item's picture, text or icon large, and its facts: kind,
  size, dates, where a link points, a picture's size in pixels; for several items their count and
  total size; for none, the folder's.
- **Jobs.** A row per running operation: what, how far, the current file, speed and time left,
  Pause and Cancel. A finished job disappears; one that ended with errors stays, with its list,
  until dismissed.
- **Status.** Counts and the selection's size at the left, the volume's free space at the right,
  and for two seconds whatever just happened ("3 items moved to Trash · Undo").

Narrow windows (it tiles, so 500 px is ordinary): the preview pane hides under 900 px and the
sidebar under 620 px; both come back with the width, and the toolbar's search folds to its icon.

### Views

| View | Shows |
|---|---|
| **Icons** (Ctrl+1) | A grid: thumbnail or type icon over the name, two lines at most, cut in the middle. Five sizes (48 to 256 px), Ctrl+wheel, Ctrl++ and Ctrl+−. |
| **List** (Ctrl+2) | A table: Name, Size, Modified, Kind, and from the header's right-click menu Created, Permissions, Owner, Location (always in search results and Recent), Deleted and From (always in Trash). A click on a header sorts, again reverses; the dividers are dragged; widths are remembered. |
| **Columns** (Ctrl+3) | Miller columns: each a folder of the path, the last the preview of a selected file. Left and Right move between levels. |

In all three: folders first (a setting, and true for every sort key), natural name order from
`rustop-common`, hidden files with Ctrl+H (names starting with a dot, and those named in the
folder's `.hidden` file), **Group by** none, kind, modified (today, yesterday, this week, this
month, earlier) or size, as headed sections. A folder's size is its number of items, counted
after the listing is shown. The view and the sort are one for all folders, or remembered per
folder (a setting, off at first).

Thumbnails follow the freedesktop thumbnail standard: the shared cache under
`~/.cache/thumbnails` (`normal` 128, `large` 256, `x-large` 512, `xx-large` 1024; named by the
MD5 of the file's URI as GLib writes it; valid while `Thumb::MTime` equals the file's) is read
first and written to; pictures are scaled by rustop's own loader,
and other types (video, PDF, fonts…) by the commands in `/usr/share/thumbnailers/*.thumbnailer`,
one at a time, each with a time limit; failures are remembered as the standard says. Only for
what is in view, never for files over a size limit (a setting), never on a network mount.

Type icons come from the icon theme (Breeze, its dark set on a dark scheme) by MIME type, which
is found from the name through `/usr/share/mime/globs2` and, where a name tells nothing, from the
first bytes through the `magic`-less shortcut of a few signatures (shebang, ELF, PDF, zip, png,
jpeg, gif). The portal decides for itself when a file is opened.

### Moving around

- Back, Forward, Up; Alt+←, Alt+→, Alt+↑, Backspace, the mouse's side buttons; Alt+Home.
- Enter or a double click opens (one click, as a setting). Ctrl+Enter or a middle click opens a
  folder in a new tab.
- Typing selects the first name that starts with what was typed (it forgets after a second).
- **Filter** (Ctrl+I): a field over the view; only names containing the text stay, `*` and `?`
  work; Escape clears it; it empties when the folder changes.
- **Search** (Ctrl+F): names under the current folder, found by walking it on a thread, shown as
  they are found, in the list view with a Location column. A switch adds file contents, through
  `rg` when it is installed. Hidden folders are skipped unless hidden files are shown. A new
  search, Escape or leaving cancels the walk. At most 10 000 results.
- **Recent**: the files in `recently-used.xbel` that still exist, newest first, 200 at most. Read
  only: opening a file here does not add it (the application that opens it does).
- **Trash**: the home trash and each mounted volume's, with what was deleted when and from where;
  Restore (to the original place; a conflict is asked about), Delete, Empty Trash.
- The folder shown is watched (inotify) and listed again, at most five times a second, keeping
  the selection and scroll. F5 does it by hand.

### Selecting

Click; Ctrl+click toggles; Shift+click takes the range from the anchor; a rubber band from any
empty spot in every view, with Ctrl adding to the selection. In the list, only a row's icon and
name select and drag: the rest of a row is empty space for the band and the folder's own menu
(the complaint about Explorer). Arrows, Home, End, Page Up and Down move; with Shift they extend;
with Ctrl they move the focus alone and Space toggles it. Ctrl+A, Ctrl+Shift+A inverts,
**Select matching…** takes a pattern. Escape clears. A reload keeps the selection by name.

### Doing things to files

| Action | Keys | Notes |
|---|---|---|
| Open | Enter | Folders here. Files with the type's default application (`gio mime` names it, `gio launch` starts it, once for all the selected files it is the default of). A type with no default goes to the portal's chooser, as Other… does. More than ten at once is asked about |
| Open with ▸ | | The applications for the type (`gio mime`), each started with all the selected files (`gio launch`); **Other…** is the portal's chooser (`ask`), which in the session is rustop-dialog's |
| Open in new tab, in new window, in the other pane | Ctrl+Enter | Folders |
| Open terminal here | Shift+F4 | In the folder: the setting's command, else `$TERMINAL`, else `xdg-terminal-exec`, else the first installed of ghostty, alacritty, foot, kitty |
| Cut, Copy, Paste | Ctrl+X, C, V | The system clipboard, in the forms Dolphin, Nautilus and Thunar read and write (`text/uri-list`, `x-special/gnome-copied-files`, `application/x-kde-cutselection`), so files go between them. Cut items are drawn faint. Paste into the folder shown, or into one selected folder |
| Duplicate | Ctrl+Shift+D | `name copy.ext`, `name copy 2.ext` |
| Copy to…, Move to… | | The destination is asked of the portal's folder chooser |
| Copy to, Move to the other pane | | With Split |
| Rename | F2 | In place, the name without its extension selected; Enter renames, Escape leaves, Tab renames and goes on to the next item. An empty name, a `/`, or a name that is taken is said under the field and nothing is renamed |
| Rename several | F2 | A sheet: replace text, add text before or after, or a new name with a counter (start and digits), with every old → new name shown and clashes marked before anything happens |
| New folder | Ctrl+Shift+N | Made as "New folder" (2, 3…) and put into rename |
| New folder with selection | | Makes it and moves the selection in |
| New file ▸ | | Empty file, and each file of the XDG Templates folder |
| Make link | | A symlink beside the target, "name link" |
| Move to Trash | Delete | By the Trash specification, in the program: the home trash, or the volume's own for a file on another file system. Not the portal's `TrashFile`: see "The desktop around it" |
| E-mail… | | The portal's `Email.ComposeEmail` with the selected files attached |
| Print… | | A PDF, through the portal's `Print` |
| Delete | Shift+Delete | For good, always asked first, with the count |
| Compress… | | `bsdtar`: zip, tar.zst, tar.gz or 7z by the name given |
| Extract here, Extract to folder | | `bsdtar`. Into a new folder named after the archive unless it holds a single top item |
| Copy path | Ctrl+Shift+C | Text; several, a line each |
| Add to bookmarks | Ctrl+D | The folder selected, else the one shown |
| Properties | Alt+Enter | Below |
| Quick Look | Space | Below |
| Undo, Redo | Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y | Rename, move, copy, link, new folder or file, trash, and each of the sheets. Not delete, not extract. The last fifty, for this window. Undo never deletes: what a copy, a link or New made goes to the Trash (and if it cannot, the undo is refused and says why); a move or rename goes back; a trashed item is restored. A file that Replace overwrote is not brought back: the status line says how many were not |

The **context menu** on a selection has what applies to it; on empty space: New folder, New
file, Paste, Select all, Sort by, Group by, Open terminal here, Properties. Menu or Shift+F10
opens it from the keyboard.

**Copy and move** run in the program, a thread per job:

- The tree is counted first (files, bytes) while copying has already begun, so the bar is honest
  once the count is done.
- A file is written under a temporary name in the destination and renamed over the final one when
  whole, with its mode and times; on btrfs and XFS it is cloned (`FICLONE`), else copied in the
  kernel (`copy_file_range`) in pieces between which Pause and Cancel take effect. Links are
  copied as links. A device or socket is skipped and listed.
- A move on one file system is a rename. Across file systems it is a copy, then the source is
  removed, item by item, only after its copy is whole.
- A name already there stops the job with a question: **Replace**, **Skip**, **Keep both**
  (`name 2.ext`), each with "for all the rest"; both sides' size and date are shown and the newer
  is marked. Two folders of one name merge, and say so in the question. A folder is never copied
  into itself.
- An error (no permission, no space) stops the job with **Skip**, **Retry**, **Cancel**; skipped
  items are listed when the job ends.
- While any job runs, sleep and logout are held off through the portal (`Inhibit`), and a job
  that took more than ten seconds and ends while the window is not focused sends a notification.

**Drag and drop.** Onto a folder, a crumb, a sidebar place, a tab, the other pane, or empty space
of a view (its folder). A move on the same file system and a copy across, Ctrl copies, Shift
moves, Ctrl+Shift links; the cursor's label says which. Dropping on Trash trashes; on Bookmarks'
header, bookmarks. Holding over a folder or tab for a moment opens it. Files dragged out go to
any program that takes `text/uri-list`; files dragged in from one are copied or moved by the same
rules.

**Quick Look.** Space covers the window with the selected item: a picture at the window's size
(rustop's loader, with file-preview's limits), text (the first 256 kB, in the monospace font),
anything a thumbnailer can draw (a PDF's first page, a video's frame) at 1024 px, a folder's
count and size, else the icon and facts. ← and → go to the neighbours, Enter opens, Space or
Escape closes.

**Properties.** A sheet over the window (also what `ShowItemProperties` opens): name (editable),
kind and MIME type, location, size (a folder's is summed on a thread and counts up), created,
modified, accessed, the link's target; **Opens with** and a button to change the default for the
type (`gio mime`); **Permissions**: owner and group, read/write/execute for each of the three,
applied with `chmod` on Apply; for a volume, its capacity bar and file system. For several items:
their count, total size and the permissions they share.

### Settings

A sheet (Ctrl+,), saved to `~/.config/file-explorer/settings`: what a new window shows (Home, or
the last session's tabs), one click or two to open, folders first, hidden files, remember the
view per folder, the view and icon size new folders start with, thumbnails (on, and the size
limit), ask before moving to Trash (off) and before emptying it (on), the terminal command.
Window state (sidebar width, columns, panes shown, the session's tabs) is in
`~/.local/state/file-explorer/`.

### Keys not yet named

Ctrl+T new tab, Ctrl+W close tab (the last one closes the window), Ctrl+Shift+T reopen the closed
tab, Ctrl+Tab and Ctrl+Shift+Tab, Alt+1…9; Ctrl+N new window; F6 the other pane; F5 reload;
Ctrl+0 the default icon size; Ctrl+Q quit. Escape goes back one level (a sheet, Quick Look, the
path field, a rename, the filter, the search, the selection) and never closes the window.

## The desktop around it

| What | How |
|---|---|
| Open a file | "Other…", and any type without a default application: `org.freedesktop.portal.OpenURI.OpenFile` with the file's descriptor and `ask`. A plain open does **not** go through the portal: it shows its chooser until one application has been picked three times for a type, which a file manager's double click must not do, so the default is started directly (`gio launch`). Without a portal: `gio open` |
| Trash | The Trash specification 1.0, in the program: `$XDG_DATA_HOME/Trash`, and on another file system `$topdir/.Trash/$uid` (only where `.Trash` is a real folder with the sticky bit) or `$topdir/.Trash-$uid`; `directorysizes` kept; never a copy across file systems (it says it cannot, and offers Delete). The portal's `Trash.TrashFile` is **not** used: it refuses a descriptor opened without following links, so it trashes a link's target instead of the link; it answers 0 or 1 with no reason; and it cannot list, restore or empty, so the folders are read here anyway |
| E-mail, print | `org.freedesktop.portal.Email.ComposeEmail` (`attachment_fds`), `org.freedesktop.portal.Print.Print` |
| Files for sandboxed programs | `org.freedesktop.portal.FileTransfer` on `org.freedesktop.portal.Documents`: a copy or a drag also offers `application/vnd.portal.filetransfer` (and the older `application/vnd.portal.files`), whose key a Flatpak program redeems for the files; received the same way when a source offers nothing else |
| The portal knowing who asks | `org.freedesktop.host.portal.Registry.Register("me.olenik.file-explorer")` first on the connection; a refusal is ignored |
| Not there on this desktop | `Wallpaper` (no backend has it), so no "Set as wallpaper" |
| Choose a folder (Copy to…, Move to…, Extract to…) | `org.freedesktop.portal.FileChooser.OpenFile` with `directory`, on a thread, as file-preview does; that code moves to `rustop-common` for both |
| Hold off sleep during a job | `org.freedesktop.portal.Inhibit` |
| Job done | `org.freedesktop.portal.Notification.AddNotification` |
| Light or dark, accent | Not asked of the portal: rustop programs read themed's file |
| "Show in folder" from other programs | The window's process owns `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`) and a `.service` file in `~/.local/share/dbus-1/services` starts it when nothing does. That folder is searched before `/usr/share`, where Nautilus claims the name |
| Folders open in it | `MimeType=inode/directory;` in its `.desktop` entry, and for the Rustop session alone `inode/directory=me.olenik.file-explorer.desktop` in `~/.config/rustop-mimeapps.list` (the per-desktop file of the MIME applications specification), which `make install` writes if there is no such file and otherwise prints. Other sessions keep their file manager |
| Volumes | UDisks2 on the system bus: what there is (not `HintIgnore`, `IdUsage` filesystem or crypto), mount, unmount, unlock with a passphrase asked in a sheet, eject, power off, and its signals for plugging in. Kernel network mounts and the rest come from `/proc/self/mountinfo`, as in the picker, which is also all there is without UDisks2 |
| Applications for a type, starting one, changing the default | `gio mime`, `gio launch`, through `rustop_common::launch_env` |
| Clipboard | The Wayland data-control protocol through `wl-clipboard-rs`, which is already in the lock file |

Every D-Bus call is made on a thread of its own with a time limit, and none is needed to start:
without a session bus (the off-screen sway before `headless bus`) the window works and the
fallbacks run.

## How it is built

Rust 2024, eframe 0.38 with glow, as `rustop-skill/assets`. New dependencies and their reasons:
`zbus` (the portals, FileManager1, UDisks2; four programs use it already), `wl-clipboard-rs`
(files on the clipboard; in the lock), `libc` (inotify, `copy_file_range`, `statvfs`; in the
lock), `png` (the thumbnail standard's text fields, which `image` cannot write; in the lock),
`md5` (the standard's file names; no dependencies), and for drag and drop the Wayland crates
woodhouse uses.

**Pure modules, with tests, no egui**: arguments; the listing and its order, groups and filter;
the pane's state (history, selection, anchor, type-ahead); tabs; MIME types and icon names;
names for copies, links and new folders; the batch rename; the clipboard's formats; the Trash
folders; the thumbnail cache's names and fields; `recently-used.xbel`; the settings file; UDisks2's
answer as a list of volumes; the operations themselves (run against a temporary folder), their
conflicts and their undo records.

**Threads.** The UI; one worker for listings, metadata, completion and small writes, coalesced as
in the picker; one for thumbnails and previews; one per job; one for a search; one inotify
watcher; one per D-Bus conversation. All answer over channels and call `request_repaint`. Nothing
repaints on a timer except while a job, a search or a folder count is running.

**Bounds.** Thumbnails: 96 MiB of textures, least recently drawn out first. Type icons: by name
and size, a few hundred at most. History: 100 places a tab. Undo: 50. Closed tabs: 10. Search:
10 000 rows. Quick Look: one picture, freed on close. A folder's entries are freed when no tab
shows it.

**Shared code.** Moved to `rustop-common` and used from there by all: the natural order (from the
picker and file-preview), the portal's folder chooser (from file-preview). Read before drawing a
sidebar row, a list row, a header or a path field: the picker's (`dialog/files/view/`); what is
the same is made public there and used, not copied.

**Hand-over.** The first process listens on a socket in the runtime folder; a later launch writes
its request (a line per path, percent-encoded as a URI) and exits; the lock is still
`single_instance`, and nothing is lost when two launches come at once. FileManager1's calls
arrive as the same requests.

## Wiring

- `file-explorer/file-explorer.desktop`, installed as `me.olenik.file-explorer.desktop`: `Name=Files`,
  `Exec=/home/matt/.local/bin/file-explorer %F`, `MimeType=inode/directory;`,
  `StartupWMClass=me.olenik.app.file-explorer`, an icon.
- `org.freedesktop.FileManager1.service`, installed to `~/.local/share/dbus-1/services/`.
- `wm/sway/config`: Super+E is sway's "layout toggle split" there. The explorer gets
  **Super+Shift+F** unless Matt prefers to give it Super+E; no rule, since it tiles.
- The root `Cargo.toml` member, a `Makefile`, the README's contents, products table and a manual
  section with screenshots in both kinds of scheme.

## Testing

Unit tests for every pure module; the operations against temporary folders, including
interruption at every step of a copy; the D-Bus parts against stand-ins on a private bus (the way
file-preview's chooser is tested); the window on the off-screen sway only, in a dark and a light
scheme, tiled wide, floating small, with a folder of 100 000 files, with a copy of several GB
(pause, cancel, conflict), and memory and idle CPU measured after that use.

## Left to the builder

Exact metrics and glyphs (start from the picker's), the wording of messages, the order of menu
entries, and the split of the UI into files.
