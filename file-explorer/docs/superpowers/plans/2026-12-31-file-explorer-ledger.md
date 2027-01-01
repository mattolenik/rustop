# file-explorer: ledger

## Task 1: The model

Decisions
- **Links.** Only `kind` is the target's; size, times, mode and owner are the link's own, so sums and actions never count the target. A link that cannot be followed for any reason is `broken`, kind `File`.
- `list`: an entry whose facts cannot be read (a folder with `r` and no `x`) is listed by name and type alone; one gone in between is left out; an error half-way through the folder is the listing's error, not a short listing.
- `.hidden` is read only if it is a plain file under 1 MiB.
- `Place::folder` is `None` for a search (its results are from many folders); `parent` gives its root.
- Sort ties are by ascending name in both directions. By size, folders stay by name (as in the picker), so a count that arrives moves nothing. Within groups the groups' order comes first, then folders first.
- What is selected and then hidden or filtered out stays selected but is in neither `selected()` nor `selected_paths()` until it is shown again; a plain click, `select_none` and a reload without it forget it.
- `select_paths` waits until a listing has the paths; a choice of the user's in between cancels it.
- `select_matching` with an empty pattern selects nothing.
- A new pane is a List with zoom 1 (64 px), until the settings (Task 4) say.

Interfaces beyond the plan
- `Pane::band_end()`: call it when the button is let go. Without it the next band could not tell what was selected when *it* began.
- `Entry::bare(path, kind)`: an entry with nothing but a name and a kind.
- `Pane::history()`: the nearest place is the last in both slices.
- `rustop_common::dialog::files::{local_time, unix_seconds}` are public now, for the date groups. Task 7 was to publish `local_time`.

Limits
- `shortcut:` a pane sorts on the caller's thread. 200 000 files, release build: a listing 340 ms, a filter's letter 40 ms, grouping by kind 470 ms. If the worker calls `order::sort` with the pane's sort before it answers, the pane's own pass over a list by name has little left to do. (since changed: Task 20 has the worker put a listing in the pane's order, and a folder of more than 5 000 in another order on a thread of its own.)
- A reload drops the folders' counts (`items`) until they are counted again.
- `selected()` walks every entry (28 ms with 200 000 selected): keep its answer for a frame rather than call it per row.

Not checked: nothing on screen, since nothing draws this yet.

## Task 2: A window that browses

Decisions
- **A path at launch** is looked at by the worker, not before the window: `Req::Find` with an empty text asks what `from` itself is, whatever bytes it has. A folder is shown; a file's folder is shown with the file selected; a path that is not there is shown as the folder it would be, with its listing's error. `--select` needs no look (the parent, and the name to select). Such a start has no history: Back does not lead to the file. Only the first path is used until there are tabs.
- `--new-window` and `--service` are parsed and not yet acted on; the lock is the template's (a second launch focuses the window). Task 19.
- **Keys.** A key is a command or a widget's, never both: `cmd::for_widget(key, mods, typing)` says whose it is while something has the keyboard, and a key that is a command is taken out of egui's events, so no widget drawn afterwards acts on it too. A text field has the keys without Ctrl or Alt, and the Ctrl keys egui's fields edit with (A, C, H, K, U, V, W, X, Y, Z, the arrows, Home, End, Backspace, Delete). A button or a header reached with Tab has only Enter, Space and Tab (changed in Task 3: it had every key without Ctrl or Alt, which took the arrows from the view): every other key is a command or the view's, as if nothing had the keyboard. Escape, the function keys and every key with Alt are commands everywhere (Alt+Left in the path field goes back; egui would move a word). A task that adds a key which a text field also uses adds its line to `a_widget_s_keys`. A held key's repeats are no commands. An open menu takes every key. `/` or `~` typed while nothing has the keyboard opens the path field with it. egui's own zoom of the whole window (Ctrl with +, − and 0) is turned off: those keys are the icons' size.
- **The path field** closes on a click anywhere else and on Escape. Enter on a path that is wrong keeps the field, focused, with the error under it; an answer for a text that was typed on or given up is dropped. A typed name that starts with a dot turns hidden files on, so that it can be selected.
- **Rows.** Only the icon and the name select (the spec), the fill is the whole row's; a click on empty space selects nothing. **Changed in review round 1 (V-11): in the list a click anywhere in a row selects it, and two open it; beside the name a press that moves is still the band's, and the other button's menu the folder's.** **Changed again in review round 2 (W-1): the other button and the middle one are the row's too, anywhere in it, and so is what is dropped on a folder's row; only the band's start beside the name is left of the empty space in a row. "Review round 2: how it looks" has where the folder's own menu is.** The hover fill goes by the frame before (the name's width is known only once it is laid out).
- **Columns** have fixed widths for now; the name has the rest, between 150 and 560 px: in a window 5120 px wide the other cells would be four thousand pixels from the names, and in one narrower than all of them the last cells are cut off. Task 5 makes them draggable.
- **Counts.** The list names the folders in view; each is asked of the worker once a listing, so a reload counts again while the old number stays shown. The worker counts one folder between two looks at its requests, and a new listing drops what was still to count. A folder that cannot be counted has no size.
- **Scroll.** A place arrived at starts at the top; the first listing that has a focus (after Up, a typed file, a launch) scrolls to it; a reload stays. Back does not bring back where the view was.
- An error reads `<path> can't be shown: <the system's words>`. The status row is empty while a place is read or cannot be.
- The status row's size is the selected files' (a folder's content is not known), and is left out when only folders are selected.
- A history menu lists the twelve nearest places. A long press is one that egui no longer takes for a click (0.8 s), so letting go does not also go back.
- A header clicked again reverses; another header starts ascending.

Interfaces beyond the plan, or changed
- **`Entry::items` is gone.** A folder's count is the pane's: `Pane::counted(dir, n)` is one insert into a map by path and `Pane::items(dir)` reads it. The map is emptied on arriving elsewhere and keeps, across a reload, the paths still listed. (Task 1's review: a scan per count, and counts dropped by a reload.)
- `Pane::kind(&Entry)`: the words the Kind column shows, the ones its order goes by. `pane::ZOOMS`, `pane::ZOOM`.
- `Cmd` also has `Jump(isize)` (the history menus), `GoTo(String)` (a typed path) and `Complete(String)` (Tab in the path field): the views only ever answer with commands.
- `worker::coalesce`: the last `List`, `Complete` and `Find` of a burst; the `Count`s asked after that `List`, as one. A request that must never be dropped (a write) needs a rule there when it comes.
- `ui::Scroll { Stay, Top, Focus }`; `list::show(ui, pane, scroll, cmds) -> Vec<PathBuf>` (the folders in view); `toolbar::show(ui, pane, home, location, cmds)`; `status::{text, show, HEIGHT}`.
- `App::with(ctx, home, launch)` is `new` without the theme, for tests: `ui/mod.rs` has a `Window` there that runs commands against a home of its own and waits for the worker, with no screen. Its `press(modifiers, key)` draws a real frame (`App::frame`, which `eframe::App::ui` only calls) with the key in it, so a test sees what a key does to the window and to a focused field at once.
- `App::listed` is the one place a listing is handed to the pane (which still sorts there, on the UI's thread).
- `rustop-common`, published: `home_dir()`; `dialog::files::{PathField, PathKey, arrow, crumbs, parts, part, icon, date_text, bytes_text, items_text, find, Found}`; `dialog::list::{header, cell, row_height}`. The picker's crumbs and path field are now `crumbs` and `PathField`, and `arrow` answers the button's response. `rustop-skill/SKILL.md`'s table of shared code does not name them yet (Task 20 edits it).
- `examples/drive.rs` has `b CODE` and `B CODE` for other buttons (273 right, 275 and 276 the side buttons).
- `main.rs` still has `#[allow(dead_code)]` on all four model modules: each has parts nothing calls yet (`entry::read`; sort keys and groups; the pane's selection, filter and type-ahead; the places that are not folders).

Limits
- `shortcut:` only the first path of a launch; every view is the list; Open goes into one folder and does nothing for files; one window, by the template's lock. (since changed: every path of a launch is shown, there are three views, files open with their applications, and a launch can have a window of its own.)
- The status row calls `Pane::selected()` once a frame, which walks every entry whenever something is selected.
- Measured off screen, release build: 95 MB at Home, 176 MB with 203 000 entries, 447 MB with a million; 0.0 % idle; a million files took long enough to see "Reading this folder…".
- The row under a pointer that does not move keeps its old hover fill for a frame after the entries change.

Not checked: a place that is no folder on screen (nothing leads to one yet; a test runs `Go(Trash)` to its "not built yet"); a touch screen's long press; a mount that hangs; the side buttons of a real mouse (the virtual pointer's were Back and Forward).

## Task 3: Selecting, the keyboard, the filter, the context menu, watching

Decisions
- **`items::interact` is called inside the view's scroll area, after the items are painted**, and makes every response itself: the empty space first (a click, a right click, the band), then each item's `hit` over it. A view only paints; for the fill under the pointer and the hover text it asks `read_response(items::id(area, entry))`, the frame before's. An item senses drags too, so that a press on a name that moves is no band (nothing is made of it until Task 18). Neither the items nor the space is focusable (`Sense::CLICK | Sense::DRAG`, not `click_and_drag()`): Tab goes past them, and the view's keys stay the view's.
- **The band** keeps what it covers by path, in egui's temporary data: a reload moves indices, and what is scrolled out of view is no longer among the drawn. Held within 24 px of the top or bottom, or beyond, it scrolls up to 1200 pt a second. Ctrl is read when it begins. A plain click on empty space selects nothing; with Ctrl it changes nothing; a right click there selects nothing and opens the folder's menu. (Since review round 2 the empty space of a list is under its rows and right of them only: W-1.)
- **A double click** opens only if the first click was on the same item, and no key was held.
- **Keys.** The view's keys (arrows, Home, End, Page Up and Down, Space, letters) are read in `interact`, unless a text field has the keyboard or a menu is open; they are not `Cmd`s. A button or header that Tab reached keeps only Enter, Space and Tab (`cmd::for_widget`): the arrows, typing and the commands go on as before, and Escape lets go of it, one level before the selection. For that `App::frame` tells egui each frame to leave the arrows and Escape alone while such a widget has the focus and no menu is open (`set_focus_lock_filter`): egui would otherwise move the focus with the one and drop it with the other before the window saw the key. It holds from the frame after the focus arrived. In one column Left and Right do nothing. Space toggles the focused item, with or without Ctrl, except in a name being typed, where it is a letter (`Pane::typing`). **Task 14 gives Space to Quick Look**: `App::keys` takes a command's key away before `interact` sees it, so that task decides when Space still toggles (the focused item not being selected is the case the spec means). **Ctrl+C, X and V in a text field** (and the keys Copy, Cut and Paste): egui's fields know them only as `Event::{Copy, Cut, Paste}`, which egui-winit no longer makes (`clipboard_shortcuts: false` in `main.rs`), since it reads the clipboard on the window's thread for them. `App::field_clip` makes them, first of all in `App::keys`, for **whichever `TextEdit` has the keyboard, under a sheet or beside a menu too: a new field needs nothing of its own**. Copy and Cut become the event in the same frame; Paste asks the worker for the text (`Req::Text`), and `Event::Paste` is put into the frame after the answer if that field still has the keyboard and had it all the while, and still for the same item's name (a pane's rename field is one for all its items), else the text is dropped. With no field focused the three are commands, from `cmd::for_key` like any other key.
- **The focus is drawn** (an outline in the accent) only after a key moved it, and not on the one selected item, whose fill says it: after a click it would be noise.
- **The context menu** is one egui popup with a fixed id, drawn by `App::frame` through `items::menu`, since what is in it needs the `App`. `interact` only opens it (at the pointer); `Cmd::ContextMenu` opens it through `items::open_menu_at_focus`, under the focused item if that is selected and in view, else at the view's corner, and as the folder's menu if nothing is selected. A click anywhere closes it and also does what a click there does.
- **Menus.** Empty space: Select all, Sort by ▸. A selection: Open (greyed unless it is one folder), Open in new tab (greyed until Task 4). ⋯: Sort by ▸, Show hidden files, Filter…, Select all, Invert selection, Select matching… (greyed until Task 11), Reload. A switch or one of a choice is drawn as a check box. No key is shown beside an entry.
- **The filter** is a row between the toolbar and the view, not a field floating on it. Its field goes when another place is shown (the pane's filter is emptied there). Enter in it gives the keyboard back to the view. "No names contain “…”" is painted by `interact`, so every view has it.
- **Watching.** `Watcher::set` only asks; the thread adds the watches (a folder on a mount that hangs would make it wait). No `IN_MODIFY`: a file's size is read again when it is closed. The first change is reported at once, later ones 200 ms after the report before. A folder that is deleted, moved or unmounted is reported once, at once, and no longer watched: `App::list` asks for the watch every time it reads the place, and the thread asks inotify anew for every path each time: the same folder answers with the descriptor it has, another folder at the path (deleted and made again) with a new one, and the old one is let go. So a folder made again is watched from the next time it is read: at once if its end was reported, and else at Reload, since the kernel says nothing of the end of a folder that something still holds open (a shell sitting in it). A folder that cannot be asked for now (its permissions taken) keeps the watch it has. Two paths to one folder (a link) share a descriptor and are both reported.
- **Gone.** The worker answers `Reply::Gone(place, error, nearest)` in place of a listing when the folder is not there. Only a folder that was shown (listed, no error) makes the window go to `nearest` (through `go`, so Back leads to the gone one, which is then a wrong path) with "<name> is gone"; one never shown has its error in the view, as before. Permissions taken away are an error in the view, and it is shown again when they come back.
- **The status row's news** (`App::say`) replaces the counts for two seconds, then one repaint takes it away; arriving elsewhere drops it. Task 9 can use it.
- **Review findings.** `select_pending` applies again only when a listing has more of the paths than the last one had. The focus stays at its index (clamped) only when a *new listing* lacks its entry; hidden or filtered out, it is no focus (the filter would otherwise move it onto a neighbour). Back and Forward bring back what was selected and what had the focus when the place was left, each by path; a place left with more than 10 000 selected keeps the focus only. The focus is put back with the first listing and not later. `Pane::reveal(path)` is `select_paths` that also turns hidden files on if the entry is hidden, by its dot or the `.hidden` file: for a path given at launch or typed, and not for what a job made. `find` in rustop-common answers a link that leads nowhere as a file of its folder (the picker selects it too).

Interfaces beyond the plan, or changed
- `items::interact(ui, area, drawn, pane, scroll: &mut Scroll) -> Vec<Cmd>`: `scroll` is set to `Focus` when a key or typing moved the focus, for the view to bring it into view next frame. `Area` also has `origin`: where the first item begins, scrolled as it is. `Drawn` also has `label`, what a screen reader says of the item. `items::{id, menu, open_menu_at_focus}`.
- `list::show(ui, pane, scroll: &mut Scroll, cmds)`; `toolbar::show(ui, pane, home, location, more: &[MenuItem], cmds)`; `status::show(ui, pane, said: Option<&str>)`.
- `menu::MenuItem::{Cmd { label, cmd, enabled, on }, Separator, Sub(label, items)}` and `menu::show(ui, items, cmds)` draws any of the menus.
- `Pane::history()` answers `(Vec<&Place>, Vec<&Place>)`: each history entry now has the focused path with it. `Pane::{reveal, typing, several_selected}`.
- `worker::Reply::Gone`; `place::nearest_existing` (it asks the disk: the worker calls it).
- `Cmd::{OpenInNewTab, SelectMatching}` do nothing yet.

For Task 4 (two panes)
- `interact` takes the keys whenever no widget has them: with two panes only the focused one may. The context menu's id and the place of the keyboard's menu are one for the window (`items::menu_id`), and so are `App::scroll`, `App::filter` and its field's id.

Limits
- `shortcut:` a folder whose parent is renamed or moved is not told (inotify says so only of the folder itself), nor a change in the instant between a listing and the watch being in place; Reload reads again. A folder that could not be watched when it was arrived at (not there yet) is not watched when it appears.
- `shortcut:` an item scrolled out of view during a band is as it was when last drawn: right in the list, and in a grid wrong only when the band is made narrower afterwards.
- A folder that changes without pause is listed five times a second, and each listing is sorted on the UI's thread (Task 1's limit): with 200 000 entries that is felt.
- The page of Page Up and Down counts a group's header as a row.
- A folder deleted and made again while a process holds the old one open, with no file in it to be deleted first, gives no event at all: the window shows the old, empty one until Reload. Watching the parent for the name would tell.

Not checked: the Menu key off screen (Shift+F10 was; the Menu key in a test); a touch screen (egui scrolls by drag there, which the band would fight); a band while the list is grouped (nothing groups yet); the middle button; an unmount of the folder shown.

## Task 4: The sidebar, tabs, split, and what is remembered

Decisions
- **What was one per window is the pane's now**: `Pane::{id, scroll, asked, counting, filtering, starting}`. `Pane::id()` lives as long as the pane; the worker, egui's ids and the tabs' row go by it, so a pane keeps its scroll position through tab changes, reordering and unsplitting.
- **The focus.** `App::focus_pressed` runs before the keys: any press in a pane gives it the focus, the side buttons too, unless a menu lies over it. A command from a pane without a press (a header reached with Tab) also focuses it first. `Area::keys` tells `items::interact` whether the pane has the keys. Changing pane or tab closes the path field and takes the keyboard from whatever widget had it. Tab goes from one pane into the other, and the pane's focus follows it (`App::pane_with_keyboard`, by where the widget is): what has the keyboard is never in the pane without the focus.
- **Each pane keeps its own filter field, shown while its filter is on**, also without the focus. If the field went with the focus, the press that brings the focus back would move the rows under the pointer. Only the focused pane's takes Ctrl+I and Escape.
- **Split** leaves the focus where it is, so F3 twice changes nothing. The two panes are equal halves: the line between them is not dragged.
- **Listing.** Only the panes of the active tab are watched; every pane of a tab is read again when the tab is shown, and keeps what it had meanwhile. A listing goes to every pane that shows the place, in any tab. A folder that goes away moves every pane that showed it.
- **The worker's queue** (in place of `coalesce`): `Req::List(pane, place)` replaces that pane's earlier one only, `Req::Count(pane, dirs)` lasts until that pane's next `List`, one listing serves all panes waiting for the place, and `Locate` and `Bookmarks` are each done. A request that must not be dropped joins those two in `Queue::add`.
- **Launch**: a tab a path, the first one shown. `Req::Locate` (in place of a `Find` with an empty text) asks what each is.
- **Bookmarks** are changed by path, not by index, since another program may have written the file. The sidebar is read again at start, after a change, and when the window gets the focus. A bookmark's name is typed in the same field as an item's, by the same rule ("Renaming" in Task 9); a name left as it was is not written. A failure is said in the status row.
- **Remembered.** `Saver` is a thread of its own that writes at most once a second, and what is left when it is dropped. The session is the folder of each tab's focused pane; a split, the active tab, and places that are no folders are not kept. It is always written, and read only with `restore_session`. Closing the last tab with Ctrl+W leaves a session of that one tab.
- Defaults the spec does not give: `restore_session` off, `thumbnail_limit_mb` 100, the sidebar 180 px.
- Ctrl+W in a text field deletes a word (egui's), and closes no tab. A crumb's ▸ stands between two crumbs, so the last crumb has none: its folders are in the view. The menu lists hidden folders when the pane shows them.
- Open in new tab, Open in the other pane and Ctrl+D take one selected folder; with anything else selected Ctrl+D adds the folder shown.

Interfaces beyond the plan, or changed
- `Tabs::new(place, look)`; `Tabs::{shown, shown_mut}` (the active tab); `Tab::pane()`. `pane::Look { view, zoom, hidden, folders_first }` is what new panes begin with (`Settings::look()`); `Pane::with(place, look)`, and `Pane::new` is for tests. Task 19 has to hand a changed look to `Tabs`.
- `Settings::{load, save}(config)` and `State::{load, save}(state)` take the folder they are in, so that tests have their own. `Settings::print_over(old)` is what keeps unknown keys and comments. `State::default()` has the sidebar shown.
- `App::with(ctx, roots, launch)`; `App::state` is what to change for something remembered, and `App::remember` notices it after each frame. `App::list(which)` reads panes of the active tab.
- `Cmd` also has `OpenTab(Place)`, `CloseTabAt`, `MoveTab`, `OpenInOther`, `RenameBookmark`, `EditBookmarks(worker::Edit)`, `ListFolders`.
- `Scroll` moved to `pane.rs`; `items::interact` and `list::show` no longer take it.
- `rustop-common`, published: `dialog::files::{Roots, Sidebar, sidebar, bookmark, edit_bookmarks, nearest, place_row, section_title}`, `places::{rename_bookmark, move_bookmark}`. `crumbs` has a third argument, called for each arrow; the picker passes `None`.
- The window's tests are in `ui/tests.rs`; their `Window` has `click(label, button, modifiers)`, `find(label)` (by what a screen reader is told), `tabs()`, `size` and `asked` (viewport commands).

Limits
- In a split narrower than about 700 px the list's later cells are cut off (Task 5's columns).
- A folder that is gone when a session is restored is a tab with its error.
- A mount that appears while the window keeps the focus is not in Devices until the focus comes back (Task 16).

Not checked: a real mounted device in the sidebar; dragging a bookmark while the sidebar is scrolled; more than eight tabs on screen; the wheel over the tabs.
## Task 7: Names and the Trash

Decisions
- **Which trash** goes by the mount, not `st_dev`: a file whose folder is on the same mount as the home trash goes there. Two mounts of one file system can share an `st_dev` and still refuse a rename. A btrfs subvolume inside a mount refuses one too: what is in a subvolume that is not mounted by itself gets `CrossesDevices` (a `shortcut:`).
- **`CrossesDevices`** is the answer when the mount has no trash of the user's and none can be made (no permission, a read-only volume, something else under that name; or the rename says so). Any other failure keeps its own kind (no permission for the folder the file is in, a full disk): deleting for good is not the answer to all of them.
- A mount's trash must be a real folder that belongs to the user, or it is neither used nor listed: on a shared volume somebody else could have made `.Trash-1000`, or a link of that name.
- **Mounts inside a folder.** The system moves a mount along with the folder it is in, so `put` refuses a folder with anything mounted in it (`ResourceBusy`: do not offer Delete for that, it would delete what is on the mount). `remove` looks through the whole tree first and deletes nothing if a folder in it is on another file system (`ResourceBusy`). Task 8's own Delete needs the same care.
- `restore` where a file is now in place of the old folder is `NotADirectory`, not `AlreadyExists`: only something at `to` itself is a conflict.
- `put` refuses (`InvalidInput`) `/`, what is in that trash already, and a folder the trash is in. A path with a slash at the end is still the link, not its target. A path with `..` in it is resolved first; otherwise `original` is the path as given, links in it included.
- **A stray file** in `files` without its info is never overwritten: the rename is `RENAME_NOREPLACE`, and the next name is tried.
- **Long names.** Copies, links and trash names are cut to 255 bytes, the stem first, between UTF-8 letters. In the trash the limit is 245, so that `.trashinfo` fits; the original name is whole in the info file.
- `directorysizes` holds what `du -B1` counts (blocks on the disk, a hard-linked file once), as the specification says, not the files' lengths. It is a cache, so failing to write it fails nothing.
- `parse_info` answers None for a path with `..`. An absolute path in a mount's trash is accepted, though the specification only advises it for the home trash: restoring never overwrites, and From shows where it would go.

Interfaces beyond the plan
- `trash::rename_new(from, to)`: a rename that never replaces (`AlreadyExists`). Task 8 should use it for moves.
- `names::insert(name, text, folder, max)`, `names::number(n)`, `names::MAX`. `both(name, 1, …)` is the name itself, so `free(dir, |n| both(name, n, folder))` works.
- `rustop_common::dialog::files::places::mounts(text)`: every mount point and its type; `devices` uses it now.
- `restore` can fail with `CrossesDevices` (to a folder on another file system, or an item another program copied into the home trash): Task 8 has to copy, then `remove`.
- `restore` also takes the item's `directorysizes` line out. `parse_info`'s date is empty when there is none.

Limits
- `shortcut:` where the file system knows no `RENAME_NOREPLACE` (NFS, some FUSE), `rename_new` looks and then renames.
- `put` measures a folder after moving it, with no progress and no cancel: a huge tree takes a while.
- `remove` fails on a tree with a folder in it that is not writable, as `rm -rf` does, and on one with a btrfs subvolume in it.
- `shortcut:` `remove` does not notice a bind mount of the same file system (`put` does), which only an item trashed by another program, or a mount made later, can have.
- An info file whose path is broken is not listed, so Empty Trash will not delete what it belongs to.

Not checked: another program reading these trashes (`gio trash` asks a daemon of the live session); a real removable volume, NFS or FAT; the fallback of `rename_new`.

## Task 8: The operations

Decisions
- **One engine for copy, move, link and restore** (`ops/run.rs`): a thing is put at its place, and what is in the way or fails is asked about there. A restore is a move out of the Trash by that engine (conflicts, merging and another file system work as for any move), after which `trash::forget` takes the item's record away if its file is gone. `trash::restore` is not called by a job; it stays the plain form, and shares `trash::with_parents`.
- **A move across file systems** goes file by file: each original is removed once its copy has its final name, each folder once it is empty (`rmdir`, never a recursive delete). So nothing is ever removed that was not copied, a file that turns up in the source meanwhile stays, and whatever was skipped is still where it was. Cancelled or skipped halfway, the folder is in two halves, both whole; the inverse has its pair, and running it asks to merge them.
- **A move makes the folder its destination is in** if that is gone (for what the user named, not inside a tree), as a restore does, and takes it away again if the move fails. From the window only an inverse ever meets that: what undoes a merged move puts things back into the source folder, which went once it was empty, and does so in one step with no question. The cost: the folders a move made are not taken away by its inverse, so undoing such a move, or redoing such an undo, can leave an empty folder behind.
- **An `Op`'s paths are rebuilt without a slash or a dot at the end** before anything else: with either, the system takes what a link leads to for the thing named.
- **The inverse of a move has its pairs in the reverse order**, so that names shifted along (b to c, then a to b) go back with no question.
- **A file's copy is closed with its error looked at** before it gets its name (a network file system may report a full disk only then), and in a move it is synced to the disk first, since the original goes next.
- **Delete and Empty Trash can be paused and cancelled inside a folder**: `wait_if_paused` is asked at each thing in it, both while the folder is looked through for mounts and while it is deleted, and `Progress::current` says where it is. What is deleted when it is cancelled stays deleted.
- **Replace is one rename**, so it never takes a folder away: a file onto a folder or a folder onto a file is skipped with a reason, also under "for all the rest". Two folders merge. Replace of the same file under another name (a hard link, or one folder mounted at two places) fails with a reason: a move would remove the original and its copy with it, a link would leave a link to itself. A folder merged with itself by another path fails the same way (a move would take its empty folders away), and "into itself" is also told by the inode of each folder the destination is in, which sees a second mount of the folder and a `..` after a link.
- **Onto itself** (the same place once links in the folders' paths are followed): a move does nothing; a copy gets `names::copy`; a link gets `names::link`. So Duplicate is `Op::Copy(vec![(p, p)])` and Make link is `Op::Link(vec![(p, p)])`.
- **Never into a mount.** A copy leaves a folder that something is mounted on as it is and names it in `skipped`; a move across file systems and Delete look through the whole tree first and fail (`Failed`, with where) if a mount is in it, having touched nothing. What the user named is itself gone into (copying a mounted volume's folder copies it), but not deleted. A mount is told by the system's mount id (`statx`), compared with that of the folder it is in, not by `st_dev`: a folder of the same file system mounted a second time (a bind mount) is a mount, through which Delete would empty the folder it shows, and a btrfs subvolume, which has a device of its own, is none. Task 7's two limits on this (`remove` and bind mounts, `remove` and subvolumes) are gone with it. `trash::put` still goes by the mount table.
- **What is asked and what is not.** A conflict's Skip is the user's choice and is not in `skipped`; a failure's Skip is. A pipe, socket or device, a mount point in a tree and a file/folder Replace are skipped with their reason and no question: there is nothing to try again. "For all the rest" is kept per kind of question; Retry is never kept.
- **`Done::made`** is what the user named that is now at its place: new, replaced and merged ones, to select. **`inverse`** has only what is at a place where nothing was, at the highest level this job made (inside a merged folder: the new things in it).
- **`Progress::files`** counts everything dealt with, folders too, so that it meets `files_total`. A move within a file system counts each thing named as one (it is one rename) and no bytes; if such a move then merges, `files` passes the total. A job that got everything to its place waits for the count, which has no more to walk than the job had, so its last report is whole; one that was cancelled, or skipped or failed anything, stops the count as it ends.
- New folder and New file say why they failed in `refused` (there is one thing and nothing to retry). A new file from a template has the template's mode and the time of now; a template that is a link is followed.
- An error's words are the system's (`io::Error`'s text, with its "(os error 13)"), as for a listing.
- `Job`: `wake` is called at once for a question, an answer, pause, cancel and the end, and at most every 100 ms for progress. Dropping a `Job` cancels it. If the engine ever panics the job ends instead of staying in the window, with one line in `skipped` at the path it had reached: not `refused`, since part of it may be done, and what was done is not in an inverse.

Interfaces beyond the plan, or changed
- **`Question::NoTrash { path }` and `Answer::Delete`.** `trash::put`'s `CrossesDevices` is asked as its own question (Delete for good, Skip, Cancel, each "for all the rest"), since only the engine knows the kind: `ResourceBusy` (something mounted in the folder) stays a plain `Failed`, which offers no Delete. **Undo must answer `NoTrash` with Skip itself** (undoing never deletes) and show `skipped`.
- `trash::delete(path, go_on)`: deletes for good, as `remove` did for an item; `Op::Delete` and `trash::remove(item, go_on)` use it. `go_on` is asked at each thing with its path, and false stops (`Interrupted`). `trash::no_mounts(path)`, `trash::mount_at(path)`. `trash::forget(item)` is public. `trash::with_parents(to, put)`. They are the file system's rules more than the Trash's; they live there because `remove` needs them and `ops` builds on `trash`.
- `Control::wait_if_paused` is asked once before each thing and after each piece of a file; a file that is cloned is one piece.
- `ops/tests.rs` holds the tests. `trash::tests::{namespace, mount, bind, unmount}` are shared with them: `namespace("module::test")` runs the test again in a mount namespace of its own.

Task 7's findings, fixed in `trash.rs`
- `remove` compares with the mount of the folder the item is in, so a mount on the item itself is noticed (before, what was on it was deleted and only the last `rmdir` failed).
- The walk goes by the open folder (`/proc/self/fd/N/name`), so a tree nested past 4096 bytes is checked and removed; one folder a level is open.
- `Roots::system` reads the mount table lossily, and `put` compares the folder's lossy path with it: a mount point that is not text refuses more than it must, never less.
- A failed `restore` takes away the folders it made (those that were missing before and are empty).

Limits
- `shortcut:` in a move across file systems the file is synced before its original goes, the folder it is in is not: a power cut in that moment can lose the new name.
- `shortcut:` a rename that only changes the case of letters, on a file system where both are one name (FAT, exFAT), finds itself in the way: a Conflict is asked, and Replace then fails as "this file itself".
- `shortcut:` holes in a file are filled where it cannot be cloned; extended attributes and ACLs are not copied; the copy belongs to the user; hard links become files of their own; a link's own times are not kept.
- `shortcut:` on a kernel before 5.8, which has no mount ids, the device stands in and a bind mount is not noticed.
- A read-only btrfs snapshot in a tree makes Delete fail when it gets there, with what came before it already deleted, as `rm -rf` does.
- A copy goes by whole paths: a tree nested past 4096 bytes fails there (asked about, skipped). Deleting does not have this limit.
- A process killed mid-file leaves its `.<name>.<random>.part`. Nothing waits for jobs when the window closes: whoever closes it should cancel them and wait for `take_done`.
- `Op::Delete` of a path inside a trash deletes the file and leaves its info file (not listed, but litter). Task 14 should delete trashed items with `trash::remove`, as `EmptyTrash` does.
- A folder cannot be replaced by a file or the other way round, even when the folder is empty.
- Moving a tree with a pipe or device in it to another file system leaves those in the source (they are not made anew).

Not checked: an error that a file system reports only at `close` or `fsync` (NFS, sshfs: none here to test with); FAT, NFS, XFS or a real removable volume; a copy of several GB with Pause on screen (Task 9 draws it); the read-and-write fallback for a kernel that refuses `copy_file_range` (it is the standard library's `io::copy`). Checked beyond the tests: all of them with the temp folder on btrfs, where files are cloned; there, a tree with a subvolume in it copied whole, the subvolume moved out, and all of it deleted; 508 real files copied and compared with `diff -r`; 64 MiB copied in 8 pieces with 13 read and 9 write calls, so in the kernel.

## Tasks 10 and 11, the modules

`clipboard.rs` and `rename.rs` without their windows: no command, menu or sheet uses them yet.

Decisions beyond the plan: the clipboard
- **The plain text has the names' own bytes**, no newline at the end (pasted into a terminal it runs nothing). A path that is not UTF-8 is then not valid as `text/plain;charset=utf-8`, which a strict program may refuse; the URIs carry it whole. `set_text` takes text, so Copy path of such a name can only be lossy.
- **Exactly the five types are offered.** `wl-clipboard-rs` would add `STRING`, `UTF8_STRING` and `TEXT` holding the first text type, which is the list of URIs. `set_text` offers all its text types.
- **`x-special/gnome-copied-files` that says neither cut nor copy, or has no local file, is passed over** for `text/uri-list`.
- **Everything runs on a thread of its own with 2 seconds at the most** (`limited`), so a program that is frozen, no display, or a panic in the library ends as `None` or an error's text. Checked with a stopped `wl-copy`.
- `clear` empties the clipboard whoever filled it: after a pasted cut, the caller should make sure that it still holds that cut.

Decisions beyond the plan: renaming
- `case: true` tells capitals from small letters. Without it any script's letters are compared, not only ASCII.
- **A name that gets too long is not cut**: `clashes` says so. A number that passes the end of `u64` repeats and is a clash. An empty `name` in Number gives `009.jpg`, without a space before it.
- Clashes go by the whole path, so items of several folders (search results) can be renamed together. Both of two that become one name are marked, also one of them that keeps its name.
- **`order` puts what is in a folder before the folder**, and leaves out what does not change. A ring goes through `names::both` (`a 2.txt`), a name that is neither on the disk nor any item's new one: if a job stops halfway the file is still seen, under a name that says where it is from. `order` looks at the disk for it: not on the UI thread.
- For Task 11's sheet: with a ring, `Op::Move` has one pair more than there are items, so its title and progress count one more and `Done::made` also has the temporary path, where nothing is by then. A `there` for `clashes` should use `symlink_metadata`, to see broken links.

Limits
- What was copied is served by this process: it goes from the clipboard when the program ends, unless a clipboard manager keeps it.
- `shortcut:` a program that never hands over its files keeps one thread for each `get` until it ends.
- A name that only changes the case of its letters is marked as a clash on a file system where both are one name (FAT, exFAT).
- `clashes` does not see that `é` can be written in two ways (one letter, or a letter and an accent); nor does Replace.

Not checked: pasting into and from Dolphin, Nautilus or Thunar (only `wl-copy` and `wl-paste`, off screen); an XWayland program.

## Task 5: Types and their icons; the icon view

Decisions
- **Three threads, one queue each** (`worker::Requests::send` says which): what the user waits for (listings, paths, bookmarks, the sidebar), the folder counts, and the types (descriptions and icons). A count that hangs on a dead mount holds up only other counts. `Req::List` also sends `Req::Uncount(pane)` to the counts, which drops what was still to count.
- **The MIME database and `/etc/passwd` are read on the worker**, before the first listing is answered: the window then only looks them up.
- **Kind** is the type's description, the bare MIME type for the moment until it is read, and `order::by_extension` where the database knows no type ("LOCK file", not "Unknown"). A link is "Link to …", one that leads nowhere "Broken link". The descriptions are kept in a static in `mime.rs`, since a `KindOf` is given only the entry.
- Descriptions are asked for as types come into view, but **for the whole listing where the order goes by kind** (`App::describe_kinds`), or rows would move while scrolling. Whoever adds Group by must call it after `set_group`, as `SortBy`, `ToggleHidden` and the filter do. When descriptions arrive those panes are put in order again, once for all that came together.
- **Columns.** `State::columns` is empty until something is chosen; from then on it always has `Name`, whose width is the most the name takes. Location, From and Deleted come from the place, stand next to the name so that they are dropped last, and have a line there only once they were dragged. Those without room are dropped from the right, and are neither counted nor described for.
- **Dividers** stay under the pointer: with room to spare a divider changes the column before it, and without (the columns stand at the right end) the one after it, at the cost of the name. The columns are one set for all panes and tabs. While a divider is held no dropped column comes back, or the divider would jump from under the pointer: one that has room by then is shown when it is let go. The divider after the name stops a point short of giving a dropped column room, since that column would come back at the name's cost: just under a width where one more would fit, the name cannot be made wider unless a column is taken away.
- Permissions and Owner can be sorted by: two more `SortKey`s.
- **The list's icons** are 16, 22, 24, 28, 32 px: the sizes Breeze draws (28 is scaled), and 22 at the default zoom. Under 32 Breeze's are line drawings.
- **The grid.** A cell is a tile (what the band takes) with the icon and the name in it (what a click takes). A name of more than two lines loses its middle, keeps the extension and two letters before it, and is broken anywhere so that both lines are full. What is first in view stays so when the zoom or the window's width changes. Folders' counts are not shown there.
- Ctrl and the wheel act on the pane under the pointer, which gets the focus; a notch is a step, on a touchpad 60 points are.
- The toolbar has buttons for Icons and List. The third comes with the column view, which is still drawn as the list.

Interfaces beyond the plan, or changed
- `worker::spawn` answers `Requests` (cloneable) in place of a `Sender`. `Req::{Describe, Icon, Uncount}`, `Reply::{Described, Icon}`, `worker::IconKey`.
- `textures::Icons::{new(requests), get, loaded, paint}`; `paint` draws the icon or, without one, the picker's shape. `textures::of(entry)` names an entry's icon.
- `grid::show(ui, pane, keys, icons, cmds)`; `list::show(ui, pane, keys, columns, icons, cmds) -> Seen { folders, types }`; `sidebar::show` takes the icons. `Cmd::ToggleColumn(title)`. `Pane::by_kind`. `entry::{owner, permissions}`. `mime::{describe, described}`.
- `rustop-common`: `users::Users` (moved from activity-monitor), `dialog::files::icon_in` (the picker's shape at any size); `place_row` has a last argument, room for an icon before the name.

Limits
- `shortcut:` a home folder's own icon goes by its English name (`Downloads`), not by `user-dirs.dirs`.
- A type goes by the name alone, and of two types with equal claims the database's first counts: `*.ts` is a Qt translation there, not TypeScript. A link goes by its own name, not its target's.
- Until an icon is loaded, for a moment after a start or a change of zoom or scheme, the painted shape stands in for it.
- Bringing the focus into view takes egui two frames, in the list as in the grid.

Measured off screen, release build: 100 MB with 2 000 files after all five zooms and scrolling, 107 MB with the window 5120 px wide; 0.0 % idle. 200 000 entries grouped by the types' names: 1.0 s on the UI's thread, twice what the extensions take (Task 1's limit).

Not checked: Location, From and Deleted on screen (no such place is built yet; a test has them); a touchpad; a screen scaled other than 1; a mount that hangs (a test stands in for it).

## Task 6: Thumbnails and the preview pane

Decisions
- **`;` is escaped in a thumbnail's URI** (`%3B`), against the plan's list: `GLib.filename_to_uri` and `Gio.File.get_uri` do so, and the names are only shared if they agree. (Qt leaves it: a file with `;` in its name has another thumbnail in KDE.)
- A thumbnail is named by the path as shown, a link's too, and goes by the target's time and size. `gio info -a 'thumbnail::*'` finds ours and calls them valid, for a video and for a link.
- **What is no failure** and leaves no fail file: a file that cannot be opened, one over the limit, one on a network mount, one of the cache's own, a type that nothing draws. A picture that the loader cannot read is tried with the thumbnailer for its type before it counts as failed. A file written to meanwhile has nothing stored for it.
- Fail files have `Thumb::Size` too, so a file that failed half-written and is finished within the same second is tried again.
- Thumbnailers are read once, from `$XDG_DATA_HOME/thumbnailers` and then `/usr/share/thumbnailers`. Without a `TryExec`, `Exec`'s own program must be there.
- A thumbnailer writes into `<cache>/thumbnails/.rustop-file-explorer-<pid>.png`; what it wrote is scaled down if it is larger than was asked for.
- A thumbnail is never drawn larger than it is. The textures have mipmaps: the list draws 128 px at 16 to 32.
- **The preview** is 24 % of the window wide, 240 to 420 px, and is not dragged. A text is wrapped and cut off at the bottom. A link has no size there (its own is that of the path in it), and an svg no pixels. `thumbnail_limit_mb` counts 1 000 000 bytes.
- A text is what its first 4 kB are, not only what its name says: `*.ts` is a text type in the database, and mostly a video.
- The preview's facts are read again with each listing of the folder, on a **fourth worker thread** (`Requests::previews`): a file on a mount that hangs holds up only other previews.

Interfaces beyond the plan, or changed
- `Thumbs::new(ctx, cache, &Settings)`. **Task 19: make a new `Thumbs` when the thumbnail settings change** (`App::icons.thumbs`); dropping the old one ends its thread. `Thumbs::get` answers a `SizedTexture`.
- `textures::Icons` owns the `Thumbs`: `Icons::entry(ui, e, square, ink)` paints a thumbnail or else the icon, `Icons::thumbnail(ui, e, room) -> bool` only the thumbnail. Any new view should use them.
- `App::with(ctx, roots, cache, launch)`; `App::previewed` lays the pane out. `Cmd::TogglePreview` (F11, Alt+P). `Req::Preview(path)`, `Reply::Previewed(path, Facts)`. `worker::free(folder)` is private; Task 16's `free` should replace it. `status::files_size` (since changed: `Pane::selected_bytes`).
- `rustop-common`: `run` takes any `&[impl AsRef<OsStr>]`, since a name need not be text; `cache_dir()`; `places::NETWORK`.

Limits
- A link whose target alone changes keeps its thumbnail until the window is started again: its entry has the link's own time.
- One size is not made from another in the cache, and while the new size is made after a change of zoom the icon stands in.
- `run` kills only the thumbnailer itself at the time limit, not programs that it started.
- A file without an extension has no thumbnail, even if it is a picture: its type goes by the name.
- A file whose permissions are changed so that it can be read gets its thumbnail in the next window, or once it changes.

Measured off screen, release build, 2 000 JPEGs of 1000 × 750: 114 MB RSS after scrolling through all of them at 64 px, 115 MB after scrolling most of them at 256 px, also 5120 px wide; 0.0 % idle. (The textures, 96 MiB at most, are the graphics driver's and may not be counted in RSS.)

Not checked: a real network mount (a test has the mount table's text); a PDF's thumbnail (no thumbnailer for it is installed here, so it has its icon); the office, exe and glycin thumbnailers; a thumbnailer that runs into the time limit; a screen scaled other than 1; KDE reading our thumbnails.
## Task 13, the modules

`rustop_common::portal`, `apps.rs` and `portal.rs`, without a command, menu or worker request that uses them yet.

Decisions beyond the plan
- **The feature is `portal = ["dep:zbus", "dialogs"]`**: the chooser reads its answer with `dialog::files::places::from_uri`. Both programs that use it have `dialogs` already.
- `request` is generic over the arguments' type, with serde's trait taken from `zbus::export`, so there is no new dependency. `limit` is for the answer only; the call itself has 25 s on a connection from `portal::session()`, which is public for this. A bus that goes away is now an error, no longer a cancelled dialog.
- file-preview's `chooser.rs` is gone: what was left was one call, which `ui.rs` makes.
- The tests' private bus is one file, `rustop-common/tests/bus/mod.rs`, which file-explorer's tests include by its path.
- **`icons::app_dirs` now has every folder of `$XDG_DATA_DIRS`** (it was woodhouse's, moved): `gio mime` also names Flatpak's applications, which the two folders it had did not hold. The bar, the notifications, the volume panel and the dialogs so find those entries too.
- **One connection for all of file-explorer's portals**, made and registered at the first use: the portal knows a program by its connection. `register()` only does that early; nothing needs to call it. `choose_folder` has a connection of its own, not registered. (since changed: review round 1 has `main` call `register()` when the program starts, on a thread, as the design's portals table has it; a connection that is made anew later is still registered at its first use.)
- A portal's answer 1 (cancelled) is `Ok`; 2 is an error's text.
- `print` opens the file to read, since it is read from that descriptor; the others only name it (`O_PATH`).
- `gio launch FILE -- PATHS` is right as long as the paths are absolute (read in glib 2.90.2's `goption.c`): before one that starts with `-` the `--` would itself be passed on as a file.
- `launch` waits for `gio`, 5 s at the most, and says that the application could not be started, not why: an error stream kept for the reason would be inherited by the application.
- The terminal: the setting is used also when it is not installed, so that it is said; a `$TERMINAL` that is not installed is passed over.
- The clipboard takes 64 MiB of a type at the most, and **more is refused, not cut**: a cut list would end in the path of another file.
- The temporary name of a folder in a ring of renames keeps its dots: `photos.2024 2`. `order` looks on the disk for whether it is a folder.

For the window's part: all of these block (`choose_folder`, `open_with_chooser`, `email` and `print` until the person answers), so each needs a thread of its own, not the worker's. `email` does not refuse a folder. The errors are plain texts: whether to fall back to `gio open` is best told by whether there is a session bus.

Limits
- `shortcut:` a desktop entry in a folder below `applications` (Wine's) is not found by its id.
- `shortcut:` the terminal's command is split at spaces, without quotes.
- `shortcut:` a portal that dies with its dialog open leaves the caller's thread waiting; one that is restarted no longer knows the program's name. (since changed: review round 1 made the wait end when the portal goes away or is replaced; the second half stands.)
- `shortcut:` a request that runs into its `limit` keeps a thread as long as its connection.
- "Other…" does not ask for `writable`, so a Flatpak application chosen there may get the file read-only.

Not checked: the real portal, a real `gio launch`, `gio mime <type> <app>` or terminal (none was started, on purpose); a terminal that keeps one process for all its windows may open in another folder than asked.

## Tasks 15 and 17, the modules

`search.rs`, `recent.rs`, `archive.rs`, and `Op::Compress`, `Op::Extract`, `Op::Chmod` (`ops/run.rs`, `ops/child.rs`), without a command, sheet or view that uses them yet.

Decisions beyond the plan: search and recent
- **Without `hidden`, hidden files are passed over too**, not only what is in hidden folders: `rg` does the same. Only a dot makes a name hidden here, not a folder's `.hidden` file; each `Entry` still says so in `hidden`.
- The nearest first: all names of a folder before those in the folders in it. A folder that cannot be read is passed over; the root itself is an error in `done`. A search goes into what is mounted under the root (a search from `/` finds what is in `/home`), so from `/` also into `/proc` and `/sys`.
- `done` comes once and last, also after `stop`, then with `None`. It says "more than 10 000" only when there is one more. A batch on its way as `stop` is called can still arrive: the window should drop what is not of its present search.
- **The command is `rg -c -m1 --null --line-buffered --no-ignore -F -i [--hidden] -- <text> <root>`**, not the plan's `rg -l --null -F -i`. Each find is the path, a NUL, `1` and a newline, and comes as soon as its file matches; with `-l --null` there is no newline, and `rg` keeps names back until it has 1 KB of them. No ignore file applies (`--no-ignore`), and `--hidden` is there only when hidden files are shown, so names and contents are looked for in the same files. The user's `RIPGREP_CONFIG_PATH` is not read. Binary files are not searched: `rg` gives up on one as it meets a NUL. What `rg` says when it fails is in `done`, but only when nothing was found: it also fails where one folder of many cannot be read.
- `recent::parse` leaves out an entry without a readable time. `markup::decode` in rustop-common is public for its entities.

Decisions beyond the plan: archives
- **The name's ending decides the format, in letters of any size**, and one that is not in `archive::FORMATS` is refused with the formats named: `bsdtar -a` knows small letters only, and silently makes a plain tar for `.ZIP` or `.txt`. The sheet can offer `FORMATS`. `names::split` takes `.TAR.GZ` for one extension too.
- **A name that starts with `-` or `@` is packed as `./name`**: also after `--`, `bsdtar` takes `-C` for its option and `@x` for an archive whose contents to add.
- **Both work in a hidden folder `.<name>.<random>.part`** beside where the result goes, and what is whole is then moved from it by the engine's own Move. So a cancelled or failed one leaves nothing, a taken name is asked about like any other, and nothing is overwritten unasked. An archive that fails anywhere gives nothing at all: `Question::Failed` with `bsdtar`'s last error line, where Retry starts over and Skip gives up on it. `bsdtar` leaves wrong contents under the right names when it fails, so what came out is not offered.
- **`own_folder: true` looks at what came out, not at a listing**: one item goes into `into` by itself, else the folder is named after the archive; both get a free name (`a 2`). It reads the archive once, and any name works, so the plan's `list` and `single_top` do not exist: **`own_folder` is how the window asks for either behaviour**. `false` puts everything straight into `into` and asks about what is in the way.
- **Nothing gets outside**: `-P` is never given. Without it `bsdtar` refuses `..` and names by way of a link that the archive made, and takes the `/` off absolute names. There is no flag for it: it is the default, and the test has all three. The first two fail the whole archive.
- **Cancel kills `bsdtar` with its session; Pause stops it (`SIGSTOP`)** within 20 ms, and it goes on with `SIGCONT`.
- **Progress is in bytes**: what the process has read (`/proc/<pid>/io`), of the archive's size or of the sources' together; `files_total` stays None meanwhile. No `-v`, whose lines run together with the errors. While the result is moved to its place, at the end, the numbers start again from nothing.
- A password is not asked for (`bsdtar` would, in the terminal the program was started from): it is a failure that says so.
- What `bsdtar` warned of and yet succeeded (a pipe in a zip, a name a 7z cannot hold) is in `skipped`, in both directions.
- Compress refuses items of several folders, and fails if something is mounted in one of them.
- `bsdtar` runs in `C.UTF-8`, so names do not hang on the user's locale. A zip with a name that is not UTF-8 is packed in `C`, which takes bytes as they are; its other names are then not marked as UTF-8. A zip that marks such a name as UTF-8 cannot be unpacked.
- An unpacked folder at the top that its owner may not write to becomes writable to them, or it could not be moved.
- `child::run` is only for `bsdtar`. `trash::no_mounts` takes a `go_on` like `delete`; `copy::part` is shared within `ops`.

Decisions beyond the plan: permissions
- A link is skipped with a reason, without a question; the call itself (`AT_SYMLINK_NOFOLLOW`) does not follow one put there meanwhile. The inverse has the last first.

The two fixes: `portal::bus` makes a new connection when the bus has closed the one it kept (asked before use, with zbus's `is_closed`, so not even one request fails); `apps::launch` looks for `<id>.desktop` itself in each application folder, capitals and all.

Limits
- `shortcut:` the names to compress are arguments, 2 MB together.
- A 7z with a name that is not UTF-8 holds it changed, and says so in `skipped`.
- A link in an archive cannot be unpacked onto FAT, and then the whole archive is not.
- Extract does not look at how much room the contents need before it starts.

Not checked: rar, iso and lzip archives; an archive in several parts; an old zip from Windows with names in a code page; a disk that fills up while unpacking.

## Tasks 16, 18 and 19, the modules

`volumes.rs`, `ipc.rs`, `fm1.rs`, and in `portal.rs` `inhibit`, `notify`, `worth_notifying`, `transfer_key`, `transfer_files`, without anything in the window that uses them yet.

Decisions beyond the plan: volumes
- **`Act::Eject` takes the whole drive only if the drive can be ejected or turned off, everything mounted on it is under `/run/media`, `/media` or `/mnt`, and nothing on it is a member of an LVM or RAID** (`IdUsage` raid, or an `IdType` ending in `_member`: their devices name no drive, so the system could be on them). Active swap, and a btrfs with the `IdUUID` of one the system uses, count as in use too: UDisks2 gives the mount points to one of a btrfs's devices only. Else it unmounts, and locks, this one volume: ⏏ on a data partition of a fixed disk would otherwise also unmount that disk's other partitions.
- **For the window: a volume with `in_use_by_system` gets no ⏏.** It is mounted somewhere else than in those three places (`/`, `/home`, but also a disk of the user's own at `/srv`, `~/disk` or at `/mnt` itself, which the picker does not list either), or the system uses it some other way, and `act` refuses `Unmount` and `Eject` of it. `places::is_removable` in rustop-common is that rule, shared with the picker's devices.
- **For the window: `ejectable` is not just the drive's word.** It is false too when the drive is in use by the system and this volume has nothing to unmount or lock, and `act` answers `Eject` with an error then. So ⏏ is for `(mount.is_some() || ejectable) && !in_use_by_system`.
- **For the window: `act` answers with a `Done`**, not the plan's `Option<PathBuf>`: `Mounted(path)`, `Unlocked` (nothing in it to mount), `Unmounted`, `Ejected`. Only `Ejected` may be shown as "safe to remove": after an `Eject` that could not take the whole drive it is `Unmounted`.
- Not seen: a btrfs of the user's own over two sticks, mounted under `/run/media`. The stick UDisks2 names no mount point for looks unmounted, and ⏏ on it asks UDisks2 to eject it.
- No `PowerOff` if another drive has the same `SiblingId`: it would turn off a card reader's other slots too.
- `Act::Unlock` also mounts what is inside and says where. `Done::Unlocked` if that has no file system UDisks2 can mount within 3 s (LVM, say).
- `act` asks UDisks2 anew for what there is and plans its calls from that (`plan`, pure): what is mounted or unlocked already is no error, and its mount point is the answer. It stops at the first call that fails, so nothing is ejected that is still in use. A failed `PowerOff` after an `Eject` that worked is not an error.
- An unlocked device's `drive`, `ejectable` and `can_power_off` are those of the encrypted partition's drive; it names none itself. `mount` is the first of its mount points. The order is by device name.
- A device with a partition table is left out also when it has a file system itself (an installer's stick); its partitions are listed.
- `watch` calls `changed` once as it begins to listen too, so nothing is missed between a first `snapshot` and then. One stick gives several calls: the window has to coalesce.
- `Act` has no `Debug`, since it can hold a password. An empty password means to UDisks2 "the one in the system's configuration": the sheet should not send one.
- The limit is 25 s to look and 10 min to act (writing out a slow stick, polkit's question).

Decisions beyond the plan: hand-over and FileManager1
- `encode` gives the line without its newline; `send` adds it. `Open` without paths is a line too: only "come forward".
- `send` tries for 2 s while nobody listens, since the first process has the lock a moment before it listens. A line with one bad URI is dropped whole, as is one that ends without a newline. The paths must be absolute.
- The listener hears a launch for 2 s in all and takes 8 MiB from it; `send` refuses a longer request.
- FileManager1: URIs that are not local files are left out, and a call with none left asks for nothing. The names are asked for without queueing, so a file manager that had the name first and ends does not leave it to this one.

Decisions beyond the plan: the portal
- `Inhibited` closes its request without waiting for an answer, so the window's thread may drop it; `inhibit`, `notify` and the transfers block.
- The rule for a notification is `worth_notifying(took, focused)`: more than 10 s, and not focused.
- `transfer_key` uses the one kept connection: the portal ends a transfer when its connection closes. It fails as a whole if one file cannot be opened, a broken link among them, and stops the transfer then. A link is followed.
- `transfer_files` takes zeros and newlines off the key's end: GTK may send the zero.
- The tests' bus is declared once, as `portal::bus`.

Not checked: **no `Mount`, `Unmount`, `Unlock`, `Lock`, `Eject` or `PowerOff` was ever called**; only their plan is tested, and the calls were read against the introspection. The real `snapshot` was read once (`real_volumes`, ignored by default). No real portal, session bus or FileManager1. In the Rustop session `Inhibit` goes to the GTK backend (`wm`'s portal configuration): whether that holds off sleep under sway is to be tried there.

## Task 14: Columns, and Quick Look

Decisions: the columns
- **`Pane::place` is the column with the focus.** Its entries, selection, filter, keys, menu, status and crumbs are the pane's, as in every view. The columns beside it are `Pane::others`: each a `Pane` of its own, so that order, groups, hidden files, errors and scrolling work there by the same code. `focus_column(place)` changes the pane's contents with one of them, at once and without a listing; `go` does that by itself when the place is one of the columns.
- Every change of column is a step of the history (a click in another column, Left, Right). The filter is emptied by it, but its field stays after a click: without it the rows would move under the pointer.
- The columns are the way from Home (or `/`) to the place, and the selected folder's. After Left that one stays at the right, a level further goes. An ancestor has the next folder of the way selected, more faintly than what is selected in the focused column. Right selects what had the focus there last, else the first entry. One whose next folder is hidden selects nothing.
- The zoom is one for all the pane's columns, as the order, the groups and hidden files are.
- `focus_column` exchanges the columns' ids for the worker, which keeps one listing for each: whoever calls it lists every column that is still `loading()` again (`App::list_focused` and `App::columns` do), or a listing still in the queue could be dropped for good.
- `wanted` is asked once a frame (`App::columns`): it makes the columns missing and drops the others. A new column takes the worker's id of one that went, so of the folders gone through with a held key only the last is read.
- **A press in another column gives it the focus** after `items::interact` has done there what the press is for: `interact` sets `Pane::pressed`. So a click selects, a right click has the right menu, and a band begins, in one go. The side buttons do not count.
- **Nothing moves sideways under a pointer that may click again**: the last column is brought into view once a double click is over, and until then what went at the right leaves its space. The focused column is never pushed out for it.
- A folder's whole row selects it; of a file the icon and the name do, and the rest is empty space for the band.
- The preview after the last column is 220 to 420 px wide, as there is room, and is not there while the preview pane (F11) is shown. Of the pane without the focus it has the picture or the icon, but no text and no pixels.
- Reload and coming back to a tab read all columns again; moving about reads only the one gone to. All are watched.

Decisions: Quick Look
- **Space** (`Cmd::QuickLook`) unless Ctrl and a key moved the focus last (`Pane::roaming`), or a name is being typed; `App::keys` then leaves the key to `interact`, as before. Any plain step, click or other choice ends that. Ctrl+Space always toggles. It is in the context menu too.
- It is drawn **in place of** the window, so nothing under it gets a click or a key. All keys are its own; of the commands only Ctrl+Q gets through. ← and → move the pane's selection, so several selected become one. ↑ ↓, Page Up and Down, Home and End scroll a text. It closes when the file goes.
- `look.rs` has a thread that lives as long as Quick Look is open (not one of `worker.rs`: a sum says how far it is, and has to be stopped). Only the last thing asked for counts; the sum looks at that at each file. A picture is loaded at the size it is drawn, and again when the window's size changes.
- A folder's sum counts a file with several names once, a link as itself, goes into no other mount (by the mount's id, as Task 8), and says how many folders it left out for that or because they can't be read. A link to a folder is not summed.
- A picture that can't be shown says why, with its icon, or the thumbnailer's picture if there is one.
- Text is broken into rows here and only those in view are laid out: all 256 kB as one egui label took 60 MB, which the program kept.

Interfaces beyond the plan, or changed
- In place of `columns() -> Vec<Column>`: `Pane::columns(home) -> Vec<Place>`, `column(place) -> Option<&mut Pane>`; `wanted(&mut self, home) -> Vec<(u64, Place)>`; `focus_column`, `left_column(home)`, `right_column`, `others`, `all`, `shows(place)`; `roaming`, `focus_selected`. **Who changes something for "every pane that shows a place" should ask `shows` or `all`, not compare `place()`.**
- `App::watch` (split from `list`), `App::drawn` (the end of a frame), `ui::unread` (the error or "Reading…" in place of entries). `worker::text`. `Icons::thumbnail_of`. `Preview::plain`.
- `rustop-common`: `dialog::picture::Tiles` (a picture of any size as textures, and painting it), moved from file-preview, which uses it from there. The skill's table should name it (Task 20).
- **For Task 9's merge**: a sheet has to be drawn, and to take its keys, before Quick Look's early return in `App::frame`, or a question asked meanwhile waits unseen until it is closed.

Limits
- `shortcut:` a file on a mount that hangs keeps Quick Look's thread: nothing more is shown until it is opened again.
- `shortcut:` a letter outside the font that is as wide as two is told by its code alone, so a row of rare ones may be cut off.
- What is copied from a text has a newline where a long line was broken.
- A file's type goes by its name, so a picture without an extension has only its facts.
- Right on a folder that is still being read goes in and selects nothing.

Measured off screen, release build, 1600 × 1000: 102 MB before; 112 MB after 55 pictures of 1600 × 1200, 114 MB after 55 back, 117 MB after 58 more as fast as the keys go, 109 MB closed. `/usr` (615 603 items) is summed within six seconds. 0.0 % idle, in the columns and in Quick Look.

Not checked: a PDF's page (no thumbnailer for it is here: icon and facts); a touchpad's sideways scrolling; a screen scaled other than 1; a mount that hangs.

## Task 15: Search, Recent and groups in the window

Decisions: the search
- **A search is the pane's** (`Pane::search`: a number and the `Search`): dropped, and so stopped, by `Pane::arrive` and with the pane. Everything found comes with the number, and `App::searched` drops what is of no pane's present search (a batch just after `stop()`).
- `App::list` begins a search only where the pane has none: going to another tab and back, or reading the pane beside it, leaves it as it is. Reload and Ctrl+H begin it again (`Pane::again`; whether hidden files are looked at is said at the start), and so does coming back to it with Back. A search in a tab that is not shown goes on.
- **Order: entries are added as they come (the nearest first), without headings, and put in order and in groups once, when the search ends.** An order chosen meanwhile sorts what is there; what comes later stands after it until the end. What is selected stays selected, and in view.
- **The field**: 250 ms without a key, Enter, or a click elsewhere begins the search, and so do the keys that go to another pane or tab. It begins in the pane it was typed for (`Cmd::SearchFor` names that and its place), in a tab no longer shown once that is shown again; not if that pane is gone or shows another place by then, as after a click on Up. Another text takes the place of the search shown, without a step of the history. Emptying it, Escape (in the field, or in the view after the filter) go back to where the search was begun, with what was selected there; Forward finds again. From Recent or the Trash, which have no folder, Home is searched. A window with less than 480 px at the toolbar's right (about 640 px wide) has the icon; the field then opens in the location's place until Enter, Escape or a click elsewhere.
- **Contents** is a check box beside the field while the field is in use, and absent without `rg` (looked up once, on a thread). It adds the files with the text in them to those with it in their names: `search.rs` runs both walks and hands over each path once. If either fails, that is what is said, beside what the other found. A new search is for names alone again.
- The status row: "Searching… 148 items", then the count, with "more than 10 000 were found…" beside it. A search that fails with nothing found has its reason in the view.
- "Open containing folder" is for one selected item, in a search and in Recent.

Decisions: places that are no folder (a search, Recent, the Trash)
- **They begin as a list, in an order of their own, and leaving restores the folders' view and order** (`Pane::dress`). The icon view can be chosen there. The column view can't: its button is greyed and Ctrl+3 does nothing. Recent begins with the file used last, in a column Used: that time is `Entry::deleted`, the Trash's "when", and the order is `SortKey::Deleted`. Modified is the file's own. The 200 are of those that still exist.
- What acts on "the folder shown" there: Ctrl+D adds only a selected folder (greyed in the ⋯ menu without one); Up leads from a search to the folder searched, and is off in Recent and the Trash; a typed path starts at the folder searched, else at Home. They are not watched, nor kept in the session. Reload reads Recent again.
- The Location column writes the home folder as `~`. A path too long for it loses its end; the column can be made wider.

Decisions: groups
- The headings go by the time of the last ordering (`Pane::ordered`), so that after midnight they can't repeat; the next ordering has the new day.
- Group by scrolls to the top, where the first heading is. In the icon view Up and Down go to the nearest line that way, whatever its length, by `items::vertical`; before, they went as many items as a line is long, which passes over short groups. The first Down there is now onto the first item, not the last of the first line.
- `Cmd::OpenInOther` lists the columns still unread too.
- For the merge, Group by and Search… are at the end of the ⋯ menu; Group by belongs beside Sort by.

Interfaces beyond the plan, or changed
- `Cmd::{Search, SearchFor { pane, from, text, contents }, GroupBy, OpenContaining}`. `ui/search.rs`: `Searches`, `Field`. `toolbar::show` takes the field.
- `Pane::{again, found, ended, searching, remark}`; `Pane::loading` is true for as long as a search runs. `Place::base` (the folder shown, or the one searched). `recent::list(xbel)`. `apps::installed` is public.
- `rustop-common`: `dialog::files::select_text` is public.

For the merge with Task 9: what a job renames, trashes or deletes stays in a search's results and in Recent until Reload, since neither is watched. End a job there with `Cmd::Reload`, or take the paths out of the pane.

Limits
- Enter on a file does nothing yet (`Cmd::Open` is Task 13's).
- `shortcut:` a Recent file on a mount that hangs holds up the listings.
- Up to 10 000 results are put in order on the UI's thread, once.

Looked at off screen, dark and light: names under `/usr/share` (8 820 in under a second) and `/` (streaming, the limit, Escape: CPU 0), contents with the real `rg`, Recent from a sample, each grouping in the list and the icon view, at 5120 px, 1300, 700 and 560 px. 100 MB, 0 % idle with results shown.

Not checked: groups in the column view on screen; a search on a mount that hangs; a window without `rg`.

## Task 16: Volumes in the window

Decisions
- **What is listed** (`ui/devices.rs`, `devices`; the coordinator's ruling, in place of the brief's rule): the file system at `/` first, called by its label or else "System", without ⏏ (it carries no volume, so nothing can be done to it); UDisks2's volumes without those with `in_use_by_system`, the removable ones first, then the computer's own (`HintSystem`), mounted or not, locked or not; then the mounts of mountinfo that these do not have. Without UDisks2 `/` and the latter. The other mounts the system uses (`/home`, `/boot`) are not listed.
- When a mount point of the listed devices is no longer among them, panes in any tab with a folder or a search under it go Home ("backup is no longer mounted"). UDisks2 failing to answer for a moment moves nobody: such a mount is in mountinfo's list too. If the mount point's folder is reported gone first, `App::gone` goes Home as well, not to `/run/media/matt`.
- **A volume is busy with its whole drive**: while one is ejected or mounted, ⏏ and clicks on the others of its drive do nothing. The clicks are taken all the same, so none falls through to the row.
- Why an action failed is said for 8 s (`App::news`), and what follows from a half-done eject (panes leaving, "is gone") is not said in place of it (`App::say_after`).
- Device rows and their ⏏ are known to egui by the volume's id, not by their place in the list.
- After an unmount or eject of the window's own the panes leave at once, so that the status row ends with how it went: "is safe to remove" only for `Done::Ejected`, else "is unmounted".
- A click on an unmounted volume shows it once mounted, if the pane still has the focus and the same place; else "backup is mounted" is all. Ctrl or the middle button: a tab. While something is done to a volume the right of the status row says so ("Ejecting backup…") in place of the free space, and its ⏏ and clicks do nothing.
- Changes are looked at 300 ms after the first of a burst (not after the last: a steady stream would never be looked at).
- **`free` is asked on a thread for each path**, not on the worker as the plan had it: one mount that hangs would else keep every other's answer. A path that is being asked is not asked again.
- The free space is asked when the pane's folder changes or is listed again, and with the sidebar. In Recent and the Trash there is none.
- ⏏ says "Unmount" where the drive can neither eject nor power off.
- Recent's order has no folders first. "Sort by" ends with "Used" in Recent and "Deleted" in the Trash; that key begins with the latest, from the column's header too.

Interfaces
- `Cmd::{OpenVolume { id, tab }, Eject(id)}`. `App::devices: Devices`; `Devices::start` is called in `App::new` only, so a test's window knows no volumes, and its `act` (a stand-in's place) refuses.
- `rustop-common`: `dialog::files::place_row` has a last argument, the room after the name.
- `worker::free` is gone: `volumes::free`.

For the merge
- **When a job ends: `self.ask(Req::Sidebar)`.** That has the free space of the status row and the bars asked again. Only the folder shown being listed again does it by itself.
- `App::space_left` takes its room off the status row before `status::show` is called, which is unchanged.

Limits
- `shortcut:` a locked volume only says "is locked"; the unlock sheet belongs in `App::open_volume`. (since changed: a locked volume asks for its password in a sheet.)
- A mount UDisks2 does not know (sshfs, NFS) appears and goes only when the window gets the focus.
- A volume mounted elsewhere (`/srv`, `~/disk`) is `in_use_by_system`, so it is not listed, and a pane on it stays on the empty folder when it is unmounted.
- Closing the window while it ejects: the call that runs is finished by UDisks2, those after it (eject, power off) are not made.

Looked at off screen, dark and light: the real list (System, and a locked partition of a fixed disk) and its free space; ⏏, bars, a locked and an unmounted volume, their hover texts and an unplugging, from a stand-in for UDisks2 on a bus of its own that only lists; 700×500, 1100×700 and tiled at 5120 px. 0 % idle.

Not checked: **no `Mount`, `Unmount`, `Unlock`, `Lock`, `Eject` or `PowerOff` was called, and no device was clicked on screen**: what a click does is tested with canned answers. A real stick, polkit's question, a mount that hangs.

Also changed: the watcher (`watch.rs`)
- **A folder put in another's place is reported.** When `set` found another folder at a watched path, what was still to be told of the old one was dropped with its watch, so `rm -rf build && mkdir build` right after a reading could leave the old entries on screen. The new one now counts as changed.
- `Watcher::in_place` (tests only): `Window::settle` waits for it, since a change before the watch is there is told by nothing.

## Task 9: The operations in the window

Decisions
- **Where the state is.** `App::{jobs, undo, redo}`; the name being changed is the pane's (`Pane::renaming`, as `filtering` is), so every view gets it with the pane and no view's signature changed.
- **A job has a row only after 300 ms**, or once it is paused or has ended with something to say: a rename would make the strip flash.
- **Repaints.** The engine now wakes the window for progress at most every 250 ms (it was 100), and a clock of 250 ms covers a job that reports nothing, so a running job draws about four frames a second. None while every job is paused or waits for an answer. The shared bar pulses at its own rate while a running job's total is not counted yet; it stands still while the job waits.
- **A job's end.** What it made is selected in every pane, of any tab, that shows its folder. The panes of the tab shown are read again at once, without waiting for the watcher. Its inverse goes on the other stack. An undo or redo that was cancelled or refused before it did anything goes back on its own stack, where it was: under whatever was done since, which the next Ctrl+Z undoes first (its row keeps the `Op` and its place for that); one that the user skipped, or that could not trash what it was to, is dropped, so that the next Ctrl+Z reaches the operation before it. A new operation empties redo, and an undo that was still running then puts nothing there when it ends.
- **What is said.** `Op::past` ("Copied 3 items", the count being what was asked for, not what got there), with "Undo: " or "Redo: " before it, " · 2 replaced, which Undo does not bring back", " · 1 left out". A cancelled job says what it had replaced by then, too. A job that put nothing anywhere because the user skipped it says nothing. A rename that failed says so at its field, not in the strip. After the user's own operation that can be undone the line ends in "· Undo", a link that runs `Cmd::Undo` (`App::offers_undo`, `status::show(ui, pane, said, undo, cmds)`).
- **Undo and Redo run one at a time**: while one runs, the key says "Still busy with the last one". An undo's `NoTrash` is answered Skip for all by the window, the status row says "Undo could not move “x” to Trash: its file system has no Trash", and the row stays in the strip like any job with something left out.
- **Sheets** are `egui::Modal`: it dims, and takes the pointer and Tab from what is under it. What it does not do is done here: `App::keys` does nothing under a sheet, the views get no keys, a widget under it that has the keyboard loses it each frame (the path field asks for it by itself), and a held press on Back or Forward opens no history. A click beside the sheet does nothing: only its buttons, Escape (the first button, which gives up: for a job's question that is Cancel, the job's) and Enter.
- **Enter** is the outlined button unless Tab reached another, and never the one that cannot be taken back: Skip for a conflict and for what has no Trash, Retry for a failure, Cancel in Delete's confirmation, Move to Trash in its own (it is undone), Keep working when closing. Tab goes through a sheet's buttons from the right, as in rustop-dialog (`button_row`).
- **Each sheet is another to egui** (its id has a count), nothing has the keyboard when it comes, and for its first 0.4 s (by egui's clock, `sheets::GRACE`) no click or key answers it, nor a press that began then and is let go later; a key that is held down never does. So the button Tab reached in one question, the second click of a double click, and a held Enter are nothing to the next question. Tests that answer a sheet let that moment pass first (`ready` in `ui/tests/ops.rs`).
- **"For all the rest" is for the rest of its own kind** (the engine, `ops/run.rs`): merging folders is a kind of its own, so "Merge, for all the rest" replaces no file, and a file's "Replace, for all the rest" merges no folder. `Question::Conflict` also has `mixed` (a file against a folder, where the engine can only leave the thing out): the sheet offers no Replace then.
- **One sheet at a time**: a job that asks waits behind a confirmation; the question about closing takes a job's question's place, which comes back with Keep working.
- **Closing.** A close asked of the window while jobs run is refused (`CancelClose`) and asked about. "Stop them and close" cancels each job and closes when all have ended; no job begins meanwhile (`App::start` answers 0, which is no job's id); a second close request meanwhile closes at once, so a job that hangs on a dead mount cannot keep the window.
- **New folder, New file**: the name is the first that nothing *listed* has, hidden ones too (`Pane::lists`), not asked of the disk on the UI's thread. Taken after all, the job refuses and says so. A template's copy is named after the template (`Letter 2.txt`).
- **Renaming.** A name is checked against the listing, too; one taken since then is the job's conflict to ask about. A name left as it is shown is left alone, also one that is no text, of which the field has only a likeness. "The next item" is the one after it in the order as it was when Tab was pressed; the list may be in another order once the name is changed. "Taken" goes by the whole path (`Pane::lists`), since what a search found can have one name in many folders. With a name that cannot be, the field keeps the keyboard and is brought back into view.
  - **One name is typed at a time in the whole window**: an item's, in whichever pane and tab, or a bookmark's. Everything that begins one asks `App::name_waits` first: F2 and the menu's Rename, New folder, New file, Rename on a bookmark. While a field waits whose text is not the name its owner has, a second is not begun: the waiting field is shown (its tab activated, its pane focused, its row scrolled into view, the filter taken away or hidden files shown if one of them hides it; a bookmark's row scrolled into view in the sidebar) and has the keyboard, and the status row says "A name is being typed. Press Enter to give the name, or Escape to leave it", which is then true. Asked for the very name that waits (F2 on its item), its field gets the keyboard and keeps its text, and nothing is said. A field whose text is unchanged is simply replaced by the new one; one that a job is giving already, or whose item is gone, refuses nothing. What New folder made is not put into rename in place of a name begun meanwhile.
  - **A name is given by exactly three events, and by nothing else: Enter in the field; Tab or Shift+Tab in the field (give it and go on to the next item); a pointer press outside the field, while the field has the keyboard at the moment of the press.** It is decided from those events (`rename::does`, with its table test), never inferred from the field no longer having the keyboard. Enter and Tab count as fresh presses only: held down they do nothing (egui marks the repeats from the keys it knows to be down), so an Enter that answered a sheet gives no name. Tab with Ctrl or Alt is not the field's. The field is told not to let go of the keyboard at Enter (`return_key(None)`): what Enter does is for `does` to say.
  - **"Has the keyboard"** is: the field was egui's focused widget as the frame before ended, and the window had the keyboard then (`rename::frame_ends`, from `InputState::focused`): a command, a press or egui may take it before the field is drawn. A key needs besides that nothing took it in this frame before the field is drawn. After a `WindowFocused` event nothing more in that frame is the field's: the click that brings the window back gives no name, nor does a press while another window has the keyboard.
  - **Whatever else takes the keyboard leaves the field waiting with its text**: a command, F6, Ctrl+L, Ctrl+I, a sheet, a menu, the row leaving view, another tab, the window losing the focus, another widget asking for it. A waiting field is not given by clicks elsewhere; a click in it gives it the keyboard back. **Escape gives a name up only if its field has the keyboard** (`App::give_up_name`); elsewhere Escape is the filter's, the path field's or the selection's, and the name stays. Going to another folder gives it up; so does closing its tab or pane, and for a bookmark's, hiding the sidebar or the bookmark going away.
  - **While a menu is open the keys are the menu's**: as one opens, a field that has the keyboard lets go of it (`App::names_frame_ends`), or it would keep the arrows, Enter and the letters from the menu. Shift+F10 while typing, Down, Enter chooses in the menu (Rename, which is under way: the text stays).
  - **The field takes the keyboard back by itself** only from nothing, and only where the user did not turn away from it (`Renaming::covered`; `rename::take_keyboard` is the one place): a new field, one with an error, one a refused command points to, and one that had the keyboard when a sheet or a menu came over it or its row left the view, once that is over. A press in between ends it, and then it waits for a click in it; a press on a sheet is the sheet's and does not. An item's field also needs its pane to have the focus. Out of view the field is drawn out of sight and keeps the keyboard; a key in it brings it back and gives nothing. One whose row left the view while it had the keyboard takes it back from nothing also while it is still out of view (it used to wait until it was seen again): after a sheet or a menu over it, the next key would else be a command to whatever is selected.
  - **There is one field**, `rename::name_field`, for an item's name and a bookmark's: the same decision, the same `take_keyboard`, the same behaviour under a sheet, under a menu and out of view. `rename::field` (an item's: where its name is drawn, `Cmd::Renamed`) and `ui/sidebar.rs` (a bookmark's: its row, and writing the label; Tab gives it too, a name left as it was writes nothing) say only where it is (`rename::At`) and what "given" does. `pane::Renaming` is the state of either, with `was`, the name when it began. A row that is only filtered out keeps its waiting name.
- **Templates** are read as any menu opens: 50 at the most, by name, hidden ones not, a link to a file is one. `XDG_TEMPLATES_DIR` being home itself means there are none.
- **Menus.** The new entries are at the end of each menu (the empty space's New folder after Sort by), to keep the merge with the column view small: whoever orders the menus should put New folder first, as the spec has it. Rename is greyed with several selected. In the Trash none of the commands does anything: what is there is restored or deleted there (Task 12).

Interfaces beyond the plan, or changed
- **`items::Drawn` has `name: Rect`**, where a rename's field goes: **the column view has to set it** (it does not build without). A name in the middle of its item (the grid) is typed in the middle.
- `Cmd::Renamed(isize)` (since Task 10 with the pane's id before it): the field was left (0), or Tab (1) or Shift+Tab (-1) was pressed in it. It gives its pane no focus.
- `App::start(op) -> u64` (the job's id), `App::running()`, `App::confirm(Confirm { title, detail, no, yes, enter_is_yes, then })` with `Then::{Start(Op), Close}`: Empty Trash and "open more than ten" can use it with a `Then` of their own. `App::trash` makes the `trash::Roots` of each job; the tests' `Window` has a Trash of its own there, with an empty mount table.
- `ops`: `Op::past()`; **`Job::answer` takes the question away at once**, so `Job::question()` is None from the answer on.
- `worker`: `Req::{Templates, Sides(from, to)}`, `Reply::{Templates, Sides}`, `Side { folder, size, modified }`.
- `Pane::{renaming, lists}`, `pane::Renaming` (since Task 10 a bookmark's too: `Sidebar::renaming`; `Renaming::new`). `rename::{name_field, At, Whose}`, `App::{name_waits, cover_name, names_frame_ends, rename_bookmark}`, `Sidebar::reveal`, `sidebar::field_id`. `jobs::shown(path)`: a name on one line. The commands that start jobs are in `ui/act.rs`; `ui/jobs.rs` has the jobs' life and the strip. `jobs::Row::asks()` is what a job asks the user: never an undo's `NoTrash`.
- `rustop-common`: `places::user_dir(home, text, key)`, which `places` now uses.
- The window's tests of this task are in `ui/tests/ops.rs`, a child of `ui/tests.rs`; `until(w, what, met)` there draws frames until something holds.
- For Task 19: nothing holds off sleep or notifies yet. `App::begin` and `App::finished` are where a job starts and ends.

Limits
- `shortcut:` F2 with several selected does nothing (Task 11). (since changed: Task 11 made it the sheet that renames several.)
- `shortcut:` an undo or redo cancelled part-way: what it had done can be done again, and what was left of it is forgotten; the status row says so ("Undo was cancelled part-way: what is left can no longer be undone").
- `shortcut:` a name that is no text is renamed as the text the field shows: where part of it is kept, the bytes shown as � become that character.
- An undo that is refused every time (its files are gone, say) stays on top of its stack.
- The bar goes by bytes where there are any: a tree of three large files and 150 000 small ones is full after the three. In a row too narrow for all of it the file's name goes first, then the end is cut.
- A field keeps Tab only from the frame after it got the keyboard (egui): a new field asks for that frame at once.

Looked at off screen (release build, Gruvbox dark and Solarized light, floating 900×560, 700×500 and 520×360, tiled 5120 wide): New folder into rename, typing, Tab to the next item; rename in the list and under an icon, with a name that is taken; Duplicate; the item's menu, alone and split; Delete's sheet; Trash, Undo, Redo; a copy of 2.1 GB in three files and 150 000 small ones between two folders (the strip with count, name, speed and time; Pause, 0.0 % CPU while paused, Resume; Cancel half-way with no `.part` left); a folder onto its half copy (the merge sheet, then a file's with both sizes and dates and the newer marked, "For all the rest" with Replace); a file that cannot be read (the failure sheet, Skip, the row that stays with three lines left out, Dismiss); sway's close while a job is paused (the sheet, Stop them and close, nothing half left). After the review: "· Undo" in the status row and a click on it; a folder merged with "For all the rest" ticked (the folder in it merged unasked, the first file in it asked about); Tab to Replace and Enter on one file, then a plain Enter on the next, which skipped it; Shift+Delete then Enter, which left the file; a sheet over a name's field with an error (0.0 % CPU over four seconds, the error not drawn over the sheet, the field typed on in afterwards); a refusal's row ("other can't be copied into itself").

Not checked: a copy on a real disk (the scratch folder is in memory, where 2 GB take under a second; on btrfs a copy is a clone); what has no Trash, on screen (a test has it, with `/dev/shm`); the bar pulsing (the count was done before the row appeared); more jobs at once than fit the strip; a screen scaled other than 1; a touch screen.

## Task 10: The clipboard in the window

Decisions
- **Ctrl+X, C and V are keys like any other**, and what becomes of them in a text field is under "Keys" in Task 3. **No label's text can be marked** (`selectable_labels` is off, set in `App::with`), so with no field focused Ctrl+C is always the files'. One text is on its way into a field at a time: a second Ctrl+V before it came does nothing, and so does one held down.
- A held Ctrl+V pastes files once: egui marks the repeats of a key.
- **What is faint is what the clipboard says was cut**, also by another program or window: `Reply::Clipboard` is the one source, after each change of ours, when the window gets the focus and as a menu opens. `items::interact` lays half the background over those items, so every view has it, the column view too (`Drawn::rect` is what it covers). The set is in egui's data (`clip::cut(ctx)`).
- **What a move of cut files leaves on the clipboard is decided by the disk**, when its job ends (`Req::Release`), and only if the clipboard still holds that cut or what is left of it: files still in their place stay there, cut and faint; with none left it is emptied. A job's `Done::made` does not tell: a folder merged and cancelled counts as made. So a move refused, cancelled, skipped in part or onto itself leaves the rest to paste elsewhere. Pasted again while they are being moved, the status row says so and nothing starts.
- **Paste takes only files that still exist** (looked at by the worker, `clipboard::still_there`; all of them if the disk does not answer in 2 s), and says so if none do. A clipboard that does not answer is told from one without files (`clipboard::get` is a `Result`).
- **A copied folder that is still selected is not pasted into itself** but beside itself, into the folder shown: Ctrl+C, Ctrl+V on a folder makes "sub copy". Any other one selected folder is pasted into.
- In the Trash none of the four does anything. Copy path of a name that is no text is lossy.
- The menus: Paste at the end of the folder's; Cut, Copy, Paste and Copy path at the end of an item's. Whoever orders the menus should move them up.

Findings of Task 9's review, fixed
- A running undo's place on its stack goes down with the rest when the oldest entry is dropped.
- **A name being typed whose row goes out of view is kept, and gives no name to anything.** The field stays alive out of sight with the keyboard: else the next Delete or Enter would be a command to the item. A key goes into the field and brings the row back; Enter and Tab only bring it back. This also holds when the user scrolls it away. If the item is no longer listed, the field goes. When it gets the keyboard and when a name is given is under "Renaming" in Task 9; `rename::take_keyboard` is the one place where the field takes it by itself, and from nothing. F2 and New folder or file take the keyboard from whatever has it as they are asked for (`App::elsewhere`). There is one name in the window at a time ("Renaming" in Task 9), and it need not be in the pane with the focus: **`Cmd::Renamed(pane, step)` says in which pane it was given**.
- A bookmark's name under a sheet is left alone and has the keyboard again afterwards, if it had it before. "For all the rest" takes no click in a sheet's first moment.

Interfaces beyond the plan, or changed
- `ui/clip.rs` (the commands and what is held). `Req::{Clipboard, Hold, HoldText, Paste, Release, Text}`, on a thread of their own; `Reply::{Clipboard, Pasted, Text}`; `clipboard::get_text`, with the limits of `get`; `worker::Held`. `jobs::Row::cut`. `App::selected_outside_trash` (was `to_remove`; since changed: gone, `run_in_trash` comes before every command).
- **In a test build the worker uses `clipboard::fake`**, one for each window: no test reaches the session's clipboard, but for `set_then_get`, which is ignored and refuses to run outside the off-screen shell.

Limits
- With the clipboard's owner frozen, what was asked for is given up after 2 s each, one after the other; the window goes on meanwhile. A field left before its text came (Ctrl+V and at once Enter) does not get it.

Looked at off screen (release build; Gruvbox dark floating 700×500, Solarized light floating and tiled 5120 wide): copy and paste in one folder with the key held 1.5 s (one copy); the five types in `wl-paste`; a cut (faint, in the list and under icons), pasted into a selected folder, the clipboard empty after; `wl-copy --type text/uri-list` pasted; Copy path in `wl-paste`; both menus, Paste greyed with a text on the clipboard; Ctrl+A, C, X, V in the path field; a file cut in one window and pasted in a second (another `XDG_RUNTIME_DIR`), no longer in the first; a cut folder refused into itself, and still cut; a half-typed name, the window made lower, Enter (back in view, nothing renamed), Enter again (renamed). With the clipboard keys made here: files offered as `x-special/gnome-copied-files` alone, pasted; Ctrl+V held (one copy); copy, cut and paste of text in the path field and paste into the filter's; and with `wl-copy` stopped, letters typed into the path field and a click on an item in the view, both drawn at once while the paste was still waited for. After the review: a half-typed name scrolled away and found again by the filter, which kept the keyboard until Enter; a click on the preview's name, an arrow, Ctrl+C (the files); Ctrl+V and Tab in a name with `wl-copy` stopped (the next name untouched); a cut folder merged and cancelled at its first file (still cut and faint).

Not checked: the clipboard keys in a sheet's field (no sheet has one yet); Dolphin, Nautilus or Thunar; an XWayland program; a keyboard layout without Latin letters; on screen, the bookmark's name under a sheet, the early click on the box and the undo's place (tests only).

## The merge of the two lines of work

Tasks 9 and 10 (branch `file-explorer`) and Tasks 14, 15 and 16 (branch `file-explorer-ops`) were built side by side from `ce39420` and merged here. The sections above stand as they were written; where one says "for the merge", this is what came of it.

What conflicted, and how it was settled
- **`cmd.rs`, `pane.rs`, `main.rs`, `worker.rs`, the ledger**: two blocks at the end of the same list, and both stay: the commands and their keys, the pane's fields (`renaming` after the columns' and the search's), `mod look` beside `mod names` without its `allow`, the worker's imports. `worker.rs` also got `OsStrExt` back, which one side no longer needed and the other came to need: git saw no conflict there, the compiler did.
- **`ui/menu.rs`**: both menus have both sides' entries; their order is under "Menus" below.
- **`ui/mod.rs`**: the modules, fields and commands of both. `say` sets how long the news stays and takes "· Undo" away. `escape` gives up the name whose field has the keyboard, then closes the path field, then the search field (so since the second merge, below; at the first it closed the search field first and gave up the focused pane's name). The frame: the jobs' strip is split off the middle before the toolbar is drawn, `space_left` takes the free space's room off the status row before `status::show(ui, pane, said, undo, cmds)`, and the sheet is drawn before `drawn`.
- **`ui/tests.rs`**: `the_menus` expects what both sides added. The tests' count is 364 at the merge: 324 and 317, less the 277 they share.
- `ui/columns.rs` did not conflict and did not build: `Drawn::name` is the room the name has in its row, as in the list.

Decisions: what each side left for the other
- **A name in the columns.** The field is its column's, as `Pane::renaming` is the pane's: `renamed` and `rename_ended` look in the columns too (`Pane::part_mut`). When it is given is the one rule ("Renaming" in Task 9); what that took in the columns is under "The one field for a name, merged" below. (At the first merge `App::columns` gave the name itself on a press in another column. That is gone: it gave one that waited, too.)
- **A click that leads elsewhere gives the name first.** By the rule it is a press outside the field while that has the keyboard, so the field gives the name at the press. `Cmd::Renamed` is still run before the other commands of its frame: a press and its release can come in one frame, and the crumb is drawn before the field.
- **A sheet is over Quick Look.** With Quick Look open the sheet is drawn first, and `look` leaves the keys alone while there is one: Escape and Enter are the sheet's, the arrows and Space nobody's. A sheet is drawn once a frame, also in the frame in which Quick Look closes itself. Under Quick Look what a job makes is not selected in the pane it looks into: it would show that in place of what was looked at.
- **When a job ends** the sidebar is asked again (the free space, the devices' bars); every pane's folders are read again but not Recent, whose file knows a renamed item by its old name and would lose it.
- **Panes by place.** What a job made is selected in the column that shows its folder (`Pane::column`), in any pane. Beside the focused column nothing is selected, by the columns' own rule: there it gets the focus, so Right goes to it. In a column on the way to the focused one the next folder of the way stays selected.
- **A search's results and Recent follow the jobs** without being read again: `Req::Became` has the worker look at the paths a job took from their places (`Op::takes`: a move's, a trash's, a delete's), at where a move really put them (its inverse knows, also after "Keep both") and at what it made; `Pane::became` drops what is gone, lists what moved by its new path in its old place, still selected, and puts back what was dropped so and is there again, where it stood (`Pane::taken`): Undo of a trash brings the result back. Only panes that show a search or Recent are told, and nothing is asked if there are none.
- **The clipboard keys** reach the search field and a filter by `App::field_clip`, as every field: nothing had to change, and tests have it.
- **The unlock sheet** (`ui/sheets/unlock.rs`, `Sheet::Unlock`). A click on a locked volume opens it: the name, a password field, Cancel and Unlock. Unlock is off while the field is empty, and `Unlock::sent` gives nothing for an empty one, so none is ever sent. Enter in the field is Unlock, Escape is Cancel. The field has the keyboard whenever no button has it. Sent, the sheet stays and says "Unlocking…" until `App::acted` hears of it: unlocked, it goes and the volume is shown as one that was clicked (`Goal`); else UDisks2's words are in the sheet, not in the status row, and the field is empty. Given up while UDisks2 still has it, what comes of it is said in the status row.
- **A password** is drawn as dots, cannot be copied or cut out of the field (egui), can be pasted the program's own way, is written and said nowhere, is kept out of egui's undo (cleared each frame), and its own memory is overwritten when it is sent or given up: `volumes::wipe`, in `Unlock`'s and in `Act`'s drop. The text has room for 255 letters from the start, so it never moves and leaves a copy.
- **Menus.** Each has its parts in one order, with a line between those that have anything in them (`menu::parts`): what opens and leads somewhere; the clipboard; what changes a thing; what removes it; the rest. On empty space: New folder, New file ▸ | Paste | Select all | Sort by, Group by. On an item: Open, Open in new tab, Open in the other pane, Open containing folder, Quick Look | Cut, Copy, Paste, Copy path | Rename, Duplicate, Make link, Copy and Move to the other pane | Move to Trash, Delete… | Add to bookmarks. ⋯: New tab, Split view, Reload, Search… | New folder, New file ▸ | Undo, Redo | Select all, Invert selection, Select matching… | Sort by, Group by, Show hidden files, Filter… | Sidebar, Preview pane | Add to bookmarks. Nothing was renamed. In a search and in Recent, as each side had it for its own: nothing is made (no New folder, New file, Duplicate, Make link; Paste only into a selected folder), and what is found can be renamed, cut, copied, trashed and deleted. In the Trash an item has only Open and Quick Look.
- **`Cmd::Open` in Quick Look** on a file still only closes it: opening files is Task 13's.

Interfaces
- `Pane::{part_mut, became}`; `Op::takes`; `Req::Became`, `Reply::Became`; `sheets::{Unlock, buttons_if}`, `App::open` is `pub(super)`; `volumes::wipe`, `Act` has a `Drop`, so a match that binds its password matches `&act`; `devices::Goal` is `Clone`; `App::unlock`.
- The tests of the merge are in `ui/tests/merged.rs`; the unlock sheet's are with the devices'.

Tests whose expectation changed
- `the_menus`: the entries of both sides, in the new order; `Sort by` is found by its name, not as the first entry. `new_files_are_empty_or_a_template_s_copy` and `recent_begins_with_the_last_used_and_can_be_had_so_again` found a submenu by its place in the menu and find it by its name now.
- `a_click_mounts_and_shows_it` ended with a locked volume only saying "is locked": it opens the sheet now, and still asks UDisks2 nothing.

Limits
- `shortcut:` none new. Task 16's on the locked volume is gone.
- What a job made new under a search's folder is not added to its results: only what was there and came back.
- Recent keeps a renamed file by its new name until it is read again (Reload, or coming back to its tab), when it goes: the file of what was used has the old name.
- Copies of a password that egui makes while it handles a key, and the one in the D-Bus message, are freed and not overwritten.
- The ⋯ menu has 24 entries and is about 500 px high: in a window lower than that its end is cut off (at 520×360 after Group by). All of those but Group by have a key. It was 18 and 21 entries on the two sides.
- A sheet's Tab reaches "For all the rest" before the buttons, as on Task 9's side.

Looked at off screen (release build): Gruvbox dark tiled 5120 wide and Solarized light floating 700×500, each: a copy onto a name that is taken with the columns shown (the sheet, Keep both, the new file listed in its column at once and selected after Right); a name changed in the columns, the list and under an icon, Tab to the next; Quick Look with a copy's question arriving over it, the arrows and Space doing nothing under it, the answer, Escape then closing Quick Look; a search, a result to the Trash, Undo, a result renamed; cut in one pane (faint) and pasted in the other, the clipboard empty after, Undo; the Devices list, looked at only; "· Undo" and the free space in one status row. Dark floating 700×500 and light tiled: the name's field and the conflict sheet in the columns. The three menus, dark and light. 104 MB, 0.0 % idle, also with results shown and with a name's field open.

Not checked: **the unlock sheet on screen**: no device may be clicked off screen, so it was only ever drawn in tests, with the stand-in for the device actions; no `Mount`, `Unmount`, `Unlock`, `Lock`, `Eject` or `PowerOff` was called. A real locked volume, a wrong and a right password with UDisks2, polkit's question. Recent on screen. A rename in a column of the pane without the focus in a split tab.

After the review of the merge
- **`Pane::became` goes by one account of each path**: the last said of it, for what is listed and for what is selected. A move that ended beside what was in its way ("Keep both") is told of twice, as planned and as it was; going by the first, the file in the way was the one selected, and Delete took that.
- **What is in a folder follows it**, by its path alone and without asking the disk: found inside a folder that is gone, it goes too (kept in `taken` with the path that went, and back when that is there again); inside one that moved, it is listed under the new path.
- **A key that answers a sheet is nothing else's in that frame** (`App::sheet` takes the frame's keys away when the sheet it drew is gone after it): a button with the keyboard is pressed by Enter or Space without taking the key, and Quick Look, drawn after the sheet, closed on it and opened what it showed.
- **A name that was refused and whose field then goes** with its place or its column is said in the status row: "f.txt was not renamed: “g.txt” is taken" (since the second merge `App::or_say_not_given`, below, which says it of a name that was only half typed, too: around each command but `Renamed` and Escape, and around `Pane::wanted`).
- **The unlock sheet goes when the volume is no longer a locked one** in the list (`sidebar_read`): unlocked, it is listed as what is in it, by another id. If mounting that failed, why is in the status row, for 8 s as any device's failure; the password is not asked for again. An empty list means UDisks2 did not answer, and closes nothing.
- **A password can still be pasted** into the unlock sheet: long ones come from a password manager. Limit: pasted, it passes through the worker's answer (`Reply::Text`, `FieldPaste::text`) and egui's paste event, which are freed and not overwritten, and it is on the clipboard, which is not this program's to empty.
- Not looked at on screen after these: the status row's line for a refused name; they are in tests.

The one field for a name, merged (`b5f4253` into `21626d4`)

The branch `file-explorer` went on from `1f27c63` with the rule of when a name is given, one name in the window at a time, and one field for an item's name and a bookmark's: "Renaming" in Task 9, which is that branch's text and the only account of it. This is what joining it to the columns, Quick Look, search, Recent and the volumes settled.
- **What conflicted**: `escape` (the name whose field has the keyboard is given up first, `give_up_name`, then the path field, then the search field) and the sidebar (the devices' rows of one side, the shared field for a bookmark's name of the other). `ui/rename.rs` merged without a conflict and was not right: see the columns.
- **The columns.** Each column is a `Pane` with a field of its own (`rename::id` of its id). `typed`, `no_names`, `name_of` and `name_waits` look in the columns too; `rename::typed_in(pane)` is the one account of "a name is being typed in this pane". So one name at a time holds across columns, and a second name asked for while one waits in a column beside the focused one gives that column the focus (`Pane::focus_column`) and its field the keyboard.
- **A press in another column** while the field has the keyboard gives the name as any press outside it does: the field says so (`Cmd::Renamed`), and `App::columns` only runs that command before `focus_column`, which swaps the two columns' ids. `App::columns` gives no name by itself any more.
- **A click in a field that waits in a column beside the focused one** gives that column the focus: the column's focus follows the keyboard, as the pane's does. The field is another to egui after the swap: `rename::follow` hands the caret over, and the field takes the keyboard by itself once the click is over (`Renaming::covered`), since egui takes it at a click's end from a field that the click did not begin in. A command that gives another column the focus (Alt+Up) leaves the field waiting, like any command.
- **Going to another folder gives a name up, and the status row says so if it was another name than the item has**: "f.txt was not renamed", with why if it was refused ("f.txt was not renamed: “g.txt” is taken"). `App::or_say_not_given` is around every way a pane leaves its folder or goes (the list is under "After the review of this merge" below), and around `Pane::wanted`: a column that goes with a name in it is going to another folder. A refused name whose tab is no longer shown is said too (a click on another tab); one that only waits in another tab is not, it waits on. `App::refused` and `say_refused` of the first merge, which knew refused names only, are gone.
- **`Cmd::Renamed` first** among a frame's commands stays, for a press and its release in one frame.
- **A sheet that goes takes the keyboard of its widgets with it** (`App::sheet`, however it went), and a frame follows at once. The unlock sheet's password field kept the keyboard for a frame after the sheet, and a name's field under it took it back only with the next key, which was lost to the view. Quick Look needed nothing: over a name being typed it is opened only from a menu, which has the field wait already, and Space in the field is a letter.
- **The search field and the filters** take the keyboard by their keys (Ctrl+F, Ctrl+I) and by a click, as the path field does. By a key the name waits; a click is a press outside the field and gives it. A search that then begins is another place: the name is given up, and said.
- **Among a search's results and in Recent** nothing had to change: the rule is the pane's, and "taken" goes by the whole path (`Pane::lists`). Tests have it now.
- **A new field starts from an empty `TextEditState`**: egui kept the one before under the same id, and Ctrl+Z in a second name's field brought back text of the first.
- **The error under a field** is under what is seen of it: in the columns the field's left can be scrolled out of view, and the words lay over the sidebar.

Interfaces
- `rename::follow`, `App::{or_say_not_given, obey}`; `App::{refused, say_refused}` are gone. `ops::{typed, down_to, TYPED}` and `search::recent` are for the other test files too.

Tests
- (As it was before the review; after it, below.) 392 at the merge commit: 381 and 328, less the 315 they share, and less two of the 381 that the branch `file-explorer` had itself replaced since (`a_click_that_brings_the_focus_to_a_waiting_name_s_pane_does_not_give_the_name` by `clicks_into_a_waiting_name_s_pane_do_not_give_the_name`, `a_name_is_given_in_its_own_pane_only` by `a_second_name_is_refused_across_panes_and_tabs_and_the_first_is_shown`). 400 with the 8 new ones: six in `ui/tests/merged.rs`, one with the devices', one in `ui/tests/ops.rs`.
- Changed: `an_open_menu_has_the_keys_and_none_of_them_gives_the_name` pressed Down once for Rename, the first entry of an item's menu on its own side. In the merged menu the first that is on is Quick Look, so it goes down to Rename by its name (`ops::down_to`). `places_that_are_no_folder_have_a_view_and_an_order_of_their_own` has its stand-in for the worker (`search::recent`) outside the test, for the other one that needs it.

Limits
- `shortcut:` a drag that begins with the press that gives a waiting field's column the focus selects nothing in the field, which is another to egui at once (`rename::follow`).
- A field in a column beside the focused one takes the keyboard only by a click in it, as one in the pane without the focus does.
- A name that waits is not given up when its item is selected away in a column that stays: only when its column goes.

Looked at off screen (release build): Gruvbox dark tiled 5120 wide: a name in the list (Tab to the next, Enter), under an icon (a press beside it), in a column (Tab to the next, a press in another column, which gave it and then selected there); a name left waiting in a column, the focus in the column before it, Ctrl+Shift+N (no folder, the name's column focused, what is typed next in its field, the status row's line); a crumb clicked while typing in a column; a waiting name's column dropped ("col.txt was not renamed"). Solarized light floating 700×500: a bookmark's name typed and F2 on an item (refused, the line, the next letter in the bookmark's field), Enter; a name typed and a crumb clicked; a taken name and a crumb ("one.txt was not renamed: “two.txt” is taken"); in the columns a taken name's error under the field, the field left waiting beside the focused column and half scrolled out of view (the error under what is seen of it), a click into it (its column focused, the letter in it), Escape. Gruvbox dark floating 700×500: a name in a column and in the list. Solarized light tiled: F2, Ctrl+Z, a letter (the second name's own text). 103 MB, 0.0 % idle with a name waiting in a column.

Not checked on screen: a name under Quick Look and under the unlock sheet (no device may be clicked off screen: both are in tests, with the stand-in for the device actions; no `Mount`, `Unmount`, `Unlock`, `Lock`, `Eject` or `PowerOff` was called and no device entry or ⏏ clicked), a name among a search's results and in Recent, a click on another tab or a sidebar place while typing, a split tab with columns. A name's field that has the keyboard and is not under the pointer has no outline, in every view (the one that waits has): that is the shared field's look, left as it was.

After the review of this merge
- **"In the field" is in what is seen of it** (`Response::interact_rect`; `rename::inside`). Columns scroll sideways, and a field's end can lie under the other pane of a split tab or under the sidebar: a press there is one on that, outside the field, and gives the name. It took the whole rectangle, and such a press left the name waiting.
- **The mouse's side buttons are done with the frame's commands**, not with the keys' before the window is drawn (`App::keys` answers them): Back or Forward is a press outside the field and a click that leads elsewhere, so the field sees it first and `Cmd::Renamed` is run before it. Before, the folder was left first and the name with it.
- **Among results a name follows its item** (`Pane::became`): where a job moves an entry, also one in a folder that moved, `Renaming::path` and `then` move with it, as what is selected does. Before, Tab from a folder's name to a result inside it opened a field that vanished when the worker told of the move, and Undo of a folder's rename dropped a name that waited in it.
- **Every way a pane leaves its folder says what was not renamed**: a command of the keys, of the drawn window, of Quick Look (Enter on a folder) and one that the search field has pending when the keyboard leaves it (`App::obey`); Escape that leaves a search (Escape that gives the name up says nothing); the worker's answer to a typed path (`found`) and its word that the folder is gone (`gone`); a volume that is mounted and shown, and a mount that went away (`acted`, `leave`). What the way itself says comes first: "stick is no longer mounted · f.txt was not renamed", "sub is gone · f.txt was not renamed".
- **In whatever tab**: a tab that is closed behind the one shown says so of the name that waited in it. There is one name in the window, so "is one still typed" is asked of the window, not of a path (which a job may have moved).
- **Tests**: 413. `a_name_in_a_column_follows_the_one_rule` was one test of ten steps that built on each other; it is four that stand alone (`a_name_in_a_column_is_given_by_its_keys`, `a_name_that_waits_in_a_column_is_given_by_no_press_and_lets_no_other_begin`, `a_click_in_a_name_that_waits_beside_the_focused_column_gives_its_column_the_focus`, `a_name_whose_column_goes_is_given_up_and_said_if_it_was_another`), with the same assertions. New: a press on the hidden part of a field in a split tab with columns, the side button, two for a name among results whose folder moves, a typed path, a folder gone, Enter in Quick Look, a search begun or left, a tab closed behind the one shown (`ui/tests/merged.rs`), and a volume mounted and a mount gone (with the devices').
- Limit: a file that another program takes away while half a name is typed for it loses its field as before, with nothing said: nothing was left, and there is nothing to rename.
- Looked at off screen after this: Solarized light floating 700×500, a name typed and the mouse's Back button pressed beside the field (given, then back).

## Task 11: Renaming several, and selecting by pattern, in the window

Decisions
- **`Op::Rename(pairs)`, an operation of its own and not `Op::Move`** (the brief had the latter). `rename::order` overwrites nothing only as long as every earlier pair succeeds, so this one asks nothing: whatever would be a question ends the job (`Run::stops`), with "Renaming stopped at “c”: “d” is taken" in `Done::refused`; the status row and the strip add "12 of 500 were renamed". What was renamed so far stays so and is one undo. It never falls back to copying (`EXDEV`, as an overlay's folders give), which could stop inside a folder. Its inverse is an `Op::Rename` too: an undo or a redo that is stopped has the same danger, and stops the same way.
- **Nothing is left under a temporary name.** Ended early in a ring, by a failure or a cancel (closing the window is one), the job takes the ring's steps back, the last first (`Run::take_back`): what stays renamed is whole rings, and of a chain the links done by then, which leave no temporary name. If a step cannot be taken back (its old name was taken meanwhile), the message begins "“a” is now called “a 2”", the job's row stays, and a window that was closing stays open to say it.
- **An undo or a redo that stops part-way is gone on with**: the pairs not come to (`Done::stopped`, `Stopped::rest`) stay on its stack where the whole was, and what was done goes on the other. The status row: "1 of 3 were put back, 2 left to undo". (After a new operation a stopped redo keeps nothing, as any redo.)
- An item that goes through a temporary name (a ring) is counted once in the title, and `Done::made` has only where things are at the end. Progress still counts the extra step.
- **The sheet** (`ui/sheets/rename_many.rs`): F2, or Rename… in the menu, with several selected. The items are numbered in the order they are listed. The names are made again only when the rule or the listing changes, and compared with what the pane lists, not with the disk. The first clash is scrolled into view; the line under the list says how many there are and why. What was typed for one rule is kept while another is shown. Digits begins as long as the count is.
- **Rename asks the worker** (`Req::Names`, by the sheet's number): is anything at a new name (`symlink_metadata`, so broken links too), is every item still there, and in which order. If something is in the way the sheet stays and marks it; items that are gone (the system says there is no such file) are left out, which the sheet says, and Rename is to be pressed again; what cannot be looked at is said with the system's reason. A name taken between that and the job stops the job.
- **Enter** in a text field is the outlined button, held down it is not; in Start at and Digits it gives the number and renames.
- While a name is being typed in place, the sheet and New folder with selection are refused as F2 is (`name_waits`).
- **New folder with selection** is two jobs, so **Undo twice** (three times once the folder has been given a name): the folder, then the move into it; the name is typed only when the move has ended, since that goes by the folder's path. It is offered for one item too, and only where there is a folder.
- **Select matching…** selects by the filter's rule, and says "3 items selected" or "No name matches “…”" (nothing is selected then). It has no key.
- **Menus**: Rename… and New folder with selection are among what changes a thing in an item's menu; Select matching… is beside Select all in both the folder's menu and ⋯. Rename… is not in ⋯, which has none of the commands on items and is too long already.
- **A search's results after a rename**: names can be passed on among the items (1 to 2, 2 to 3), so the worker does not take what is at an old path for the item that left it if another went there, and `Pane::became` selects the new paths after all the old ones are taken away.

Interfaces
- `Op::Rename`, `Done::stopped`, `ops::Stopped`; `rename::{items, itself}`; `Req::Names`, `Reply::Names`, `worker::Unfit`; `Cmd::NewFolderWithSelection`; `Sheet::{RenameMany, Pattern}`; `sheets::{field, keyboard, unfocus}` for a sheet with text fields; `Pane::paths`; `names::one_line`; `jobs::Row::{fill, filled}`; `App::make` answers with the job's id.

Limits
- `shortcut:` an item renamed together with the folder it is in goes from a search's results until Reload (`jobs::went`).
- `shortcut:` a name that only gets other capitals, where both are one name (FAT, exFAT), is not held for another's (`rename::itself`), but it cannot be given: the job stops and says that.
- A program killed inside a ring (or a window closed a second time while its jobs are being stopped) leaves the temporary name.
- An item in the way that no pane lists (among a search's results) is known only once Rename is pressed.
- The list is not gone through with the keyboard.

Looked at off screen (release build): 30 files by each rule, by the keyboard and by clicks, a clash with a bystander, Undo; a text pasted into a sheet's field from `wl-copy`; a folder that may not be written to; Select matching… with and without a match; New folder with selection, named, and undone in three; the menus. Gruvbox dark at 1100×700, 700×500 and tiled 5120 wide; Solarized light at 700×500, 520×360 and tiled. 0 ticks of CPU in 4 s with the sheet open, 105 MB. After the review: two files that swap their names, and Undo; 60 000 files numbered in the order of their sizes, one great ring, cancelled in the strip: every file under its own name again.

Not checked on screen: the sheet among a search's results and in the columns, a stop half-way by a failure, a file that stays under a temporary name (tests have all but the columns); FAT (tests have a hard link in its place).

## Task 12: The Trash as a place

This is the account of the Trash in the window; what Tasks 7, 8, 9, 10 and the merge say of it ("none of the commands does anything", "Empty Trash will not delete what it belongs to", "`remove` fails on a tree with a folder in it that is not writable") was true until here.

Decisions
- **What is listed**: `path` is the file in the trash, `name` the original's, `origin` the original's whole path (the brief says its folder; the From column and the order by it already take the parent). Nothing is hidden there, whatever its name, or it would be missed. It begins as a list, the last deleted first, folders among the files.
- **Leftovers** (`trash::leftovers`): a file whose info file is missing or broken, and an info file without its file. They are not listed, since nobody knows where they were; the strip says how many there are ("2 more items can't be restored: Empty Trash deletes them too"), Empty Trash counts and deletes them.
- **A trash's `files` and `info` must be its own**: real folders of the user's, on the mount the trash is on; a volume's trash must be one itself. Else a stick with `.Trash-1000/files -> /home/<user>` and a record named `Documents` would have Empty Trash delete the user's own documents. Such a trash is not listed or counted, `put` never moves anything into it (a volume then has no Trash, the home trash fails with the reason), and deleting or restoring an item fails with the reason. The home trash itself may still be a link: that is the user's own doing.
- **What is looked at is what is acted on** (`trash::Held`): the three folders are opened once, checked, and everything after goes by those descriptors (`by_fd`): the item, its record, its line in `directorysizes`, and what `put` moves and where to. So a folder swapped for a link meanwhile leads nowhere, with two exceptions. The home trash's own path may be a link, so a swap of it between the listing and the opening is followed when it leads to a real `files` and `info` of the user's. And a restore that merges into a folder reaches the item's children by path, as every move does (`Run::children`, a `shortcut:`): if the item is swapped while a question stands open, things from elsewhere can be moved into the restore's destination; nothing is destroyed. `remove` also looks before each deletion whether the folders at the path are still those it holds, and fails if not. A restore holds each item's trash when its turn comes, also while a question about it stands open; the questions, the progress and what was left out say the item's path in the Trash (`Run::said`).
- **Empty Trash deletes what was counted.** The worker looks (`Req::ToEmpty`), the sheet has that count, and the operation has those very items (`Op::EmptyTrash(items)`): what comes into the Trash while the question stands stays. An info file that was alone when it was looked at is left if its file is there by then: another program writes the one before it moves the other.
- **Delete there** (Delete and Shift+Delete alike) is `Op::DeleteTrashed(items)`, by `trash::remove`, always asked. Failures are told of by the original's path, not by the name in the Trash.
- **Locked folders** (`trash::enter`): `trash::remove`, and nothing else, gives the user's own folders in the tree the rights it needs: to look through them r and x, and w once the tree is known to have no mount in it. By an open descriptor, after its mount is compared, so never by a link nor in a mount. `Op::Delete` elsewhere still fails there, as `rm -rf` does.
- **Nothing is written through a link**: `rustop_common::write_atomic` makes its temporary file anew, for every program that uses it (a link planted at that name had the file it leads to overwritten), and `directorysizes` is not read through one.
- What is gone already when it is to be deleted is no failure, with the whole Trash gone too (a volume that was pulled out counts so). The info file goes last, and failing to delete it is a failure now.
- **Read-only**: in the Trash, in a trashed folder, in a search of one, and where something in a trash is among what is selected in a search or in Recent, `App::run_in_trash` answers for New folder, New file, New folder with selection, Rename, Duplicate, Make link, Move to the other pane, Cut and Paste, and in a trashed folder for Delete too: "What is in the Trash can't be changed: restore it first". The menus have none of them. Copy, Copy path and Copy to the other pane are there; the last gives the name the thing had. Nothing is copied or moved into a trashed folder from the other pane. Whether a folder is trashed is told by its path (`trash::holds`).
- Open on a file says "Restore it to open it". A trashed folder opens by its real path, with Trash marked in the sidebar; when it is restored or deleted its pane goes to the Trash.
- **The icon** is full if Empty Trash would delete anything. The home trash's `info` folder is watched, always; the count is also asked at start, when the window gets the focus and when a job ends, and comes with each listing of the Trash.
- The Trash is listed and counted on the thread that counts folders: a volume that hangs holds up the counts, and no folder.
- From is 130 px wide at first (it was 220): with Deleted beside it in a window 700 wide.

Interfaces beyond the plan, or changed
- `Cmd::{Restore, EmptyTrash}`; `Op::EmptyTrash` has its items, `Op::DeleteTrashed`; `Req::{InTrash, ToEmpty}`, `Reply::{InTrash, ToEmpty}`; `trash::{Item::of, Item::entry, leftovers, everything, holds, Roots::of}`. `ui/trashed.rs` has the strip and the commands. `sidebar::show` is told whether the Trash is full.
- **`trash::Roots::of(&roots)` is where a window's trashes are**, in place of `App::trash`: in a test build it is always `Trash` beside the window's own folders, so no test of the window or the worker can reach the real one.
- `App::selected_outside_trash` is gone: `run_in_trash` comes before every command. **A command that changes files, or opens them, has to be added there** (Open with, Compress, Extract, Properties, drag and drop), and a target to `is_trashed`.
- **`volumes::mount_table` is the one place that reads the table of mounts** (the trashes, the sidebar's mounts, the thumbnails' network check). `FILE_EXPLORER_MOUNTS` names a file to read in its place; `dev/offscreen.sh` sets it to `/dev/null`, so that no real volume's trash can be reached from there: Empty Trash has only the scratch home's, and a file on another file system than that home has no Trash. What UDisks2 lists in Devices is still the computer's own.
- `rename`: a ring is told from one done before it that had the same temporary name (`Run::take_back`, and the name in the message).

Limits
- `shortcut:` other volumes' trashes are not watched, nor a home trash that is not there yet; a trash reached by a link is not known for one (`trash::holds`).
- Copy and then Paste gives a trashed file the name it has in the Trash ("a 2.txt" for the second of a name).
- After Empty Trash, Undo of an earlier Move to Trash still tries: it asks about each file that is gone.
- An item restored by another program while a sheet asks about it, and another of the same name trashed since, would be taken for it.

Looked at off screen (release build), with a Trash of its own: files trashed from two folders, Undo, trashed again; the full and the empty icon; the Trash with two of one name and a stray file; the item's menu; Restore from it, Restore by the button onto a name that is taken (the sheet, cancelled); a trashed folder, Delete refused in it; Enter on a file; Delete and its sheet; the icon view; Empty Trash with a tree that has 555 folders in it. Gruvbox dark floating 1000×600, 700×500 and tiled 5120 wide; Solarized light floating 700×500. 0 ticks of CPU in 4 s, 104 MB. After the review, with `FILE_EXPLORER_MOUNTS=/dev/null`: Empty Trash, and a file on another file system, which is asked about as having no Trash.

Not checked: a real volume's own trash in the window (tests have one, by a made-up mount table, in `trash.rs`); a mount inside a trashed folder on screen (tests have it); other programs' view of the Trash (Dolphin, Nautilus); on screen, Keep both and Replace of a restore, a failure while emptying, the menu of the empty space and the split view (tests have all but Replace in the window).

## Task 17: Properties, permissions and archives in the window

Decisions: Properties
- What all of a selection come to (`All`) is worked out when the facts come, not in every frame.
- **Alt+Enter, and last in an item's and a folder's menu**, for what is selected or, with nothing selected, the folder shown (in the Trash, in Recent and in a search: nothing then). Not in ⋯, which is too long already. The name is shown, not edited: renaming stays F2.
- **`properties.rs` reads on a thread of the sheet's own** (`Reader`): each thing anew, one's type by its first bytes where its name does not tell, a link's target, what is mounted there; then the size, by `look::sum`, which now takes several things. The thread ends at the next file once the sheet is gone. Until it has answered the sheet shows what was listed, and takes no click on a box.
- **Several things** are counted with what is in the folders among them; a file with several names counts once. A link counts as itself; one link alone shows no size.
- **Permissions.** Nine boxes; a mixed one goes mixed, set, cleared, mixed. Apply changes only the bits that were clicked, in those the sheet was opened for. **`Op::Chmod` has (path, mask, bits)**, and the job puts the bits into the mode each file has when its turn comes, so what another job or program changed meanwhile stays, setuid, setgid and sticky too; its inverse has the same mask with the bits each had. A box clicked back to what all have is as if it was not clicked. It closes the sheet and is one undo. Enter is Apply while there is something to apply, else Close.
- **Only to be looked at**, with the reason under the boxes: in the Trash; a link (its target's, or none if it leads nowhere); as soon as one of several is not the user's own. Links among several are left out, and that is said.
- **A volume** is a folder on another mount than the one above it (`trash::mount_at`), so it is known also where the table of mounts is not; only the file system's name comes from the table.
- In the Trash: "Was in" and Deleted. A thing inside a trashed folder has its real path as Location.

Decisions: archives
- **Compress…**: one field with the whole name, and a button for each format: picking a format changes the ending, typing an ending picks the format. At first `<the one item's name>.zip` or `Archive.zip`, numbered if the listing has it; a name that is taken after all is the job's question. Among a search's results it is offered if all that is selected is in one folder, and is made there.
- **Extract here** is offered if everything selected is an archive, by `archive::is_archive`; each is a job, beside its archive, with `own_folder: true`.
- `archive::format` takes the longest known ending: `backup.tar.zip` is a zip.
- Compress and Extract here are refused in the Trash (`run_in_trash`); Apply is not there at all.

Interfaces
- `Cmd::{Properties, Compress, ExtractHere}` (no `ExtractTo` yet); `Sheet::{Properties, Compress}`; `App::packs()` (what the item's menu offers of archives, worked out once as it opens: `App::packs`, `items::menu_opens`); `look::sum(things, …)`; `mime::{UNKNOWN, kind_as}`; `entry::group`; `trash::own_uid`, `quicklook::sum_lines` for others; `users::Users::groups`.
- **`rustop_common::write_atomic`** has a number of its own in each call's temporary name (`file.<pid>.<n>.tmp`). That a loser no longer removes the winner's temporary file was not enough: each call also removes what is at that name before it makes its own, so two threads could take each other's half-written file away.

Limits
- **Not there yet: "Extract to…" and Properties' "Opens with" with Change…**: they need the folder chooser and the choosing of applications from the other line of work. A `shortcut:` comment stands where each goes (`ui/menu.rs`, `ui/sheets/properties.rs`). (since changed: both are there since the last merge: "Extract to…" asks the folder chooser, and Properties shows what a type opens with and has Change….)
- `shortcut:` several archives are unpacked all at once.
- `mime::sniff` calls a script `application/x-shellscript`, which the MIME database here calls `text/x-shellscript`: a script without an extension shows the bare type and has no description. The other line of work has tests with that name, so it is to be changed after the merge.
- Permissions applied to a folder that is still being copied are replaced by the original's when its copy ends.
- In a search's results the Permissions column shows the old mode after Apply, until Reload.
- An item's menu is about 440 px high, so in a window 360 high its end (Delete…, Properties) is cut off, as ⋯'s is.
- Groups and users are those of /etc/group and /etc/passwd; others show their number.

Looked at off screen (release build): Properties of a file, a script, a link, a broken link, twenty files, `/` counting up (with a made-up table of mounts for its file system), a trashed file; permissions of twenty files changed by clicks, one mixed box left alone, and undone; three files packed in each of the eight formats and unpacked again; 3 GB unpacked and cancelled (no `bsdtar` and no `.part` left); the menus. Gruvbox dark at 700×500 and 700×620, Solarized light at 520×360 (scrolled with the arrows), 700×500 and tiled 5120 wide. With `/` closed while counting, 1 tick of CPU in the next 2 s.

Not checked on screen: the sheets among a search's results and in the columns; a removable volume (no device may be clicked); a file of another user in the window (a test has /etc/hostname); a clash of the archive's name.

## Task 19: A part of the desktop, in the window

Decisions: what others ask for
- **A request is looked at on a worker thread of its own** (`request::look`, `Req::Show`): a path another program names can be on a mount that hangs. Nothing is opened or read, so a pipe is only an item. Paths are cleaned of `..` by their text, as a typed path is.
- `Open` shows a folder itself and anything else selected in its folder, so a later launch sends its paths without looking at them. Items of one folder are one tab.
- **At most 20 folders a request**; the status row says how many more there were. A missing path is said there for 8 s, and opens nothing. The first launch's own paths have the same limit, but a missing one is still a tab with its error, as before.
- A folder that any pane of any tab shows is activated, the pane with it; the first folder asked for ends up shown. To be seen, a selected item takes the filter away and shows hidden files; it is selected also if that tab's listing was older than the item.
- **Under a sheet a request waits** until the sheet is gone: the sheet is about what is shown. Quick Look and an open menu close for it.
- **It waits while anything is typed, too** (`App::types`: a text field has the keyboard, or a name's is about to have it), and the status row says so: shown at once, it took the keyboard, and the next Delete trashed what it had selected. For 0.4 s after it is shown no key does anything (`App::drop_stray_keys`).
- `ShowItemProperties` opens the sheet with entries the worker read, so it does not wait for the listing.
- **The window's process gives itself the focus**, from the thread that heard the request and by its pid: the window's own thread may stand still while it is hidden, and by the app id alone sway would also focus the windows of `--new-window`. (The brief had the later launch do it.)
- **`--service`** listens before there is a window, for 2 s; the window then begins with an empty pane that the first thing asked for takes. `--select` at the first launch goes the same way. Without a call it is Home, also with "Last tabs".
- **A launch never vanishes** (`main::role`). The listener answers each line with `y` once the window has the request, or `n`; the window refuses while it closes and while it asks whether to. A launch that is not told `y` within 4 s tries for the lock once more, and else opens a window of its own, as `--new-window`. A call of FileManager1 gets a D-Bus error then. (A process that only stood still may show it a second time when it goes on.)
- **Ctrl+N** starts the program at the folder shown or searched, else at Home, whatever "A new window shows" says. If it was installed anew meanwhile, it is the new one that is started.

Decisions: jobs
- Sleep is held off only for jobs that take over 0.3 s, from a thread that keeps the request until the last job ends. A paused job, or one that waits for an answer, holds it too.
- **`App::logic` hears of a job's end**: eframe draws no frame for a hidden window, and that is when a notification is wanted. "Focused" is the viewport's.
- **Closed while it is hidden and jobs run**, the window stays and asks once it is seen. If the jobs have ended by then with nothing to say, it closes; and one whose jobs are being stopped closes when they have, hidden or not.
- The notification is "Copied 230 items to Backup", or the job's title with what the status row says if anything was left out or refused. None for a job that was cancelled.

Decisions: settings
- A setting holds for what is open as it is changed: folders first, hidden files, and view and icon size (not in a folder that is remembered with its own).
- The thumbnails are made anew half a second after their settings were changed last, not with each key.
- Only the lines of what a window changed are written, into the file as it is then: a value that makes no sense stays, and two windows do not undo each other's choices. An open window does not see the other's until it is started again. The same for the folders' views.
- **Per-folder views**: a folder with none begins as "View of folders" and "Icon size" say, by name, without groups. Going from column to column keeps the columns.
- Files are written at most once a second, and at once as the window closes (`Saver`, now for any of the three).

Interfaces
- `request::{look, Found, new_window, MOST}`; `ui/session.rs` (`Session`, `App::{wait_for, choose, keep_view}`); `App::new(cc, launch, first, asked, closing)`; `App::properties_of(entries)`; `App::jobs_end`. `Session::new` asks nothing of the desktop; only `App::new` calls `start`, so no test reaches a real portal.
- `Pane::{fresh, set_view, set_zoom, set_folders_first, set_folders_view, folder_view, put_on, reveal_all}`; `Tabs::{show, show_pane, set_look}`; `settings::{Views, FolderView}`; `Settings::save(config, was)`; `Saver::new(write)`.
- The two temporary names in `thumbs.rs` have a number each.

For the merge with the other line of work
- `Cmd::OpenInNewWindow` is to ask for `Req::NewWindow(Some(folder))`; a `shortcut:` comment in `ui/menu.rs` says where its entry goes. (since changed: "Open in new window" is in an item's menu, and asks for it.)
- **"Open with one click" and "Terminal" are saved, and do nothing until then**: what reads them is on that side. (since changed: both do what they say since the last merge.)

For the manual
- The program reads its table of mounts from the file `$FILE_EXPLORER_MOUNTS` names, if that is set (`/dev/null`: no mounts).
- `make install` writes `rustop-mimeapps.list` in the configuration folder only if there is none, and else prints the line to add, or to put in place of the one for folders, unless it is there.

Limits
- `shortcut:` a window that was open while another file manager had `org.freedesktop.FileManager1` does not take the name once that is free: "Show in folder" fails until the window is closed.
- `shortcut:` what is asked for after a path on a mount that hangs waits as long as that does.
- What still waits when the user closes the window is not shown.
- All windows write one session: the last one that changed is the one that comes back.

Looked at off screen, on the test bus: a second launch with two folders; `ShowItems` of an item far down; `--select` from another workspace (the window comes forward); Ctrl+N; `--service` with `ShowItemProperties` and without a call; the settings, dark and light, at 520×360, 700×500, 900×600 and tiled; Tab and Space in them; the terminal's command pasted; a folder's view after a restart; a copy that ended while the window was hidden, with a stand-in portal that got `Inhibit`, `Close` and the notification. 103 MB, 0 ticks in 4 s with the settings open.

Not checked: the real portals (whether `Inhibit` holds off sleep under sway), the real bus and D-Bus starting the program, the key in a session.

## Task 13: Opening in the window

Decisions
- **None of it is the worker's.** Each thing asked runs on a thread of its own (`App::aside`) and tells the window over one channel (`Told`, read by `App::hear_opening` in `receive`): `launch` waits up to 5 s for `gio`, which would hold up the listings, and a dialog waits for a person.
- **`ui/open.rs` has all of it.** `Opening::desktop` is what asks the desktop (`Ask`), the applications for a type, and an application's name. Until `start`, which only `App::new` calls, it refuses everything, as `Devices::act` does: a test can start nothing by accident.
- **One dialog of each kind at a time** (choosing an application, choosing a folder, e-mail, print). Copy to… and Move to… are one kind. Asked for again, the status row says "A dialog for that is open already".
- **Open** gives each application all the files it is the default of, also when they are of several types. What has no default is asked about in the portal's dialog, one file after the other; without a session bus it is `gio open`. A dialog that is cancelled ends it: the rest are not asked about. A default whose entry is not found is named in the status row, and its files are asked about too.
- **More than ten files are asked about first** (Enter is Open there), whichever way they are opened (`open::How`): by default, with one application of the menu (`gio launch` starts one that takes a single file once for each), or with Other….
- **A file in the Trash is not opened**: Enter, a double click and the menu's Open, which is not greyed, say "Restore it to open it". A trashed folder is gone into.
- **The type** is the name's, else the first 512 bytes' (`mime::to_open`). An empty file whose name tells nothing is opened as a text: New file makes such files. A pipe or a device is refused, not read. What could run (the executable bit, a script, a `.desktop` file) is opened like any file.
- **Of several selected, the files are opened and the folders left alone**; folders only: "Folders are opened one at a time".
- **Enter in Quick Look** opens the one shown, not what else is selected.
- **Open with ▸** has the applications that open all that is selected, the first type's default first. Folders have it too (`inode/directory`). It is looked up as the selection's menu opens (`items::menu_opens`), and the search for an earlier menu stops when another opens, or once no application is left that opens all. An application whose entry is not found is not listed.
- **Copy to… and Move to…** take what was selected when they were asked for. The dialog begins in the folder shown, or the one searched.
- **Shift+F4** in a search opens the terminal in the folder searched; in Recent it does nothing.
- E-mail… is there only when all that is selected is files; Print… only for one PDF, by its name.
- **One click** (`Settings::single_click`): the second click of a double click opens nothing more, whatever the first has put under the pointer.
- **The context menu and its submenus scroll** where the window is too low (`menu::scrolled`), and an entry reached with an arrow is brought into view: an item's menu is as high as a window of 500 now. The ⋯ menu is as it was; the same function would do for it.
- **`icons::icon_roots` is a `Vec`** and follows `$XDG_DATA_DIRS` as `app_dirs` does; `/usr/share/icons` is always among them.
- `Pane::became`: a name's field left as it was has the item's new name, in `was` and in the text.
- `a_name_is_changed_in_place` waits with `lists`, not `settle`: a folder that is read again is not `loading`, so `settle` does not wait for it.

Interfaces beyond the plan, or changed
- `Cmd::OpenInNewWindow` is there and does nothing until Task 19; nothing sends it.
- `apps::{open, look_up}`, `mime::to_open`, `sheets::Then::Open(files, how)`, `portal::open_with_chooser` answers whether one was chosen (false: cancelled), `App::open_entries(&[usize])`, `MenuItem::App`, `items::{set_single_click, menu_opens}`, `worker::themes` is `pub(crate)`.

Limits
- `shortcut:` a portal that dies with its dialog open never answers, and that kind of dialog is not opened again by this window. (since changed: review round 1 made the wait end, which lets the kind go; the comment is gone since the round's merge.)
- `shortcut:` of several selected, folders are not opened (each in a tab, say).
- Nothing is said while an application starts. No activation token is passed on, so sway decides whether its window gets the focus.

Looked at off screen (release build, stand-ins for `gio` and the terminals first in `PATH`, a stand-in portal on the test bus): Gruvbox dark floating 700×500 and tiled 5120 wide, Solarized light floating 700×500 and 700×360, tiled (the empty space's menu). A double click; five files of two types (two launches); a file without an application (the portal, with `ask`); Shift+F4; Open with ▸ with its icons, Firefox and Other… clicked; Copy to… held open, Move to… refused meanwhile, then the copy made; E-mail…, Print…; Enter in Quick Look; 16 files asked about and opened; without a bus `gio open`, and the error of Copy to…; the low menu gone through with the arrows. 0.0 % idle, 104 MB.

Not checked: any real application, terminal or portal dialog, on purpose; whether the real portal takes a folder in Other…; a Flatpak application's icon (none is installed here; a test has the folders); one click on screen (tests only).

## Task 18: Drag and drop

Decisions
- **Two files.** `src/dnd.rs` speaks to the compositor and knows nothing of the window; `ui/drag.rs` has the window's part (what is dragged, the targets, what a drop does) and knows nothing of Wayland. The views only say where their targets are (`drag::offer`), and `items::interact` asks for a drag (`Cmd::Drag`).
- **What sway does, seen in the protocol's trace** (`WAYLAND_DEBUG=1`): while a drag is in flight no key reaches any program; when it ends sway gives the window with the keyboard its focus anew (`leave`, `enter`, `drop`, then `modifiers` with the keys held then). So the keys are known twice: as the drag begins (egui's) and right after the drop (ours, from a `wl_keyboard` of our own, waited for up to 100 ms). A window that does not have the keyboard hears nothing: for a drop from another program the keys count only if this window has the focus.
- **The keys.** As it begins: Ctrl narrows what the source allows to copy, Shift to move (so a drag into another window or program does what the key says, though that program sees no key); else copy, move and ask. After the drop: `dnd::decide(keys, same_fs, actions)`, the one account of what a drop into a folder becomes (its table is its test; "After the review" below has the rules). While the drag is held the status row goes by the keys of its start; a key pressed in mid-drag shows only in what the drop does.
- **What the source is told.** A link is a copy to it, a bookmark too, the Trash a move. Where the source allows "ask", that is what is agreed on while the drag is held, and the last word is said after the drop, as the protocol has it for "ask" (`set_actions`, then `finish`). Without "ask" what is agreed on while it is held stands: if the keys after the drop say otherwise, the files are still dealt with by the keys, and the offer is destroyed without `finish`, which the source takes for a drop that was not taken. So a source never hears "move" for what was a copy.
- **A drop is finished at once**, before its job has run, as other file managers do: with a list of URIs the one who takes the drop moves the files. A source that deleted its files itself on hearing "move" would do so before they are moved.
- **A drag's files are read as it enters** (`Event::Files`), not only when it is dropped: whether a drop moves or copies depends on the folder they come from, and the source is to hear that while it can still be agreed on (GTK and Qt sources have no "ask"). Until they are read, and until the worker has said what they meet in the folder under the pointer, nothing new is answered: what was answered before stands. A drop in that moment waits for the worker (`Drags::waiting`).
- **Same file system, and whether a folder can be written to**, is the worker's to say (`Req::Landing(from, to)`, on the previews' thread, since it asks a disk that may hang): the device of the folder that all the dragged things are in against the target's, and `access`. Things from several folders (a search's results) are copied. It is kept for as long as the drag is over the window.
- **Targets**: `Target::{Item, Crumb, Place, Trash, Bookmarks, Tab, Pane}`. **A file among the items is no target of its own, and there the drop goes into the folder shown**, as in Dolphin, Nautilus and Finder: a view full of files would else take drops only in the gaps between them. (The dispatch listed "a file item" among what takes no drop; this reads it as "is not itself dropped on".) The things dragged take nothing, on all of their rows (`Target::Dragged`), nor does a folder among them or anything inside one; nor does the folder they are already in, for a move (a copy onto its empty space makes copies). Recent and a search's results as a whole take nothing; a folder among them does. In the Trash's listing everything is the Trash.
- **The Trash** takes what its source lets be moved, whatever keys are held, and asks first where the command does (`confirm_trash`). Out of the Trash a drag only ever moves (`Cmd::Drag(paths, true)`: it starts as with Shift); it is a plain move, not a restore.
- **The Bookmarks heading** is drawn while a drag is over the window even with no bookmark yet. Of what is dropped on it the worker bookmarks the folders (`Edit::AddFolders`).
- **Held 0.7 s** (egui's clock) over a folder among the items or over a tab that is not shown, it opens: the folder by `Cmd::Go` in its pane, which gets the focus. Once for each time it is held there.
- **What is seen.** Nothing follows the pointer (no icon surface). The dragged items are faint like cut ones; the target is outlined in the accent, 2 px, a view's whole space for its folder; the status row says "Moving 3 items to “sub”", "Copying “a.txt” to “Home”", "Linking … in …", "Moving … to Trash", "Adding … to Bookmarks", or why not ("Nothing can be put into “x”: it can't be written to"), in place of the news and without "· Undo".
- **egui** hears of the release that the compositor never sends, and of the pointer gone, once after `start`; while a drag is over the window, `PointerMoved` once for each place it comes to (an event every frame would have the window drawn for ever), so what is under it is lit as under the pointer. After a drop the pointer is not said to be gone: the compositor says where it is.
- **A press that moved 6 points** on an item's `hit` asks for a drag once (`drag::begins`). An item that was not selected is then, alone. Not under a sheet or Quick Look, where a drop is refused too (`target_at` is None).
- `read_capped` and `write_timed` are `rustop_common::pipe` now (they need only `libc`); woodhouse uses them from there, and `read_capped` takes its time limit.
- The clipboard does not offer the portal's key: `wl-clipboard-rs` wants the bytes as the copy is made (`shortcut:` in `clipboard::set`).

Interfaces beyond the plan, or changed
- `dnd::Event`: `Over` and `Dropped` have `actions` (what the source allows); `Files(paths)` and `LetGo { pos, own }` are new; `Dropped` has `keys: Option<(bool, bool)>` (Ctrl, Shift; None if they did not arrive) and no `own`. `Dnd::{accept, finish}` take `&mut self`. `Dnd::standin(ctx)`, `feed` and `told` (`dnd::Told`) are the tests' stand-in: `App::drags.dnd`.
- `dnd::{Decision, decide}`, `Drop::told`; `DropId(pub(crate) u64)`.
- `Cmd::{Drag(paths, from_trash), DropAs(Option<Drop>)}`; `worker::{Req::Landing, Reply::Landing, Landing, Edit::AddFolders}`, with a thread of the worker's for `Landing` alone; `App::trash_these(paths) -> u64` (`act.rs`), which `Cmd::Trash` and a drop on the Trash both call; `jobs::Row::past` is `pub(super)`.
- `ui/drag.rs`: `Target`, `Drags` (`App::drags`), `offer(ctx, rect, || target)`, `active`, `dragged`, `begins`; `App::{drag, drags_begin, drags_end, target_at, landed, drop_menu, drop_as}`. `drags_end` is called from `App::drawn`.
- `rustop_common::dialog::files::crumbs(ui, parts, opens, each)`: `each` is called with every crumb's response and folder.
- The tests' `Window::draw` calls `raw_input_hook`, as eframe does.

Limits
- `shortcut:` a drop into a folder on a mount that does not answer waits for ever, and its source with it (`drag.rs`).
- `shortcut:` the first seat only (from the spike).
- The keys of a drop from another program are unknown unless this window has the keyboard: then a menu asks, or it is a copy (below).
- Escape does not end a drag: no key arrives while it lasts.
- A drag held over a name that is cut off can show its tooltip.

Looked at off screen (release build, the protocol's trace read after every drag, no error in any): Gruvbox dark floating 900×600, list: a file onto a folder (moved, "· Undo"); Ctrl from the start (copy only offered, copied); Ctrl pressed in mid-drag (asked, then copy said after the drop); Ctrl+Shift (a link); onto a bookmark (the job's conflict sheet, Keep both; no drag starts under the sheet); onto a crumb; split, into the other pane's space and over a file there, alone and with three selected; onto a tab, which was shown after the hold, then into its space; a folder held until it opened; onto the Trash (a file under the off-screen home); a folder onto itself (nothing) and onto the Bookmarks heading. A click right after each, also without moving the pointer. Two windows of the program (another `XDG_RUNTIME_DIR`): a move, and with Ctrl a copy. A GTK 4 stand-in of forty lines as another program: our drag taken by it as `text/uri-list`; its drag (copy and move, no ask) moved by us, and it heard "move". Solarized light floating 700×500: the icon view (a folder that cannot be written to, and one that can), the columns (a folder's row, a column's space). Gruvbox dark tiled 5120 wide and floating 700×500. The window closed by sway: the thread ends, the program exits. 0.0 % idle, 105 MB.

Not checked: the portal's FileTransfer in a drag, in either direction (there is no portal on the test bus; its two functions have their tests); a real application (none was started, on purpose); a drag out of the Trash's listing (the other line of work's), of Recent or of a search's results; Quick Look and a sheet with a drag from another program over them, on screen (tests have both); a mounted volume as a target (no device entry is touched off screen); an output scaled other than 1; a second seat; any compositor but sway.

After the review of Task 18
- **A drop whose keys cannot be known never moves silently.** sway sends the keys held to the window with the keyboard only, and with `focus_follows_mouse no` (the session's setting) a window that another window's drag is dropped on never has it. `dnd::decide` has the rules, and its table test every case:
  - The keys are known (our own drag in our own window; a window that has the keyboard): Ctrl copies, Shift moves, both link; with none held, a move on one file system and a copy across, or whichever of the two the source allows. **What a key asks for and the source does not allow is not done another way**: it is refused, and the status row says "These can only be moved" or "These can only be copied". (Before, a drag begun with Shift and let go with Ctrl was moved.)
  - The keys are not known, the rule would be a move, and the source allows both a move and a copy: if it also allows "ask" (as this program's own drags do), "ask" is agreed on and **a menu opens where it was let go: Move here, Copy here, Link here, Cancel**; Escape or a click elsewhere is Cancel. Nothing is done and the source is told nothing until it is answered; the answer is set on the offer and the drop finished with it, Cancel destroys the offer. If the source has no "ask" (GTK's and Qt's), it is **a copy**, and the status row says "Copied x, not moved: the keys held could not be seen" (not the suggested "hold Shift when starting the drag": that is this program's own narrowing, and its own drags can always be asked, so the sentence would only ever be shown for programs of which it is not true).
  - Where the rule is a copy anyway, or the source allows one thing only (narrowed by Ctrl or Shift as it began), there is nothing to ask and no menu.
  - While such a drag is held the status row says "Dropping 3 items into “sub”…"; whether the window will have the keys is taken from whether it has the keyboard now (`InputState::focused`), which does not change while a drag lasts. With focus following the mouse sway gives the window under the pointer the keyboard as the drag ends: then the keys do arrive, and it is done by them without a menu.
  - The Trash and the bookmarks ask nothing: dropping there says what is meant. Out of the Trash a drag still only moves.
- **Where a drag is let go is settled at once** (`Event::LetGo`, sent in the `drop` handler before the files and the keys are waited for): the window notes the target then (`Drags::let_go`), stops holding, and the `Dropped` that follows goes to that target and to no other, whatever is drawn at that place by then. Before, a folder that opened in those 100 ms had the drop go into what was under the pointer inside it. A window without the keyboard is no longer waited for at all: it will hear of no key (`Keys::ours`).
- **Nothing opens for being held over a folder that is dragged, or one inside it**; one that only cannot be written to still opens.
- **The dragged things' own rows take nothing**, not a copy or a link either, on the whole of the row: Ctrl and a click whose press wobbles made copies. This goes for another window's drag too: the views are told which files are over the window (`drag::dragged`), draw them faint, and have them take nothing. A copy onto the folder's empty space stays.
- **A source hears that its drop was taken only once a job has begun**: not while the Trash's question is open (its answer comes later, and Cancel leaves everything), nor when the window is closing and starts none.
- **Our drag is over when it is let go** (`dnd_drop_performed`), not when whoever took it has finished: `Event::Ended` comes then, another drag can begin, and what comes over the window after it is no longer taken for ours. Seen off screen: wlroots cancels the earlier source itself as a new drag starts; a drop of it that still waits for its menu was then copied all the same, its files having been read as it entered, and `finish` on its offer was no error.
- Smaller: a socket that is full for the moment no longer ends the thread; a source that names no actions is one that allows copies; the seat is bound from version 5, which `release` needs; the thread that reads a drop flushes through the shared connection and keeps none of its own; what a drop meets is asked on a thread of its own, and while the answer is awaited the status row says nothing of the drag; `Drop::within` is gone.
- **Tests**: 451. `dnd`: the table of `decide`, and of what `finish` sends for what was agreed on, allowed and done. `ui::drag`: `judge` with unseen keys and the dragged rows. `ui::tests::drag`: let go and then something else is there; held over itself and over a folder inside; the wobble; the menu, each answer; a source that cannot be asked; the Trash's question and a closing window; a path that is gone when it is dropped; another program's drag after ours. `held_over_a_folder_or_a_tab_it_opens` asserts the one outcome.
- Looked at off screen (release build, two windows, `focus_follows_mouse no` set on the off-screen sway for it and yes again after; no protocol error in any trace): a plain drag to the other window (the status row, the menu; Move, Copy and Link here, Cancel, a click elsewhere); with focus following the mouse the same drag moved without a menu; Ctrl and Shift from the start (no menu; the Shift one met a name that was taken, and its sheet); a new drag begun in the first window while the menu of its earlier one was still open; the GTK stand-in's drag into the window without the keyboard (copied, the sentence, and it heard "copy"); in one window Ctrl and a wobble (nothing made), a folder held over itself for a second and a half (not opened), Ctrl onto the folder's empty space (a copy), a drag begun with Ctrl and let go with Shift ("These can only be copied").
- Not checked on screen: a drop let go in the last moment before a folder opens (a test has it); the Trash's question after a drop.

After the second review of Task 18
- **What a drop does is never more than what was agreed on with its source, and said in the status row, while it was held.** The forecast of whether the keys will be seen (the window has the keyboard while the drag is held) can be wrong: where the focus follows the mouse, sway gives the window under the pointer the keyboard as the drag is let go, and the keys arrive after all. A GTK or Qt drag was then announced and agreed on as a copy, and moved. Now what was agreed on is noted with the answer (`Drags::agreed`, `Does::agreed`: to ask, and the Trash, are a move; a bookmark is a copy), goes with the drop from `LetGo` on, and is an input of `dnd::decide(keys, same_fs, actions, agreed)`:
  - A move that was agreed on may still become anything the keys say: a copy with Ctrl, which takes less.
  - **A copy or a link that was agreed on is never a move**, whatever keys arrive and whatever the rule, and is not asked about either: the copy is made, and the status row says "Copied x, not moved: the keys held could not be seen" (a link stays a link). The Trash takes nothing then.
  - Let go with nothing agreed on, a drop is nothing (the compositor sends none in that case; a stand-in can).
  - While the drag is held `agreed` is None: that is when it is made up.
- `finishing` needed no change: a move is now only ever made where a move or "ask" was agreed on, so it is always said to the source (`Done` or `Chosen`); what the source hears as not taken (a move agreed on, Ctrl seen, a copy made) has lost nothing. Its test says so.
- Tests: 452. The table of `decide` has the agreed action as a column (every earlier row again with a move agreed on, fifteen rows with a copy or a link, and a sweep that no copy or link ever becomes a move or a question); `judge` with it; the window: `a_drop_takes_no_more_from_its_source_than_was_agreed_on_while_it_was_held` (the review's case, Shift seen, the Trash under the pointer as it is let go, and Ctrl on an agreed move). Three tests fed drops that nothing had been agreed on for, which a compositor never sends: they agree first now.
- Looked at off screen (the GTK stand-in as the source, the window without the keyboard, no protocol error): with `focus_follows_mouse yes` "Copying “p one.txt” to “dnd”" while held, the keys arrived at the drop, copied, "Copied p one.txt, not moved: the keys held could not be seen", and the stand-in heard copy and kept its file; with `no` the same, the keys not arriving.


## The last merge of the two lines of work

Tasks 11, 12, 17 and 19 (branch `file-explorer`, to `5d46467`) and Tasks 13 and 18 (branch `file-explorer-ops`, to `f167874`) were built side by side and merged in `b5fc2c4`. The two had parted at `066923d`, not at `49a3e0a`: `f99167a` and `49a3e0a` ("After the review of this merge", above Task 11) were only on the second line, and came with it. The sections above stand as they were written; where one says "for the merge", "until Task 19" or "the other line of work", this is what came of it. After this there is one line of work.

What conflicted, and how it was settled
- **`cmd.rs`, `worker.rs`, the ledger**: two blocks at the end of the same list, and both stay: the commands and their keys, the requests and replies, `Unfit` and `Landing`, the worker's two new threads (`others`, `landings`).
- **`ui/mod.rs`**: the modules, fields, commands, replies and what is heard each frame, of both. `App::with` is this side's (the three savers, `trash_home`) with `opening` and `drags`; the other side's `trash: Box::new(trash::Roots::system)` is gone, as `trash::Roots::of` had replaced it here. The status row: what a drag says comes before the news, and before "A folder is waiting to be shown". Both sides drew something as the selection's menu opens: one `if`, for the applications and for what it offers of archives.
- **`ui/items.rs`**: both sides had added a `menu_opens`: it is the one for the selection's menu (`menu.new && menu.on_item`); what the menu offers of archives is only used there.
- **`ui/act.rs`**: `trash()` is `trash_these()` of what is selected; `selected_outside_trash` stays gone (it lived on in `ui/open.rs` for the merge commit alone).
- **`ui/sidebar.rs`**: the Trash's row has the full or the empty icon and takes drops.
- **`ui/menu.rs`, `ui/tests.rs`, `ui/tests/merged.rs`**: every entry of both; the order is under "Menus" below.
- `ui/tests/trashed.rs` did not conflict and did not build (`MenuItem::App`).

Decisions: what each side left for the other
- **The Trash's gate** (`App::run_in_trash`, `ui/trashed.rs`). `in_trash` is the one account of "is this in the Trash"; `ui/open.rs` has none of its own. `App::shut`: files are not opened where they lie in what a trash lists and in what a search found in one; in a trashed folder that is looked into (the pane shows it as a folder) they open as anywhere. `kept_shut` says "Restore it to open it" ("them" of several): for Open (in `open_entries`, to which Enter, a double click, the menu and Quick Look's Enter all come), Open with, Other…, E-mail… and Print…. Copy to… copies out, under the name the thing had. Move to… in the listing says "Use Restore to move it out of the Trash"; in a trashed folder it is refused as every change is. No terminal opens in the Trash or a trashed folder ("A terminal is not opened in the Trash"); among results that a search of another folder found in a trash it opens in the folder searched. Extract to… is refused as Extract here. Open in new window of a trashed folder is looking, and allowed.
- **A drag out of the Trash's listing onto a folder is a restore to that folder**: `Op::Restore` of the items with the place each gets (`Does::Restore`; the items are noted as the drag begins, `Drags::trashed`), so the record goes with it and Undo trashes it again. The status row: "Restoring “a.txt” to “Home”". Task 18's "plain move" is gone.
- **What lies in a trash is moved in no other way** (`App::verdict`, around `judge`): a drag out of a trashed folder, or of what a search found in a trash, allows only copies (it begins as with Ctrl); nothing is dropped into a trashed folder ("What is in the Trash can't be changed: restore it first"), nothing in a trash is dropped on the bookmarks; and a move of trashed things that is not this window's own drag out of its listing is refused ("What is in the Trash is moved by Restore, or by a drag in the window that shows it").
- **The listing's items are no targets**, a trashed folder among them neither: everything there is the Trash, and a drop on it or on the sidebar's Trash trashes, through `trash_these`.
- **A press that begins a drag gives the name being typed**: it is a press outside the field, as any; the name's job has begun before the drag has.
- **Under any sheet nothing is dragged and a drop is refused** (they are all `App::sheet`; a test goes through the six that a person opens). **The menu that asks what a drop is to be is a menu**: a sheet that comes, or a folder that another launch asks for, closes it as every menu, and its drop is given up.
- **What another launch or FileManager1 asks for waits while a drag lasts** (`Drags::busy`: this window's drag in flight, a drag over the window, or one let go here whose files and keys are still to come), as it waits for typing.
- **`Op`'s new shapes** needed nothing on the other side: it builds `Op::{Copy, Move, Link, Trash}` only, and matches on none.
- **Extract to…** (`Cmd::ExtractTo`, `App::extract_to`): after Extract here in the menu of archives. The folder is asked for by `App::choose_folder`, which Copy to… and Move to… ask with too (one dialog for a folder at a time, on its own thread); each archive is then unpacked straight into it (`own_folder: false`), and what is in the way is the job's question.
- **Opens with** in Properties (`open::OpensWith`, `Properties::opens`): for one thing, or several of one type (by `mime::to_open`: the name's, else the first bytes'), the default application's icon and name, found on a thread of the opening code's (`look_up_opens_with`). Change… is a menu of the type's applications, drawn as those of Open with ▸; the one picked is set by `Ask::SetDefault` (`apps::set_default`, so a test's stand-in hears of it and no `gio` runs), the sheet stays and is told anew. With no default: "No application chosen". No line for several types, for a type that nothing opens, or in the Trash. While that menu is open the keys are its own: the arrows go through it, Escape closes it and not the sheet.
- **One click and the terminal** were read from the one `Settings` since the merge (`items::set_single_click` every frame, `open_terminal`): nothing had to change, and a test has both changed in the sheet and holding at once.
- **Open in new window** (`Cmd::OpenInNewWindow`): `Req::NewWindow` of the one folder selected, as Ctrl+N does for the folder shown.
- **`mime::sniff` says `text/x-shellscript`**, the MIME database's own name, so a script without an extension is a "Shell script" in Properties.
- **What the compositor had agreed on with a drag's source comes with `LetGo`** (`agreed`, the offer's last `action`). Where that is a copy, the window has agreed on no move, whatever it answered in its last frame. A copy made where a move is the rule says "not moved: the keys held could not be seen" if they were not, and "not moved: a copy was agreed on" if they were.
- **A request that is held does not have the window drawn every frame**: not while the window closes (`hear_requests` never takes it then), nor while a drag lasts.
- **`rustop_common::write_atomic` closes its file before it renames it**: closed after, a watcher of the path was called twice for one change, and `state::tests::watcher_sees_rename_and_overwrite` failed about one run in fifteen (since `718a98b` on this line, which kept the file in a variable past the rename).

Menus
- **An item's**, in parts with a line between them: Open, Open with ▸, Open in new tab, Open in new window, Open in the other pane, Open containing folder, Quick Look | Cut, Copy, Paste, Copy path | Copy to…, Move to…, Copy to the other pane, Move to the other pane, E-mail…, Print… | Rename (Rename… of several), New folder with selection, Duplicate, Make link, Compress…, Extract here, Extract to… | Move to Trash, Delete… | Add to bookmarks, Properties.
- **An entry is there only where it applies**; greyed out is only what has nothing to do now (Paste, and "Looking for applications…"). So: the tab, the window and the other pane only for one folder; Open containing folder for one result; Open with, E-mail… (files only) and Print… (one PDF) not for what is `shut`; Compress… for things of one folder; the two Extracts for archives only; Duplicate, Make link and New folder with selection where there is a folder to make them in. Before, the first four were there greyed.
- **In the Trash's listing**: Open, Quick Look | Copy, Copy path | Copy to…, Copy to the other pane | Restore, Delete… | Properties. In a trashed folder: Open, Open with ▸, Quick Look | Copy, Copy path | Copy to…, E-mail… | Properties.
- **The folder's**: New folder, New file ▸ | Paste | Empty Trash (in the Trash) | Select all, Select matching… | Sort by ▸, Group by ▸ | Open terminal here | Properties.
- **⋯** has what it had, and scrolls in the room under its button (`menu::scrolled_in`): at 520×360 its end is reached with the arrows and the wheel.

Interfaces
- `Cmd::ExtractTo`; `Cmd::OpenInNewWindow` is sent. `dnd::Event::LetGo` has `agreed`. `open::{Ask::SetDefault, OpensWith}`, `Told::Into` has what is started once the folder is chosen; `App::{choose_folder, look_up_opens_with, set_default, shut, kept_shut, extract_to}`; `Drags::busy`; `menu::scrolled_in`. `drag::Does::{Into(.., Option<&str>), Restore}`.
- Tests' helpers for other files: `open::Standin`, `trashed::{trashed, held, trash_folder}`, `devices::{volume, plug}`, `session::{asker, tabs, drawn_again}`.

Tests: 537
- 525 at the merge commit: 473 and 452, less the 400 they share. Twelve new: the gate, Extract to…, the ⋯ menu (`ui/tests/open.rs`); the compositor's word, the Trash and drags, a name and a drag, every sheet, a request during a drag (`ui/tests/drag.rs`); the settings, the new window, a request while closing (`ui/tests/session.rs`); Opens with (`ui/tests/properties.rs`).
- Changed, and why: `the_menus`, the search's menu in `merged.rs` and the two of `what_is_in_the_trash_is_not_changed`: the entries of both sides in the new order, and no greyed entry for what does not apply (in the Trash Open is not greyed: it says to restore). `a_menu_that_the_window_is_too_low_for_scrolls_to_what_the_keys_reach` goes down to the menu's last entry by its name, which is Properties now. `a_drop_takes_no_more_from_its_source_than_was_agreed_on_while_it_was_held` expects "a copy was agreed on" where the keys were seen. In `drag.rs`'s own tests a drag out of the Trash is `Does::Restore`, and the flag of `Does::Into` is the reason. `mime` and `properties`: the script's type by its new name.
- `drawn_again` looks at who asked for the repaint (`Context::repaint_causes`): a test's frame always asks for one itself, for the events it brings.

Limits
- `shortcut:` a drag out of another window's Trash is refused here (`App::verdict`).
- `shortcut:` what a type opens with is looked up for every file of a selection also after the sheet is closed (`look_up_opens_with`).
- A drag out of the Trash that is let go over another program is still a move by that program, which leaves the record behind: Empty Trash counts and clears it ("1 more item can't be restored").
- While a drag out of the Trash is held, the status row names the thing as it is called in the Trash ("a 2.txt" for the second of a name).
- If setting a default fails, that is said in the status row, under the sheet.
- In a menu that scrolls, arrows pressed faster than it scrolls (25 a second) stop at the last entry in view until it has caught up.

Looked at off screen (release build; stand-ins for `gio` and the terminals first in `PATH`, a stand-in portal on the test bus; `FILE_EXPLORER_MOUNTS=/dev/null`, the off-screen home's own Trash): Gruvbox dark floating 900×600: a file dragged and held over a folder (faint, the folder outlined, "Moving “a.txt” to “other”"), over the sidebar's Trash ("Moving “a.txt” to Trash") and let go there; in the Trash's listing a file dragged over the listing (nothing) and onto Home in the sidebar ("Restoring “c.txt” to “Home”", then "Restored c.txt · Undo", its record gone and the file in the home folder, not where it was); Enter on a file and a double click (the stand-in `gio launch`); an archive's menu, Extract to… (the stand-in chooser was asked "Extract “pack.tar” to" and the two files were in the folder it named); Properties of a text file with "Opens with Kate", Change… with four applications and their icons, Micro picked (`gio mime text/plain micro.desktop`, the line then Micro), Escape closing the menu and then the sheet; the settings: one click switched on and a terminal typed, both holding at once (one click launched, Shift+F4 ran the stand-in `foot -e` in the folder); a second launch with a folder while a drag was held for three seconds (nothing shown until it was let go; then the drop in its folder and the new tab). Solarized light floating 700×500: the archive's and a folder's menu (scrolled), the folder's own menu, Properties; at 520×360 the ⋯ menu gone through with the arrows to Settings…, and Enter. Gruvbox dark tiled 5120 wide: a held drag, an item's menu, Properties of a script ("Shell script", text/x-shellscript). The Trash's item menu and Enter on a trashed file ("Restore it to open it", nothing launched), dark at 700×500 and light tiled. 0.0 % idle, 106 MB.

Not checked on screen: a drag from or to another program or a second window (tests have the stand-in compositor); the menu of a drop; the compositor agreeing on a copy against the window's last answer (a test feeds it); a drag out of a trashed folder; Copy to… out of the Trash; a request arriving while the window closes; any real application, terminal, `gio` or portal, on purpose; no device entry or ⏏ was clicked, and nothing was emptied.

After the review of the last merge
- **A sheet that comes after a drag was let go keeps its drop out** (`App::land`). A drop's files and keys come up to a tenth of a second after it is let go, and the worker's word on its folder later still; the sheet was only looked for as it was let go. A drop that arrives under a sheet or Quick Look is given up: its source hears that it was not taken, and the status row says "Nothing was dropped: something else came up first" for eight seconds. Before, it moved the files under the sheet, or the Trash's question took the sheet's place with what was typed in it, or the drop's menu opened over it.
- **A request waits for the answer to a drop's menu too** (`Drags::busy` has `asking`): shown at once, it closed the menu and gave the drop up without a word, or showed another folder under a menu whose "here" was the one before. The menu's first line now says where that is: "Into “m3”", the folder it was let go over, which is the only one its answer ever goes to.
- **A folder in a trash takes nothing by whatever way it is named** (`App::holds`, the one rule; `trashed::UNCHANGED`, the one sentence). The folder that the desktop's dialog answers with is looked at for Copy to…, Move to… and Extract to… alike (`hear_opening`), and that dialog no longer begins in a trashed folder but at Home. The other ways were so already, and a test has them now: the trash, its `files` and a trashed folder gone to by their paths are the Trash's (nothing made or pasted); a bookmark of a trashed folder and another pane that shows one refuse a drop.
- **All that a big Trash lists can be dragged**: the items of a drag out of the Trash are looked up in a set as it begins and as it is dropped (`drag::restored`), where each was looked for among all that is dragged: 27 s for 20 000 in a test's build, 8.8 s optimised. Whether something of a drag lies in a trash is found out once, when its files are known (`Own::lying`, `Over::lying`, `Dropped::lying`), not in every frame.
- **A drag out of another window's Trash onto this window's Trash is refused** as onto its folders: it was announced as "Moving … to Trash" and then failed.
- **What another program moves out of the Trash loses its record** (this takes the limit above away). `dnd::Event::Moved`: whoever took our drag's drop finished it as a move (`wl_data_source.action`, then `dnd_finished`). If the drag was out of the Trash's listing and was not let go over this window (where it is a restore), a thread looks for ten seconds, five times a second, which of the dragged items' files are gone from their trash, and forgets those records through the held trash (`trash::forget_gone`). A file that is still there keeps its record; a drag that was not taken, or was taken as a copy, starts nothing. `shortcut:` a program that takes longer than ten seconds to move the files leaves the records, which Empty Trash clears.
- **Why an application could not be made the default is said in the Properties sheet**, in the error's colour under the line (`Properties::unset`, `Told::NotSet`), until the next pick; in the status row only if the sheet is gone by then.
- **Tests**: 543. New: `a_sheet_that_comes_after_a_drag_was_let_go_keeps_its_drop_out` (a folder with and without the worker's word, the Trash with its question, the menu), `what_is_asked_for_waits_for_the_answer_to_a_drop_s_menu`, `nothing_is_put_into_a_trashed_folder_however_it_is_reached`, `a_drag_of_all_that_a_big_trash_lists_does_not_hold_up_the_window`, `what_another_program_moves_out_of_the_trash_loses_its_record` (`ui/tests/drag.rs`), `what_a_drag_out_of_the_trash_restores` (`ui/drag.rs`). The gate's test expects Copy to… out of a trashed folder to begin at Home, and has a trashed folder chosen for Copy to… and Move to…; the test of Opens with finds the failure in the sheet. `session::drawn_again` draws five frames and wants the window to have asked in each: a folder that changed asks once, by the same file, and had one run fail in about fifty.
- Limit, as it was: while a drag is held, `judge` and `folder_of` still go through all that is dragged once a frame (a prefix and a parent of each path). What that costs was not measured; the test with 20 000 draws ten such frames.
- Looked at off screen (release build, Gruvbox dark floating 700×500): a file dragged out of the Trash's listing into a GTK stand-in that takes it as a move and moves it away: its record was gone when it was looked for, under two seconds later, and the Trash listed and counted three. With `focus_follows_mouse no`, set on the off-screen sway for it and put back after: a file dragged from a second window (`--new-window`) into the first, which has no keyboard then: the menu with "Into “m3”" over Move here, Copy here, Link here and Cancel; a third launch with a folder while it was open (the menu stayed, no tab came); Copy here, and then the copy in the folder it was let go over and the new tab. 0.0 % idle, 105 MB.
- Not checked on screen: a sheet opening in the moment after a drag is let go (a test feeds the drop late); a folder in a trash chosen in the desktop's dialog (the stand-in portal names one folder); a drag of thousands.

After the second review of the last merge
- **What a drag took out of the Trash is that drag's own, and what a drop was let go over is that drop's own.** The first fix kept the items of "the" drag out of the Trash in one place of the window, and the source's end did not say whose it was: a drag that another program finished late emptied the items of the next one, whose drop on a folder then restored nothing and said nothing, and the first one's record was never forgotten. Now:
  - `dnd::Event::Finished { paths, moved }` is the end of one source, said with its files, whether it was taken as a move or not at all (it replaces `Moved`).
  - `Drags::out` has a drag out of the Trash's listing from its start until its source ends (`Out`: its files, its items, and its records as they were, read on a thread of its own as it begins). Let go over this window, its items go with the drop (`LetGo::trashed`, `Dropped::trashed`) and it is taken out of `out`: that is a restore. Ended elsewhere as a move, its records are forgotten as their files go; ended otherwise, it is only taken out.
  - `dnd::Event::LetGo` has the drop's number, which `Dropped` has too, and `Drags::let_go` keeps every drop that still waits for its files and keys: a source that is slow to send them no longer has its drop go to where the next drag was let go. A drop that has no files after all is a `Dropped` with none (it was `Left`, which could take the state of a drag that had entered since).
  - `Drags::waiting` keeps every drop that waits for the worker; the earlier of two was given up without a word.
- **Every other thing of a drag that the window keeps in one place**, and why it is safe there: `own` is the drag in flight, of which the seat has one (`Shared::dragging` refuses a second until the first is let go, and its `Ended` is sent at that release, frames before another press can have moved six points); `over`, `answered`, `agreed`, `held` and `says` are of the drag that is over the window, of which there is one, and all are taken or cleared by its `LetGo` or `Left` before another can enter; `lying` is in `Own`, `Over` and `Dropped`; the target and what was agreed on are in the drop's `LetGo`; `asking` is the one menu, which has its drop in it; `landings` are facts of folders, not of a drag.
- **Only the very record is forgotten** (`trash::Record`: the device and inode of the info file as the drag began; `trash::records`, `Held::record_id`). A dragged item that went another way within the ten seconds, with something of its name trashed since, has a new record under the old name, which could be met between its being written and its file moving in: that one is left alone, as `remove` leaves it.
- **A drop's menu that a sheet closes says so**: "Nothing was dropped: something else came up first", as a drop under a late sheet (`App::give_up`; so does the menu that the next asking drop replaces). Escape, Cancel and a click elsewhere say nothing: the person said it.
- **Tests**: 546. New: `the_late_end_of_one_drag_out_of_the_trash_leaves_the_next_one_whole`, `two_drops_let_go_one_after_the_other_each_go_where_they_were_let_go` (`ui/tests/drag.rs`), `of_what_was_taken_away_only_its_very_record_is_forgotten` (`trash.rs`). Extended: the sheet test (a job's question over the drop's menu; what is said; Escape saying nothing), Extract to… with a trashed folder chosen. Every `LetGo` a test feeds has its drop's number.
- Looked at off screen (release build, Gruvbox dark floating 700×500, the real compositor's events): a file moved onto a folder, two onto the sidebar's Trash; out of the Trash's listing one into the GTK stand-in (moved away, its record gone, and the listing had followed within the second), and the next one at once onto Home (restored there with its record). 0.0 % idle.
- Not checked on screen: a program that finishes a drop late while the next drag is under way, and two drops whose files arrive in the other order (tests feed both).

## Task 20: Sizes, speed, memory, the manual

Measured off screen, release build, 1100×700, a folder of 200 000 empty files of eight types. It was on a tmpfs, so reading it is fast here: a cold disk takes longer, but not the window. "Frame" is how long one frame held the window's thread.

| | Before | After |
|---|---|---|
| First frame after the launch | 43 ms | 38 ms |
| The listing on screen after the launch | 0.77 s, of which the window stood still 0.39 s | 0.74 s, 17 ms |
| The folder changed, and is read again | 384 ms | 12 ms |
| The same with all selected | 607 ms | 137 ms |
| Ctrl+A | 136 ms, and then 86 ms every frame | 110 ms once, then under 4 ms |
| Scrolling, hovering with anything selected | 77 to 89 ms a frame | under 4 ms |
| The context menu of 200 000 selected | 395 ms to open, 255 ms a frame | 64 ms, then 5 ms |
| An arrow key | 77 ms a frame | under 4 ms |
| Another order: size, modified, name | 165, 165, 268 ms | 37 to 63 ms (the copy for the thread), then 12 to 14 ms when it is done |
| By kind | 692 ms | the same as the others; done after 0.6 s |
| By kind, the folder changed | 790 ms | 40 ms |
| A letter in the filter | 114 ms | 58 ms |
| Memory with the folder shown; after many changes of order; after leaving it | 185 MB; 288 MB; not measured | 175 MB; 168 MB; 110 MB (once 127 MB) |

After real use (a script, three times over: twenty folders in tabs and closed, 2 000 thumbnails scrolled through, fifty pictures in Quick Look, a copy of 6 GB cancelled twice, two searches with 10 000 results): 103 MB at first, 114, 116 and 118 MB after each round; 0.0 % CPU after each part; 35 threads at first and 37 at the end of each round, the two being the portals' one kept connection. Nothing was found that grows without bound.

Decisions
- **Entries come from the worker in the pane's order** (`Req::List` has it, `Reply::Listed` how they were put in it: `order::Ordered`). A pane whose order is another by then puts up to 5 000 (`pane::HUGE`) in order itself, as before, and more on a thread of its own (`Pane::keep_ordered`, called each frame): the old order stays until then, and the status row says "Sorting…". One thread a pane; an order asked for meanwhile comes after it; other entries drop it.
- **A huge folder is not put in order again as its types' descriptions come**: the thread that orders by kind reads them first (`mime::learn`). `Pane::by_kind`, which asks for them from the window, is only true of a small one.
- **The headings are kept with the order** (`Ordered::heads`), not worked out again from each entry; so they cannot change after midnight either, and `the_groups_are_as_of_the_last_order` says that now.
- **What is selected is worked out once** after it or the entries have changed (`pane::Selected`), with the files' bytes (`Pane::selected_bytes`, in place of `status::files_size`).
- **Memory goes back to the system.** With the orders on threads and nothing else done it grew to 453 MB in 20 changes of order, and stayed there after the folder was left: glibc raises its own limits with each large piece freed, so `main` sets one (`M_MMAP_THRESHOLD`), and a huge folder's entries are freed on a thread that then calls `malloc_trim`. Both are needed: without the first 220 MB stay, without the second 160 to 180.
- Thumbnails: the mipmaps are counted, so the 96 MiB hold.
- The preview's icon waits 0.3 s for the worker, and not for ever.
- A date that its column is too narrow for is today's time, this year's day, or an older one's month and year. Size is 98 px at first (it was 86, too narrow for "200000 items").

Sizes: 520×360, 619, 620, 700×500, 899, 900 and tiled at 5120 px: the sidebar and the preview pane go and come back, the search folds, nothing overlaps. At 520×360 the three views, split, Properties, the settings, Rename several, Delete, a conflict, the jobs' strip and an item's menu fit or scroll.

A huge folder made unreadable, readable again, and moved away while a thread put it in order: the error, the listing, "huge is gone" in the folder above (`a_huge_folder_is_put_in_order_without_the_window`).

The warning about `wayland-protocols-misc` in `cargo test` did not come any more, with either way of calling it: nothing was changed for it.

Limits
- Copying 200 000 entries for the thread holds the window for about 50 ms, each letter of the filter for as long, and Ctrl+A, or a reading with all selected, for a little over 0.1 s.
- Two panes at one huge folder in two orders: one of them shows it unordered for a moment after each reading.

Not checked: a cold disk; the textures' memory, which is the graphics driver's and not in these numbers; the wait of the preview's icon on a mount that hangs, on screen (a test has it).

## Review round 1: the user's data and the shared library

What a review of the whole program found in the operations, the Trash and `rustop-common`, and what was decided. The other half of the round (the window's own files) has a section of its own.

The user's data
- **A-1, A-6: a job never replaces, merges into or goes into what it placed itself.** One place each in `ops/run.rs`: `Run::own` has the device and inode of everything the job put where the user's things go (so it is the file system that says whether two names are one thing: no lowercase guess, and FAT's `README`/`readme` are met as they are), `Run::made` those of the folders it made. Something of `own` in the way gets the newcomer a second name (`names::both`) without a question, whatever was answered "for all the rest", and `Done::kept` counts them: the status row says "N kept under another name". A folder of `made` met as a source is left out and said. What a later Replace puts at a path that is in `fresh` takes that entry out, so Undo puts no wrong file back. Renaming several (`stops`) is as it was: a taken name ends it. (since changed: fix round 2, below: `own` also has the places, and nothing in `fresh` can be replaced any more.)
- **A-2: a trashed item is its record, not its name.** `trash::Item::record` is the device, inode and time of writing (to the nanosecond) of its `.trashinfo`, from the listing (through `Entry::record`) or from `put`. `Held::of` is where every act on an item begins, and answers `None` when that is no longer the item's record or there is no such trash: Restore, Undo of a trashing and a drag out of the Trash then say "it is no longer in the Trash" (`trash::GONE`) and ask nothing; Delete for good says it too; Empty Trash says nothing, since what came since is to stay. `trash::remove` answers whether it removed. `Record` (for another program's drag) has the same three-part identity (since changed: review round 2: `Record` and `records()` are gone, `forget_gone` takes the items and asks `Held::has`). Empty Trash does not clear undo entries: they say so when they are run. (since changed: fix round 2, below: the identity is the record's time and text, and it is asked for again at the act.)
- **A-3:** in a move to another file system the original is removed only if its device, inode, size and time are those read before the copy; else it stays and is listed ("it changed while it was copied").
- **A-4:** a job's thread has 64 MiB of stack (`ops::STACK`); `trash::walk` goes 20 000 folders deep and then fails with an error (`DEEPEST`). The other descents are loops already (`look::sum`, `copy::count`, `trash::disk_size`, the search). A copy is bounded by the 4096 bytes of a path.
- **A-5:** `trash::no_mounts` is stepped like the rest (Pause, Cancel), and passes over a folder that may not be read; so does Compress's look, where `bsdtar` then says what it could not read.
- **A-7:** `copy::mode`: setuid and setgid are kept only on a copy of the user's own file.
- **A-8:** the file system a move goes to is that of the nearest folder that is there.
- **A-9:** where a job is is reported before anything is done there (so the tests' `until` now also looks every 20 ms: the first report takes the window's wake for a quarter of a second); `bsdtar`, and every command of `rustop_common::run` (the thumbnailers), is killed by the system when the thread that runs it is gone (`PR_SET_PDEATHSIG`); `directorysizes` has a lock for each trash and is rewritten once after many items are deleted (`trash::forget_sizes`, which drops every line of a folder that is gone); a record is synced before its file is moved; Trash, Delete and Move leave out what lies in another of their sources (`run::outermost`: in the engine, so every caller has it); `Roots::uid` is gone. (since changed: fix round 2, below: `rustop_common::run` is as it was and the thumbnailers ask for `run_tied`; a record is not synced by itself.)
- **C-5:** sums of sizes saturate (`look::sum`, `copy::count`, a job's bytes, Compress's, `trash::disk_size`).

The shared library
- **C-1:** `icons::load` gives usvg a resolver that reads no path an `<image href>` names; `data:` pictures are drawn. It reads only a plain file of at most 64 MiB (`icons::LARGEST`, which `dialog::picture` now takes from there). Looked for the same elsewhere: usvg reads files nowhere else (no external `<use>`, no fonts without the `text` feature); a desktop file's `Icon=` path is the case the size limit is for; the text preview, the type by first bytes, `.hidden` and the Trash's records all check for a plain file first; archives are not looked into.
- **C-6:** `places::NETWORK` has smb3, fuse.rclone, davfs, 9p and ceph too. In the picker's and the explorer's sidebar such a mount is a device wherever it is mounted.
- **C-7:** `portal::request` ends with "the portal went away" when the portal's name loses its owner; `icons::data_dirs` serves thumbnailers and the types' database; a thumbnailer's temporary file older than an hour is cleared when a window's thumbnail thread starts (there is no other cleaning of the cache).
- **D-4:** the picker's typed path uses `find_as(.., broken: false)`; `find` keeps the explorer's answer.
- **D-5:** `in_data_dirs` always has `/usr/share/<sub>`.
- **D-7:** a thumbnailer is installed if `apps::installed` says so (the execute bit).

Outside the program
- **D-1:** the launcher entry has no `MimeType`. **D-6:** `make install` writes `rustop-mimeapps.list` only where there is none and `PREFIX` is `~/.local`.
- **D-2:** `trash::restore` is gone; its tests run `Op::Restore` (a helper in the Trash's tests answers every question with Skip). The one about folders left behind now fails its restore with a pipe that is to be copied to another file system.
- **D-3:** `allow(dead_code)` stays only on `pane` and `volumes`, for the window's fixes. `portal::register` is called by `main` on a thread.
- **D-8:** one test folder type (`crate::tests::Dir`) for `look`, `thumbs` and `properties` (since changed: the merge, below: for `entry` and `search` too); `parse_passwd` is private; `wayland-client`'s `system` in place of the `wayland-backend` line.
- **T20-6:** a fresh build of the crate and its example, by `cargo test -p file-explorer` and by `make test`, prints no warning; nothing was changed for it.

Touched in the window's files, each because a type or a result of this side's changed: `entry.rs` (the field `Entry::record` and its `None` in `bare`), `ui/drag.rs` (`record: None` in a test's `Item`), `ui/jobs.rs` (the three lines that say `Done::kept`).

Limits that remain (each also in the manual, or a `shortcut:`)
- Between the look at a record, or at a moved file, and what is then done by its name there is an instant in which another program can change it.
- Two records written to one reused inode within one tick of the clock are taken for one. (since changed: fix round 2, below: inodes are no longer looked at. What remains: the same path trashed twice within one second, on a file system whose times are coarser than the two lie apart, two seconds on FAT, gives two records with one text and one time, which are taken for one.)
- Deleting needs an open file for each folder on the way down, so the limit of open files (often 1024) ends it before 20 000 does, with an error.
- A program that `bsdtar` starts itself is not killed with it; `rg` (in `search.rs`) has no such signal yet. (since changed: the merge, below, gave `rg` the signal.)
- A PNG named by a desktop file's `Icon=` is decoded at whatever size it claims. (since changed: review round 2: at most 64 megapixels, in `icons::load`.)
- Undo entries of what Empty Trash removed stay, and say "it is no longer in the Trash" when run.

Not checked: FAT and exFAT themselves (the test folds names on a tmpfs, in a mount namespace); a power cut; drag and drop off screen after the `wayland-client` change (the feature set is the same, and the drag tests pass); the manual's lines about what the other half of this round changes.

### Fix round 2

What the re-review of this half found, and what was decided.

- **N-1: the identity is checked at the act, not before the wait.** `Held::has` asks for the item's record again: in `Run::place` before each thing that is taken out of a trash is moved (`Run::taken` has the held trash and the item; a restore to another file system copies thing by thing, so each is checked), in `take_out` before the record is forgotten, and in `trash::remove` once the item is looked through and is to be deleted (`sure`). A restore that finds another thing under the name says "it is no longer in the Trash"; `remove` answers false. What remains is the instant between that look and the system's call by name.
- **N-2: a record is the time it was written and its text** (`RecordId { written, text }`, the text as a number), read without following a link. Device and inode are not in it: FAT numbers files anew when it reads them again, btrfs devices at a mount.
- **N-3: `Run::own_at`**, the places the job put things at, in small letters (`folded`), beside the devices and inodes: a conflict at one is Keep both whatever file is there by now. With it nothing in `fresh` can be replaced by the job, so the code that took such an entry out (and `fresh_at`) is gone. `shortcut:` where capitals do make another name, a name that differs only in them from one the job placed gets a second name unasked.
- **N-4:** only a pair that goes somewhere takes the pairs of what lies in it away (`lies_in`).
- **N-5, two rulings:** no `fsync` for each record; and then no `syncfs` at the job's end either, which was there for one commit: it waits for all unwritten data of that file system, another program's too, which is worse than what it guards against. Nothing is synced when trashing, as in GLib and KDE. Checked what a power cut can then leave: a thing with an empty or half-written record, or none, is not listed, is counted by `leftovers` (the strip says "N more items can't be restored"), and Empty Trash deletes it; nothing crashes (`what_a_power_cut_left_of_a_trashing_is_counted_and_can_be_deleted`). It was not made a row: the program has no restore without a record, and a test of the window counts on the strip. The manual says where it lies and how to copy it out.
- **N-6:** a portal request goes by the program that took it (the sender of the call's reply): only its `Response` counts, and the wait ends when the portal's name is no longer that program's, whether nobody's or another's.
- **N-7:** `rustop_common::run` is as it was at `efe7baa` (a command goes on after its caller); `run_tied` has the parent-death signal, for file-explorer's thumbnailers.

Limits that remain
- After a power cut during or right after trashing, an item's record may be empty: counted, not restorable from the window, in the Trash's `files` folder.
- The instant of N-1; the capitals of N-3.

Not checked: FAT, exFAT and a remounted btrfs themselves (the test gives the record another inode by copying it aside and back); that a record's time read after a stick is put in again is the one read when it was written (the kernel cuts times to what the file system keeps as it sets them).

## Review round 1: the window

What a review of the whole program found in the window (keys, listings, threads, drops, volumes), and what was decided. The operations, the Trash and the shared library are the other half of the round, in a section of their own.

Keys
- **B-1. Keys that come together are done in their order.** A frame gets only what is for one thing (`ui/keys.rs`, `App::in_order`, called in `raw_input_hook`, before egui sees the events): any number of arrows and letters, or presses of the pointer, or one key alone that is a command, gives the keyboard away or is an answer (Enter, Tab, Escape, Space, every arrow in a menu, Left and Right in the columns, `/` and `~` in the view). The rest is held and is the next frame's first; the frame is asked for at once. The two rules of "Keys" and "Renaming" stand as they are; no event is handled in two frames or by two readers of one.
- A held key's repeats command nothing and end no part, or a slow window would fall behind them.
- The arrows, Tab and Escape wait one more frame for a text field that has just got the keyboard: egui lets it keep them only from then on.
- A field whose name was given, or left as it was, lets go of the keyboard in that frame (`leave_given_names`), and so does the path field when its path is gone to: egui leaves it to a widget that is no longer drawn for one frame, whose keys were nobody's.
- **B-3. Whose the keys are while a name is asked for or typed is a condition read from what is pending, and one place routes each key.** (As it is since fix rounds 3 and 4 of review round 2, the first of which replaced the naming mode of `ui/keys.rs`, with its entries and exits, by this; what the earlier rounds said of held keys and of the mode is replaced by it.)
  - **A name is pending** (`App::names_pending`) while a name's field has the keyboard or is about to have it; or a rename that a field began has not ended, or has ended and its item is not yet listed under its new name (`Keys::landed`); or something being made in the folder shown is to be named and is not yet there with its field (every such job); or a next field is planned (`Renaming::then`, which goes with its job). What is on its way counts for five seconds (`NAME_WITHIN`), each thing by a clock of its own (`Due`), then it "does not answer" and counts no more. Nothing else ends it: not a press, not the window losing the keyboard, not a job's end or a listing.
  - **The keys are for one name or for none** (`Keys::of`): the newest thing the user asked to name, set where the act is done and never found out afterwards. F2 and Rename: the item, or the name that is typed already and shown instead. New folder and New file: what that job makes (`App::made_ended` gives it its path). Tab and Shift+Tab: the next item, none if there is none or the name was refused. Enter: none. A press into a name's field: that field; a press anywhere else, and Escape: none. A command typed in the field that leads away from it (Ctrl+L, F6): none. An ask drops what still waited, which was typed for the name before. **Only what the keys are for is given a field by the window itself** (`App::rename_made`, `App::rename_ended`), so after a press or Escape nothing opens later.
  - **Each event is routed against what those before it have done** (`App::for_name`): one by one, stopping before the first that is not for this frame and behind a press, a button let go, Escape and a command that ends a run; the rest is looked at for the first time in the next frame. So an entry made by a press (the New folder button, a menu) has the keys behind it as its key has.
  - **One place routes a key** (`App::route`): to the field of the name the keys are for if that has the keyboard (and has had it for a frame, which is when egui lets it keep Tab and the arrows); held while that field is on its way, and with no name while any name is pending (commands in waiting, done in their order once nothing is pending: F2 after Enter then names the item under its new path); dropped while the keys are nobody's; else a command or the view's as ever. A path's, a search's or a filter's field that has the keyboard has its own keys whatever is pending. Escape and Ctrl+Q are never held or dropped.
  - **Every entry promises a field** (F2, Rename, New folder, New file, New folder with selection, Tab, Shift+Tab), also where it finds nothing to name or is refused at once. If the field does not come or goes, **the keys are nobody's** (`App::nobody`, the one place where what waited is dropped). A run of dropping begins with the first key a name's field would have taken (`a_name_takes`) that is typed within a second of its being known, or while the job still hangs; it goes on until a second without such a key, a press or Escape. A key that a name's field has no use for (Up, Down, the Page keys, F5, Ctrl+T) is never dropped for a name: it is done and ends the run, also one that waited. F2 is an entry until a run has begun. After a refusal, whose field is there again with why and its name marked, arrows are dropped with the run, and a command that does not lead away does not end it: what follows would be typed into that name. When the run has ended, the field that has the keyboard is the one the keys are for.
  - **A refused name is left with its field** (`App::leave_refused`): a press elsewhere (which does not ask again), Escape, a command that leads away, and Up or Down once the run is over. The item has its own name again, and the status row says "“a.txt” was not renamed: “b.txt” is taken".
  - The status row says that what was typed is dropped from the first key that is until the run has ended: "What was typed for the name of “b.txt” is dropped", "for the next name", "for the new name", "while “a.txt” was renamed", "after the name of “a.txt” was refused", "Nothing is selected to rename: …", or that the folder does not answer. What a job has to say meanwhile is shown after; that something did not answer is said no longer once it has and the run is over.
- **What holds on every path**, stated in the module's header and each with a test in `ui/tests/keys.rs`: (1) each event comes to a frame once, in the order it came in, or is dropped and never comes; (2) a key is a command or a field's, never both; (3) what is held is bounded: 256 events, and five seconds for each thing on its way (the time under a sheet or a menu does not count); (4) while a name is pending, no key that a field would keep is a command or the view's, and none reaches a name's field other than the one the keys are for; (5) no key is swallowed unless a name was pending or asked for, and the status row says so whenever one is dropped.

What is selected and listed
- **B-2.** What a job made is selected only where the user has chosen nothing since it began: choices are numbered (`pane::last_choice`, `Pane::choice`), and a job's row notes the last.
- **B-5.** `Pane::became` answers with what it lists again only because its folder is there again; the worker is asked about each.
- **T20-1, T20-3.** No headings while a search runs, or over entries in no order.
- **T20-2.** Of a huge folder in two panes with two orders, the pane whose order the new listing is not in keeps the old listing until a thread has sorted the new one (`pane::Newer`). The limit in Task 20 is gone.
- **B-7.** Shift with an arrow, and a rubber band, add and take only what changed; what is selected is counted along. The columns look for a name that goes with a column only when one goes. Tests count the entries looked at.
- **B-8, B-9, B-11.** The watcher's reports are a set. A file that another program removes says "was not renamed" if its name was being typed. A failed reading keeps the selection for the next good one. A name among results, or in Recent, is not refused by what is listed: the job looks, and asks. A views file that cannot be read is not written over. What waits to be shown as the window closes is shown by another one. A menu's arrows do not wait for its scrolling.
- **B-6.** A folder bookmarked twice is one row.
- **D-10.** Open on several folders: each in a tab, the first of them shown, twenty at the most.
- **V-2.** `rg` ending with 2 is a finished search if all it complains of is what it could not read (the lines that name something under the root); those are counted, and said under "No files contain …" and in the status row. Anything else is a failure, as a text it will not look for.

Threads (B-4, B-10, C-2)
- What names a path that can be on a dead mount is asked `worker::Apart`: a thread for each request, sixteen of a kind at the most, and never two for the same place. A newer request for a place waits for the one under way. After 10 s without an answer (`SILENT`) the pane says "This folder does not answer"; one that shows an older listing keeps it, and the status row says so. A late answer is still taken.
- On threads of their own, each in its order: the sidebar with the bookmarks and templates; what became of a job's things; counts; the Trash's numbers; types and icons; the clipboard.
- A request that panics is answered with an error, in the one place that runs them (`worker::start`).
- What other launches ask for is shown in the order asked; one that has no answer after a second is passed over.
- A drop that waits 5 s for its folder is given up: its source hears that nothing was taken, and the status row says so.

Volumes and drops
- **C-3.** ⏏ is refused on a device whose btrfs is mounted through another ("is a part of the volume mounted at …: eject that first"); a stick with such a part beside another volume is not taken whole. No device action was run: the plan is tested.
- **C-4, C-7.** The bookmarks take only what may be copied. A restore of nothing says so. The label of `/` is found by any of its mount points (`Volume::is_root`).
- `Act::Unmount` and `Pane::forward` are gone.

Limits
- Folder counts share one thread: one that hangs stops the others' numbers, and nothing else. So does a job on a dead mount for the results of a search that are to follow later jobs.
- Sixteen dead places asked at once keep a seventeenth from being read until one answers.
- Text pasted into a field comes when the clipboard's owner has given it: behind what was typed meanwhile, and not at all if Enter or Tab ended the field first.
- Keys that come before a folder just opened is listed choose nothing in it.

Fix round 2 (what the re-review found in the above)
- **N-1.** A window that closes passes on what waits to be shown and has been looked at, and what it has not begun with. Not what is still being looked at, nor what it was itself started for: on a dead mount each window closed would start the next. (Since changed: fix round 3.)
- **N-2.** Where more than a hundred entries are selected or not at one key, what is selected is counted anew, in one pass (`pane::MANY`).
- **N-3.** eframe runs `raw_input_hook` for a hidden window too, draws nothing, and gives what was left again before what is new: what was left and not drawn (`Keys::left`) comes before what was held.
- **N-4, N-6.** (Since changed: "B-3" above is how it is now.) Keys typed for a name that does not come (not made, not listed in time) are dropped. They wait only where the folder is shown that the thing is made in, for five seconds at the most (`NAME_WITHIN`), after which they are dropped and the status row says that the folder does not answer; so too while a job gives a name. Escape and Ctrl+Q are never held by a job, and give up what was typed before them; so does a press, also of what came in one batch with it.
- **N-5.** The window draws itself when a column, or a path given at launch, has given no answer for ten seconds.
- **At the bound** a pane that is not even asked says "Too many folders do not answer: this one waits for them", and the status row says so of what other launches ask for. Of completions one is asked at a time and the last waits: under a dead path Tab completes nothing more in that window.

Fix round 3
- **Keys after the five seconds.** (Since changed: "B-3" above.) While the same job is waited for, what is typed goes on being dropped until a second without a key, a press, or Escape; the status row says so at the first key dropped, and no longer once the job has ended. The field then opens as ever, with what is typed from then on.
- **The five seconds** (since changed: a sheet pauses them, and the field after the job has five of its own) begin again when a sheet goes, and hold for a job only, not for a field that is about to have the keyboard.
- **A key let go** waits only behind its own press: that of Escape reaches egui, which would take the next Escape for one held down.
- **At close** a request that was looked at for less than a second is passed on too, and those that waited behind sixteen others. Only one looked at for longer without an answer is lost, and the window's own first one.
- A new name first listed under a sheet is marked once the sheet is gone (`rename::name_field`): egui marks nothing in a field drawn without the keyboard.

## Review round 1: how it looks

What a review of every screen found (V-1 to V-15), and what was built for each. The screens were looked at off screen in Gruvbox dark and Solarized light at 1100×700, 700×500, 520×360 and tiled at 5120, the contrasts also in Catppuccin Mocha and Latte.

- **V-1. Names in any script.** `rustop_common::system_fonts(ctx)` (`rustop-common/src/fonts.rs`), which only this program calls: `fc-match -s sans` is asked once, on a thread, for the system's order of fallbacks and what characters each font has; egui then asks (a `FontProvider`) when it meets a character that none of its fonts has, and only then is that font's file mapped (`mmap`, nothing copied). Not `ctx.set_fonts`, as the decision had it: egui 0.38 has this door for it, and a process that shows no such name maps nothing. Colour fonts are left out (egui would draw their glyphs blank), so an emoji that only Noto Color Emoji has stays a box (🎉 does; 😀 ★ ☂ ✓ are drawn, which DejaVu Sans has). Before fontconfig has answered, the first time in a session, such names are boxes for a moment.
- **V-2.** Was fixed before (7d06a0d); the empty state of a search of contents says "No names or files contain …".
- **V-3. Menus.** An entry says its key (`cmd::key_text`, which looks it up in `cmd::for_key`: Ctrl before bare keys, so Cut is Ctrl+X). ⋯: New tab, New window | New folder, New file ▸ | Undo, Redo | Select ▸ | Sort by ▸, Group by ▸, Show hidden files, Filter…, Reload | Show ▸ (Sidebar, Preview pane, Split view) | Add to bookmarks | Settings…; no Search…. On an item Add to bookmarks is after the Open in… entries and New folder with selection after Compress…. Sort by and Group by are choices of one (`MenuItem::Cmd::one`). A menu that is cut fades at that edge with an arrow (`menu::more`, also under the sheets' scrolled parts and the jobs' lines), and has no scroll handle. Where any entry of a menu has a mark, all begin after its place.
- **V-4.** The program's own scroll style (`App::with`): a handle 4 wide, at least 24 long, shown at rest. Its colour is `on(bg, dim)`, which egui takes from fills that the house sets anew at each change of scheme: `own_colours` puts it back, once a frame compared and only then set.
- **V-5.** `grid::NARROWEST` 132; a tile is no wider for the room that is left over; `grid::split` breaks a name after a space, hyphen or underscore, or before its extension.
- **V-6.** The name's column is as wide as the longest name listed (`list::longest_name`, found once a listing; by bytes above `pane::HUGE`), while its saved width is the one it has by itself (560): dragged, it is the user's and stays.
- **V-7.** The button of the view shown is filled with the accent, `bg` on it (as `theme-panel`'s `switch`, whose roles these are: nothing was moved into `rustop-common`); a 2 px accent rule under the header of the pane with the focus.
- **V-8.** Rows, tabs and the sidebar's place went through `t.on` already: in Solarized light that is 3.1:1, the palette's floor (`rustop_common::FLOOR`), as in the picker. Changed: a cut or dragged item is as faint as leaves `text` at the floor on `bg` (`items::faint`: half in Gruvbox dark, a quarter in Solarized light); what is selected in a name's field is in the text's colour, with the house's outline painted over egui's, which follows that colour; a place's icon is inked for the fill under it.
- **V-9. Sentences.** `names::plain` (no "(os error N)") and `names::reason` (the same, as a sentence goes on after a colon) are what every error shown goes through: `App::say`, the view ("“locked” can't be read: permission denied"), the path field, the job's sheet (its path from `~` on) and strip. "Nothing was copied: 4 left out". A folder's size: "20 items here, 23 with what is inside · 3.6 MB". A job names its one thing in “ ” (`ops::what`), as do the sentences of volumes, of a folder that is gone and of a name not given; a search is “text” in Home; Folders heads the folders in every grouping. Four sentences reworded as decided.
- **V-10.** Ctrl+L and a click beside the crumbs select the whole path, shown from `~` on (`toolbar::select_location`); a path begun by typing is not selected.
- **V-11.** See "Rows" in Task 2: `Drawn::whole`, set by the list.
- **V-12.** The preview's picture area is there for several items too (the first's); a picture's line of pixels has its place before the worker has answered; the icon is there from the first frame (`Preview::waits` and its 0.3 s are gone), in Quick Look too, whose text is as high as whole lines.
- **V-13.** `ui/marks.rs`: a check box and a choice of one as `theme-panel` draws its boxes (outline in `subtle`, mark in the accent), in the menus, the search's switch and the sheets. Drawn here with the same roles; not shared, which would have meant moving code out of `theme-panel`.
- **V-14.** "Empty folder", and every such line, in the middle of the view.
- **V-15.** Tabs at least 112 wide, the strip fading where it is cut. The columns scroll to a column's edge (what is left over is empty at the right). A group's heading is `subtle`, lower in its row, over a line (`items::heading`). The header's menu stays open (`menu::show_kept`). Of two places of one name in a history's menu each says where it is. Places, Recent and the Trash have menus (`Cmd::OpenWindow`; Empty Trash is the Trash's). Sheets that ask nothing have no icon. No `tgz` among Compress's choices. The settings' names are a column of their own, a long one on two lines. Properties has dates with the year and breaks a path at its slashes. With 760 px of room the search field keeps the room of its switch, so nothing moves when that comes; in a narrower window it comes as before. ⋯ is painted.

Left
- **V-9, the job's sheet names the source when the destination could not be written**: the engine asks with the source's path (`ops/run.rs`, `Run::failed`), which another line of work is changing; and its own refusals ("sub can't be copied into itself") are without “ ”. (since changed: the merge, below, did both.)
- A selected row in Solarized light is still 3.1:1: to raise it the palette's floor or `raised` would have to change, for every program.
- 🎉 and other emoji that only a colour font has: `epaint` has a feature `color_fonts` for them, which is a new dependency (`vello_cpu`'s PNG and text).
- The manual's text (the other line of work's): the menus' order, "an empty spot is anything beside the icon and the name", the sidebar's menus and the mark of the focused pane are as they were written before this. (since changed: the merge, below, went through the manual.)

Measured (release, 1100×700, off screen): resident memory at rest in a folder of 32 Latin names 102.6 to 103.0 MB before the round and 103.5 to 104.2 MB after, no font file mapped; in a folder of 600 CJK names 113.1 MB, 117.6 MB after scrolling through it (one file mapped: WenQuanYi Zen Hei); 0.0 % CPU idle in both.

## Review round 1: the merge

`file-explorer-ui` (the window, and how it looks) merged into `file-explorer-ops` (the operations, the Trash, the shared library), and what each line of work had to leave because it lay in the other's files.

What conflicted
- **This ledger**: both sides appended sections. All three are kept, the operations' first, then the window's, then how it looks.
- **`ops/tests.rs`, `titles`**: one line each side. The trashed item's literal has this side's `record: None`, and the title is the other side's “a” (`ops::what` quotes one name).
- Nothing else: `main.rs`, where both sides took `allow(dead_code)` lines away, merged by itself and has none left.

What merged without a conflict, and was looked at
- **Tests**: 626 pass after the merge, which is 553 + 30 (this side) + 43 (the other). By name, every test of either side is there but three that the other side itself replaced or deleted (`items::band_hits`, `preview::the_icon_waits_…`, `worker::a_listing_waits_for_no_count_and_no_type`). `rustop-common`: 205.
- **`Entry::record`** reaches the engine wherever a trashed entry does (`trash::Item::of` and `entry`); the window's new code makes no entry of the Trash another way. **`Done::kept`**'s line in `jobs::news` stands after the reworded sentences, and is said after "replaced" and before "left out".
- **The new sentences of this side** ("it is no longer in the Trash", "it changed while it was copied…") begin small, as reasons after a colon, and go through `names::plain` where they are shown (`App::say`, the sheet, the strip).
- **`icons::data_dirs`, `run` and `run_tied`**: the fonts ask `fc-match` with plain `run`, which is right: it ends by itself, and nothing of the user's hangs on it.
- **Threads**: the worker's threads (16 of a kind at the most, the usual stack) run nothing that calls itself for each folder: `trash::walk`, the copy and the deletion are the job's alone, on its 64 MiB. `look::sum`, `copy::count` and the search are loops.

What was left across the split
1. **`rg` has the parent-death signal** (`search::read_from`, which the tests' stand-in is made with too): the thread that starts it is the one that waits for it.
2. **One test `Dir`** for `entry` and `search` as well. It has `file` now, and opens a folder that a test closed before it removes it (`entry`'s did).
3. **A trashed folder restored to another file system** is asked for again (`Run::held_still`, the one check now) after the look through it for mounts and before each `remove_dir` that follows what is in it, merged or not. And before a thing in it is looked at, not after: of what is gone from a trash the reason said is `trash::GONE`, not "No such file", and nothing is asked. One test, three waits (`a_trashed_folder_that_becomes_another_while_it_is_looked_through_or_emptied_is_not_taken_for_it`); with each check taken out in turn it fails.
4. **`RecordId`'s limit** is a `shortcut:` and a line of the manual: one path, trashed twice within a second, where times are kept more coarsely than the two lie apart.
5. **A job says which side failed.** `copy::there` marks an error of the place something goes to (the temporary file, giving it its name, a link, a folder made there, a full disk, which `io::copy` says of neither side: only the kinds that writing alone has; a rename that is refused where `access` says the folder there can't be written to). `Run::failed_there` then asks about that place, with the sentence "“backup” can't be written to: read-only file system" (`names::reason`), and leaves the thing out with the same words. The sheet needed no change. The engine's refusals name things in “ ” and by their names, not their paths. Three expectations changed for it: `ops::tests::real_mounts` (the full disk is asked about at the place, by the folder's name), `looks::what_went_wrong_…` (the sheet's sentence), `ui::tests::ops` ("“sub” can't be copied into itself").
6. **`ui/open.rs`**: the `shortcut:` about a portal that dies with its dialog open is gone; the manual had no line of it left.
7. **`rustop_common::icons::themes(dark)`** is the one function, for notifications and file-explorer; its test moved with it.
8. **The manual** was gone through against the code: the menus, a click in a list's row, the sidebar's menus, the marks of the view and of the pane, names in other scripts, several folders, keys in their order, the search's note, the Trash's buttons, btrfs parts, and what a mount that hangs holds up, by the table of threads. Limits now has a line for every `shortcut:` (new: a drag out of the Trash into a slow program, pasted text and early keys, emoji and the first moment of other scripts). `recent.rs`'s comment said "the worker's one thread", which is no longer so. The `shortcut:` in `rustop-common/src/portal.rs` (a request with a time limit keeps a thread) has no line: no program gives a limit, only its test.

Limits that remain
- A move within one file system that is refused for the folder it takes from and the one it goes to alike names the place it goes to.
- `worker::landing` and `copy::writable` ask `access` the same question in two places: `worker.rs` was being changed elsewhere while this was written.
- `a_name_that_waits_in_the_columns_…` failed once in some seventy whole runs in a row here, as once before the merge (never alone, in 1 000 runs). The test was wrong, not the program: it measured one frame, and when a listing came in that frame (the watcher's, up to 200 ms late, of what the test itself wrote) `App::receive` looked through what is listed once, for a name that goes with the listing, as it is meant to. Made to happen (a file written, and the listing waited for), the look is there. The test now takes the least of three frames; with the look put back into every frame it still fails.
- `keys::arrows_in_the_columns_are_done_in_their_order` failed once in some sixty whole runs in a row, and twice in forty with four runs at once. Again the test: it waited with `settle`, which looks at the panes and not at the columns beside them, so Right could go into a column that was not listed yet, where Down then chooses nothing (the window's limit above, "keys that come before a folder just opened is listed"). With 30 000 files in that column it failed every time. It waits for the columns now.
- With four whole runs at once two more tests of the window failed, each on time that the machine did not have, and neither in a row: `session::sleep_is_held_off_once_while_jobs_run` (6 of 40: New folder took long enough for sleep to be held off) and `merged::what_is_in_a_folder_follows_it_among_the_results` (1 of 40: its wait ran out). Left as they are.

Not checked: a real read-only or full file system through the window (a folder without the write bit, off screen; a 1 MB tmpfs and `/dev/full` in the tests); FAT; real portals, devices and applications, none of which was run.

## Review round 2: the user's data, the sheets, pictures

What the second review of the whole program found in the operations, the Trash, the sheets, pictures and `rustop-common`, and what was decided. The window's input, the threads and drag and drop have a section of their own (the other fixer's).

The user's data
- **A2-1: nothing is replaced by what is, or leads to, itself.** One place, `Run::put`, through which every replacing of the engine goes (a copy, a move, a link, a merge's children, a restore, what an archive unpacks, a rename): with `over`, it refuses what is the thing there (as before), what leads to it through however many links (`fs::metadata(from)`), and a link whose text would lead to it only from its new place (a relative link out of a trash or an archive, which led nowhere where it lay). "It is a link to this file itself". Checked beyond the named cases: a hard link of the destination (refused, as before: the system's rename would leave both names and say it moved); a link several deep; a link to a parent of the destination (allowed: a file is replaced by a link to the folder it is in, which is what was asked, and a folder is never replaced by a link at all: `mixed`); the destination being a link to the source (allowed: only the link goes); Restore and Extract (through `put`; tested with a link to its own name); Rename (of several never replaces; of one goes through `put`; tested). `copy::finish`, `new_file` and `folder` never replace.
- **A2-2: a job never replaces or merges into one of its own sources.** `Run::source` puts every source's real path and its device and inode among what the job takes for its own (`own`, `own_at`), before anything is touched: each pair's `from`, what an archive is made of, the archive that is unpacked. In the way, it is kept and the newcomer gets a second name unasked, counted in `Done::kept`. The conflict check also asks for the destination's real path (a source reached by a linked folder), and leaves out the one case where what is in the way is another name of the very thing that comes: that is asked about and then refused, as round 1's test of a move onto a hard link has it.
- **A2-3: Replace is asked again** when what is in the way is no longer what the question was about (device, inode, size, time: `unchanged`, which the move across file systems uses too), and not at all if it is gone. An answer "for all the rest" then counts for the rest only.
- **A2-5: `Done::did` and `Done::deleted`.** An operation on a list (Trash, Delete, Empty Trash, what is deleted in the Trash, permissions) counts to how many things it was done, and how many of those a trashing deleted for good. The status row says "Nothing was moved to Trash", "Nothing was deleted", "The Trash was not emptied", "No permissions were changed" at none (`Op::undone`), and "N deleted for good". Compress and Extract are judged by what they made. `jobs::tests::what_is_said_of_a_job_that_did_all_some_or_none_of_it` is the table; `Row::of` makes a row without running anything, for it.
- **A2-6:** permissions are changed in two steps a thing, what is given from the outermost in, then what is taken from the deepest out, and a thing left out at its first step is not asked about at its second; originals are restored the shallowest first, and a folder the job made for something to go into (`Run::parents`) is merged into unasked; the question before closing keeps the sheet it came over (`Then::Close(Some(sheet))`; since changed: fix round 2, below: the sheet stays in its place) and opens it again on "Keep working"; a question to empty the Trash that finds another sheet open says so; `ops::counted` is the one function for "“a.txt”" or "3 items", on one line.
- **A2-7, D2-11 (deleted):** `trash::Record` and `records()` with the thread that read them; the arrow scrolling of two sheets (`sheets::arrows`); the eight copies of a sheet's body (`within`); woodhouse's `icon_ok`, its `load` and its test; notifications' `load`; the portal request's `limit` with its thread, `shortcut:` and test; the entity table of `mime::description` (`dialog::markup::decode`); the death-signal block in `run.rs` and `ops/child.rs` (`run::tied`); five pipe blocks and five other-file-system checks in the tests (`crate::tests::{fifo, elsewhere}`).

The sheets
- **A2-4: keys typed for something else answer no question.** (1) Tab goes through a sheet's buttons from the left, Cancel first: `frame::button_row_from_first` in `rustop-common`, beside `button_row`, which is as it was for every other dialog of the desktop; the two share the one button. It is a second function there, and not code in this program's sheets, because the button's look would otherwise be copied. (2) While a sheet is not yet ready, each key begins its 0.4 s again. (3) What comes over the window by itself, a job's question and the question before the Trash is emptied, waits while a name is typed or on its way (`App::names`: its field has the keyboard or gets it by itself, a job is giving it, or what is to be named is being made), unless it is the question of the very job the name waits for. A job's row says "Waiting for an answer" meanwhile. Sheets that the user asks for come over a name as before. What Empty Trash waits with is kept in the egui context's data (`shortcut:` in `trashed.rs`), since a field of `App` would have been a change in the other fixer's file.

Pictures and the shared library
- **C2-3: an SVG that is looked at is drawn by a child.** `svg.rs`: `svg::load` is `picture::load` for everything else, and for an SVG starts `/proc/self/exe` (the program as it runs, also after its file was replaced) with `args::DRAWS`, a side and the path. `main` looks at the arguments before anything else (`args::draws`: exactly those three), and `svg::draw` sets `RLIMIT_AS` (1 GiB), `RLIMIT_CPU` (10 s) and `RLIMIT_CORE` (0) before it reads the file with `icons::load`, writes the side and the pixels to its standard output and ends. The parent reads with `pipe::read_capped` (the size it asked for, 10 s) and kills what is left. It lives in file-explorer: nobody else asked. Under `cargo test` the child is the test program itself, which looks at its arguments in an `.init_array` function in `main.rs`, before the tests begin. Icons of the theme and of applications keep `icons::load` in the process.
- **D2-1, D2-3:** `icons::load` decodes a PNG of at most 4096 a side (since changed: fix round 2, below: 64 megapixels in all) (`icons::png_size`, moved from woodhouse) and refuses data that begins with the gzip magic. **D2-2:** notifications reads an icon with `icons::load`; its PNGs are now scaled with the bilinear filter of every other program's icons. **D2-9:** a font file that the user can write to is read into memory, and only one that the user cannot write to is mapped (`fonts::may_write`, by mode and owner).
- **D2-5:** each named line has a test that fails without it (the report has which). **D2-7:** under test the thumbnails wait for the one in the making as they go, so no window's test leaves its folder. **D2-8:** the settings, Properties and Quick Look say an error through `names::reason`.

Touched in the other fixer's files: `ui/session.rs` (one line: `Then::Close(_)`), `ui/drag.rs` (the `records` field of `Out`, its two lines where a drag begins, and the call of `forget_gone`), `portal.rs` (one line: `request` without its limit), and tests in `ui/tests/keys.rs` (three `Then::Close(None)`), `properties.rs` and `entry.rs` (the pipe helper).

Limits that remain
- Between Replace's second look at what is in the way and the replacing there is an instant; so between the look at a link's end and the replacing.
- A hostile SVG costs ten seconds for each thumbnail size it is asked at, and the thumbnails behind it wait; where a thumbnailer for SVG is installed it is tried after the child, and no fail record is written (since changed: fix round 2, below: no thumbnailer is asked, and the fail record is written). Quick Look's thread waits those ten seconds too.
- A mixed change of permissions (one that gives and takes) touches a thing twice; a thing whose first step worked and whose second failed is listed as left out with half of the change.
- Not deleted: the three other `Dir` types of the tests (each has a Trash of its own with it), the repeated `NONE`/`CTRL` in the window's tests, the pipe block in `search.rs` (the other fixer's files); `search.rs` still has its own death-signal block, which `run::tied` replaces.
- `rustop-common`'s state and lock tests leave their folders in `/tmp` (not in this round's findings).

Not checked: the child's limits on a machine with less than a gigabyte of free address space for the program's libraries (here the child starts within it); a real notification's icon (only its tests); FAT, exFAT and a real volume without a Trash (the tests use `/dev/shm`).

### Fix round 2

What the re-review of this half found, and what was decided.

- **A link that leads through the link in the way (what was left of A2-1).** (since changed: fix round 3, below: the text is not walked; the system resolves both.) `run::leads` follows a link's way one link at a time, forty steps as the system's own, and compares each thing on it with what is in the way, not only its end: `desk/report` → `docs/report` → the file no longer replaces `docs/report`. So for the text a link would have at its new place.
- **A thing is no obstacle to itself (from A2-2).** A pair's source is not its own by place when its destination is that place in other capitals; by device and inode it still is. And the old limit is lifted: where what is in the way is the source itself under another spelling (`run::respelled`: the same thing, in its own folder, and the folder has no entry of exactly that name, so it is no second name of one file), it is renamed, as one of several too. By way of a name beside it (`run::respell`; since fix round 3 that name ends in `.renaming`): asked to rename a thing to a name that is the thing's already, Linux does nothing and answers that it is done, on a case-folding folder as on FAT. The `shortcut:` above `Way::Fresh` and the manual's line are gone. Two hard-linked names that differ in capitals on a case-sensitive folder are refused as before.
- **A PNG is limited by its pixels** (`icons::MOST_PIXELS`, 64 megapixels, as `dialog::picture` and woodhouse's clipboard), not by 4096 a side: a notification may have a whole screenshot as its icon, and a screen is wide. A header that only claims its size is refused before anything is set aside.
- **Retry after a failed Replace** compares what is in the way with what Replace was said of (`replaces` in `Run::place`), and asks anew if it is another.
- **What is left out of a change of permissions** is a set brought up to date at each step, not a list gone through at each.
- **The sheet under the question before closing stays where it is**: `self.sheet` and its number are untouched, it is only not drawn while the question lies over it (`App::close_over`, `App::asks_to_close`), so what the worker answers for it meanwhile finds it (Rename several's look at the folder, a volume's unlocking, a conflict's sizes). If it goes by itself meanwhile, the question becomes the sheet. `Then::Close` is a plain variant again. That the question lies over a sheet is kept in the context's data, as what Empty Trash waits with is (`shortcut:`).
- **No thumbnailer for `image/svg+xml`** (since fix round 3 nor for `image/svg+xml-compressed`): what the child was ended for is not handed to a process without its limits; the fail record is written.

Touched in the other fixer's files by this round: `ui/session.rs` (two lines: its import and `self.asks_to_close()`), `ui/tests/session.rs` (one line: the test asks `asks_to_close()` where it looked at `app.sheet`). `ui/tests/keys.rs` is as it was at 1ea8a95 again.

Limits that remain
- A file that is SVG by what is in it but has no `.svg` name gets no thumbnail: the program draws an SVG by its name, and no thumbnailer is asked for the type.
- `respelled` reads the folder's names once, for a rename whose destination is the thing itself: a folder of very many entries costs that read.
- Between a retry's look and the replacing there is the same instant as after the first question.

Not checked: FAT and exFAT themselves (the tests rename on a case-folding tmpfs in a mount namespace); a real notification with a screenshot (the loader's test has a 5120 × 1440 PNG).

### Fix round 3

- **What a link leads to or into is read by the system (the controller's ruling).** (since changed: fix round 4, below: where both end is still read by the system, and the link's way is gone through beside it.) `run::leads` and its walk are gone: each round of walking a link's text had left a form it did not think of (a text that ends in a slash; a link that passes through the link in the way as a folder on its path). Before a link takes something's place, or a link is made there, both are resolved by the system: `run::reads_into(source, there)` is `fs::canonicalize` of the source, where it is and (for a link that is copied or moved) as it would be read from the new place, and `fs::metadata` of what is in the way; the replacement is refused if the resolved source, or a folder it lies in, is that thing (by device and inode, so by any mount too): "it leads to, or into, what it would replace". It refuses a little more than needed (a link over another link to the same thing): the safe side, and the manual says to remove what is in the way first. A source that does not resolve (a link to nowhere, a circle) depends on nothing and is placed. A file over a link that leads to it is only the link gone: the check is for a link as the source, and for Link. The hard-link check before it is as it was. The tests of the earlier rounds pass with either sentence accepted.
- **With nothing running the question before closing goes**, unanswered: over a sheet (that sheet is seen again, and takes no answer for a moment), and as a sheet of its own (known by its line, `jobs::STOPPED`, since a `Confirm` with `Then::Close` is also what tests make). The sheet it becomes when the one under it goes is made only while something runs.
- **`icons::is_svg`**: an SVG by its ending in whatever capitals, for `icons::load` and `dialog::picture` (which re-exports it). file-preview's own lists of what it shows still ask for `svg` in small letters: another program, not in this round (since changed: fix round 4, below).
- **No thumbnailer for a packed SVG** (`image/svg+xml-compressed`) either; it has its type's icon.
- **The step between a respelling's two renames** is `.<name>.<random>.renaming` (`copy::beside`), not `.part`; if the new name fails and the old one cannot be given back, the failure names the full path and is nothing to try again (`run::respell_by`, which takes the rename so that a test can fail it). The manual says that such a leftover is the thing itself.
- Recorded in the manual's limits: on a case-folding folder a swap of several that changes capitals too is refused ("“B” is taken").

Limits that remain
- A plain closing question made while jobs ran and left open after they ended is the only one that goes by itself; other sheets with `Then::Close` (none in the program) stay.
- `reads_into` looks at each folder above the resolved source: as many `stat` calls as the path is deep, once for each Replace of or by a link.

### Fix round 4

By another implementer, on the one finding that three rounds had left open, and three small points.

- **A link is not put in the place of what its way passes (the controller's ruling).** Where two paths end cannot say whether the way between them passes a thing, which is what round 3's check asked. `run::passes_through(text, folder, at)` goes through a link's text one name at a time, as the system does: `.` is passed over, `..` is the folder above (the folder it starts in is resolved first, so that is no text's), a link met on the way is read and its names gone through next, and each name met is compared, by device and inode, with the thing in the way. It opens nothing, follows only what it read itself, and gives up after forty links, as the system's own way does; a name that is not there, or a file with more names after it, ends the way. `Run::put` asks it when something is being replaced and the source is a link or a link is being made, never for the plain files of a copy: of a link that is copied or moved, its text read from the folder it is in and from the folder it would be in; of a link that is made (`Op::Link`), the path it would have as its text, which goes by the source and through it. If it says yes, the replacement is refused with the sentence there was. Round 3's check of where both end (`reads_into`) is as it was, and still what keeps a file from the link that leads to it by another route. A folder's children are asked about as they are reached, in a merge too.
- **What it closes.** The three forms of the review: the folder passed through holds a link that leads out; out again by `..`; the link in the way leads nowhere, which `fs::metadata` failed on and so skipped the check. And three that the new test found on the code as it was, closed by the same rule with nothing added: a *file* in the way that the link's text names as if it were a folder (`notes` → `docs/notes/old` over the file `docs/notes`: the file was gone, and the place led to itself; 144 of the 625 failing cases); a link in the way that is part of a circle; and a link made to a thing that is named by way of the link in the way (`Link` of `m/n` over `m`).
- **The test that looks for forms** (`ops::tests::whatever_replaces_whatever_nothing_is_lost_and_nothing_leads_to_itself`): 3000 cases from the seeds 0 to 2999, each a forest of its own (two or three folders, up to five files with their own bytes, up to seven links whose texts are mostly made from what is there: whole, written from the link's folder or from another, into a thing, out again by `..`, with a slash at the end, to nothing, to a name that a later link takes), one thing of it put over another with Copy, Move or Link through `ops::run` and "Replace, for all the rest". The source is mostly a link, and what is in the way is, two times in three, something that the source's text names on its way. Afterwards: no file's bytes are gone but those of one that was in the way and replaced, and that not by what led to it; what is another thing now was in the way, and is as many as the job says it replaced (so what was refused is as it was); nothing is gone but what a move moved; and nothing put in something's place leads to itself, which the system is asked (a loop, and none with the link taken out of its place). That last is stricter than the review's wording ("unless the source did before"), and the test's cases, of one thing put over one other, never needed the exception. (Corrected at the merge: it was written here that the rule refuses those too. It does not, and is not meant to: see the first limit below.) It runs on every processor (each case has its own folder), in under a second here; a third of the cases replace something, which it also asserts. 200 000 seeds were run once and passed.
- **Quick Look** asks `is_svg` for whether a picture has pixels of its own to name (`LOGO.SVG` was "4294967300 × 4294967300 pixels").
- **file-preview** asks `is_svg` too, for the side an SVG is drawn at (`worker::own_size`) and for what a folder's pictures are (`folder::is_picture`): `LOGO.SVG` is listed, and is 2048 a side. The other `"svg"` in the workspace are endings that a name is made with to look an icon up (`rustop-common/src/icons.rs` twice, `statusbar/src/tray.rs`), which stay in small letters as icon themes have them, and the names of two tests' folders.
- **When the question before closing goes by itself and nothing is left over the window**, keys are dropped for the moment that they are after something asked for is shown (`session.shown`, which is `pub(super)` for it, and `drop_stray_keys`): as a sheet of its own, and over a job's question that goes with it (the same line in the other branch; with a sheet left under it, that sheet has its own moment since round 3).

Touched in the other fixer's files: none. `ui/session.rs` (the field's visibility and two comments) is not on this round's list.

Limits that remain
- **The one form left, which is allowed** (named by the last re-review, which closed the finding after 462 516 random cases). The rule looks at each thing as it is put, against what is there then. A later item of the same job, put where nothing was, can close a circle with a link that the job placed earlier: a source folder that itself holds a circle (`w` → `x`, `x` → `w`), merged over a folder with a file `w`, replaces the file by the link `w`, which leads nowhere at that moment, and then puts `x` beside it. The file is gone and the two links lead to each other, as they did in the folder they came from. Two separate jobs give the same result; nothing is lost that the user did not answer Replace about. In the manual's Limits.
- A thing is known on the way by its device and inode: a file system that gives a link another number each time it is looked at (none with links is known here) would not have it found, and a second hard link of the thing in the way, met on the link's way, counts as the thing (refused; the safe side).
- It refuses a little more than needed in a merge: a link whose way passes something in the way that a later step of the same job would replace is refused by what is there when it is reached.
- A link made to a link that leads in a circle by itself replaces what is in the way, as asked: it leads to nothing in the way.
- Between the look at the link's way and the replacing there is the same instant as before.
- For the manual's Limits: the one line of the first limit above. Its paragraph on Replace says what is refused, and to remove what is in the way first.

Not checked: the window off screen (Quick Look's line and the dropped key are tested through the window harness only); file-preview itself on a `LOGO.SVG` (its two functions are tested).

## Review round 2: input, threads, drag and drop

What the second review of the whole program found in the window's input, its threads and its drags, and what was decided. The operations, the sheets, pictures and the shared library are the other half of the round.

Keys and names
- **B2-1, B2-3.** Keys typed for the next name became commands (a file in the Trash) where the next field never came, and a refused rename got the next item's name. Not patched: the waiting part of `ui/keys.rs` is rebuilt around one rule, with its five invariants ("B-3" under "Review round 1: the window" has it as it is now).
- **B2-7.** The clock of a job that hangs is the job's: a sheet, a menu or another tab does not take it, nor the line that says so; the job is waited for once.
- **One test of round 1 changed for it** (`the_time_under_a_sheet_and_that_of_a_field_do_not_count`: its ten seconds are now spent under the sheet, where they do not count; before the sheet they do), one gained a click (`a_job_that_hangs_does_not_keep_the_keyboard`: a tab that comes by itself ends the wait, and what is typed on is dropped for a second; the user's own click ends that), and `what_hangs_holds_up_nothing_else` expects the answer to a completion beside one that hangs.
- **B2-5.** A frame's events end at a change of Ctrl or Shift after a button of the pointer, and at a press that follows a release: a click has the keys held at it, and two clicks are two.
- **B2-8.** Space held after Ctrl and an arrow toggles once. "Rename…" in the menu counts the shown items, as the command does. What waits for a name is dropped when the window loses the keyboard. Three completions at a time; a path that Tab was to complete and that gives no answer for ten seconds says so under its field.
- **D2-5.** The paste into a field no longer notes whose name it was for: the field lets go of the keyboard between two names, so the field alone says it (deleted). The reset of the keyboard at `WindowFocused` in `rename::events_do` and the guard of `rename_made` against a name begun meanwhile are not redundant, and have their tests now.

Menus and clicks
- **B2-2. A menu acts on what it was opened for, or closes**: `App::keep_menu`, the one place, called before the menu is drawn. Opening it is a choice (`Pane::chosen`), so a job that ends under it selects nothing there; the menu keeps the pane, the place and the selected paths (compared only when `Pane::selection_rev` says they may be others), and whatever else changes them closes it with nothing done. Only the context menu: the sidebar's menus name their things in their commands, and the toolbar's ⋯ acts on the pane as it is when an entry is chosen (of what is selected it has only Add to bookmarks).
- **B2-4.** A click beside a name is for the row that was pressed, known by its path; let go over another, it does nothing.
- **B2-6.** The longest name is looked for once for the entries as they are (`Pane::arranged`), and so are the icon view's lines (0.4 ms a frame at 200 000 entries before).

Threads
- **One mechanism**, `worker::Apart`: a thread a request, sixteen of a kind, never two for the same place; and new in this round, **a place that gave no answer is asked again once its reading is ten seconds old, each further time after twice as long** (C2-1). The thread that hung still counts among its kind. Through it now also: the free space of a volume (`Req::Space`), the type of files to open, to offer applications for and to show in Properties (`Req::Types`, C2-5), whether what is dropped on the bookmarks is a folder (`Req::AreFolders`, C2-7), and each inotify watch, in an `Apart` of the watcher's own (`Req::Watch`, C2-2).
- **C2-5.** A file whose type is looked at is not asked about twice, however often Enter is pressed; after ten seconds the status row says "“x” does not answer". The menu's applications are no longer cut short when the menu closes or the first type has none: the type of every file selected is looked at (a `shortcut:`). A search is not made while sixteen threads of earlier ones still walk (`search::AT_ONCE`, counted for the window), and says so in place of its results.
- **C2-6.** A look at UDisks2 that fails leaves the volumes as they were known, and is made again three times, three seconds apart; then it waits for the next change.
- **D2-4.** A search by name counts the folders it could not read; with the contents looked through too, a folder that both meet is one.
- **D2-6.** What a search or Recent took out in a folder that was renamed since goes by the folder's new path and is asked about again.

Drag and drop
- **C2-4.** The drag over the window keeps the action that its last answer asked for (`Incoming::asked`). Let go while the compositor has told of another (and that is not "ask"), the offer is destroyed without `finish`: nothing is copied or moved, and the status row says "Nothing was dropped: let go a moment later" (`dnd::let_go`, a table). Before anything was agreed on at all it is refused without a word, as before.
- **Of A2-6.** Copy to the other pane and Copy to… in the Trash's listing start `Op::CopyOut` with the items as they were listed: taken out by way of the trash held open, as a restore is. (Ctrl+C there still puts paths on the clipboard: whoever pastes them, here or elsewhere, copies what has the name then.)
- **C2-8.** `Does::told` is `agreed().told()`.

Limits
- (Since lifted, fix round 3 below.) A dead place can take a thread of its kind every ten, twenty, forty… seconds that it is asked again (Reload, a tab shown again): sixteen would take days, and then nothing of that kind is read until one answers.
- What is dropped on the bookmarks from a mount that hangs is never bookmarked, and nothing says so.
- With sixteen files on dead mounts being typed, a seventeenth waits, and is said not to answer though it is only waiting.
- (Since lifted, fix round 2 below: a name among a search's results whose folder is renamed while Tab waits for it was not followed by the keys.)
- Keys typed within a second after a wait ended without its field are dropped also where the user had seen it; a press or Escape ends that at once. (Since fix round 2 only where something was typed for the name before.)
- After a press or Escape during a wait the same job is not waited for again: the field that comes of it still takes the keyboard, and what is typed once it is drawn is its own.

Looked at off screen (release build, Gruvbox dark 1100×700 floating unless said): F2, a name, Tab, the next name and Enter typed at once in a folder made read-only before the Tab (the job's sheet; cancelled: the first field back with "It was not renamed", `a.txt` and `b.txt` untouched, "What was typed for the name of “b.txt” is dropped"); the same at once in a writable folder (both renamed); Ctrl+Shift+N with its name and Enter at once (made and named); a context menu opened while a copy of 40 000 files ran into the folder (still open and of the same item after the copy ended; Move to Trash trashed that item and not the copy); a menu whose item another program removed (closed); one click opens: a press beside a row, a folder listed above it within the click, let go over the other row (nothing opened or selected), and a plain click (opened); a search by name with a folder of mode 000 ("1 item · 1 folder could not be read", and under "No names contain …"); both sizes in Gruvbox dark and Solarized light, the list and the icons; 0 ticks of CPU in ten idle seconds; a drag between two windows (moved, "· Undo") and from a GTK 4 stand-in that allows copy and move (copied, "not moved: a copy was agreed on"; the stand-in heard copy and kept its file): no protocol error, both windows alive.

Not checked: the race of C2-4 itself (a window of under a millisecond: its rule is a table, and the window's part a test on the stand-in); a real mount that hangs (every test of it is a stand-in that never answers); a device action (C2-6 is the look's logic and its test); real applications, portals, the terminal.

### Fix round 2 (what the re-review of the above found)

- **K-1 to K-6: one mode, not more waits.** The faults left were all places where no wait began: a Tab refused at once by the listing (`a.txt` became `bzzz.txt`), a Tab with no next item (the keys after it were commands: a file trashed), a folder that is filled first, a field whose item was removed. The waits are restated as the mode described under "B-3" above. What changed with it:
  - Tab changes whose the keys are even where nothing is awaited: with no next item or a refused name they are nobody's until a pause, a click or Escape (K-1, K-2).
  - Nobody's stays nobody's: the awaited field having the keyboard after all no longer ends a run that was cut off (K-4). `what_is_typed_on_for_a_name_that_takes_too_long_is_no_command` gained a pause before its last three letters for it.
  - Nothing typed, nothing swallowed (K-3): `a_job_that_hangs_does_not_keep_the_keyboard` is in its old form again, without the click.
  - Escape takes back what Tab asked for (`App::forget_next`, K-5).
  - A folder that is filled first is awaited as any thing being made, through both of its jobs (`Row::filled`, K-6); and a name whose item is removed while it is typed leaves the keys nobody's (K-6).
  - New since: a name that only rests (the user went to the path field, the other pane, the filter) ends the naming without anything dropped; a name among a search's results follows its item when a job moves it (`App::names_became`), which was a limit of the round before.
  - `a_name_is_changed_in_place` selects its next item by a click where it did so by the test's own hand: right after Tab on the last item the keys are nobody's.
- **The chains at random** (`ui/tests/keys.rs`, `chains`) failed 33 of 480 on the code as it was (trashed, opened, names of two items mixed, a name in the wrong item), and pass. The jobs that give names are held by the test through a seam of four lines in `rename::give` (`Keys::standin`, test builds only).
- **T-1.** The back-off of a place that gave no answer is a minute at the most (10, 20, 40, 60 s), and a request that waits for a reading to be old enough begins by itself then (`Asked::due`, a thread that sleeps until it).
- **T-2.** A reading that was given up and answers after a newer one for the same place has answered is not believed (`Asked::passed`): its late error does not replace the good listing.
- **T-3.** The notification of a copy out of the Trash names the folder it went to.

Limits: keys typed within a second after Tab on the last item, or after a refused name, are dropped also where the user had seen it (a press or Escape ends that at once). A command typed while a name's field has the keyboard is carried out as before (F5, Ctrl+L): only what is held or dropped for a name is never a command. `Keys::name_given` is called by an item's field; a bookmark's field says nothing, and there Enter and Tab are read from the keys and from the name being gone.

### Fix round 3 (the keys as a condition; what a third review of the above found)

- **N-1 to N-8: a condition read from the state, not a mode with exits.** Five reviews in a row found another path by which a key typed for a name acted on the list, each through an exit of the mode that fired while a name was still on its way. `ui/keys.rs` is rebuilt as "B-3" under "Review round 1: the window" now has it: `names_pending`, one name the keys are for, one routing place. What each fault was, and what closes it:
  - N-1 (Enter on a taken name, then the next item's name typed into it): a refused name leaves the keys nobody's for the run, and its name is marked anew.
  - N-2 (a second New folder while the first is made): the keys are for the newest thing asked for, known by its job; the first gets no field.
  - N-3 (the window losing and regaining the keyboard ended the naming): nothing ends a pending name but what it waits for, or five seconds.
  - N-4 (F2 before the renamed item is listed again): a rename is pending until its item is listed under the new name, and F2 waits as a command for that.
  - N-5 (a press ended the naming, and a field opened later and took what was typed): only what the keys are for is given a field by the window itself.
  - N-6 (F2 swallowed after Tab on the last item): after Tab with nothing next the run has not begun, and F2 is an entry. `a_name_is_changed_in_place` is in its old form there.
  - N-7 (the line that keys are dropped replaced by a job's news, or taken away while keys were still dropped): the line stays until the run has ended, and the news is shown after.
  - N-8 (F2 in a field, then Tab or an arrow in the next frame, sent the keyboard to another widget): the field tells egui at once which keys it keeps when it takes the keyboard back (`rename::take_keyboard`), and a field counts as having the keyboard only from the frame after it got it.
- **Expectations that the ruling reverses**, each changed in its test: keys typed while a job gives a name are dropped when the name is refused, where they were typed into the field that came back (`keys_wait_while_a_job_gives_the_name`; `a_name_that_failed_or_is_taken_…` has both ways to the filter now); after a refusal what is typed at once is dropped, so the tests that type on have a second's pause there (`a_name_is_changed_in_place`, `a_sheet_over_a_name_being_typed_…`, `a_name_that_failed_or_is_taken_…`, `a_name_among_the_results_…`), and where the field kept the keyboard what is typed takes the place of the name, which is marked (`q.txt` where it was `bq.txt`, `newq.txt`; `sub/b.txt` where it was `sub/ab.txt`); a press leaves a key typed after it waiting while the job still runs, where it was done at once (`no_key_is_swallowed_…`); a thing that was made gets no field in place of one the user asked for meanwhile, typed in or not (`what_was_made_does_not_take_the_place_…`); that a folder does not answer is said until the run has ended (`what_is_typed_on_…`). Two fixtures say what the keys are for, as the program's own act does: `slow_make` (one line), and the helper of `what_takes_the_keyboard_from_a_name_…`, which takes a field away by hand (a second's pause).
- **The chains at random** (`ui/tests/keys.rs`, `chains`) were extended first, and found the faults on the code as it was (N-1: seeds 436, 3343; N-2: 1166, 2596; N-3: 118, 824; N-4: 357; N-5: 1255, 1346; N-8: 137, 2849). A chain has presses (on an item, beside the items, into a name's field), the window losing the keyboard, a second New folder while the first waits, F2 in a field and straight after Enter or Tab, a name that is taken, the keys a name keeps and the list takes for commands, New file and New folder with selection, a bookmark's name, files removed and renamed from outside, jobs that end at once, late, refused or never (held by the test; real in a third of the chains, also in a folder that cannot be written to), keys alone or several in a frame, the three views, one pane and two. Every name asked for has a letter of its own and items are known by inode. The first 48 and those above run with the suite; `chains::many` runs as many as `CHAINS` says.
- **F2 typed while a name is pending is always an entry** (ruled after the round; `Keys::entry`, `App::nothing_to_name`). The chains had found F2 typed straight behind Enter naming nothing, the item having a name with a dot first by then and hidden files not being shown (or New folder with selection having moved it away), so that what was typed behind F2 were commands: F2, Home, ".", Enter, F2, "b", Delete trashed `b.txt`. Now the keys behind such an F2 are for the item it names, and if there is none when it is done they are nobody's, and the status row says "What was typed for the name is dropped: its item is listed no more". F2 typed with nothing pending and nothing to name is nothing as before, and the keys behind it are commands (`letters_after_f2_are_the_name_s` ends with that, unchanged). `f2_for_an_item_that_is_listed_no_more_…` runs; the chains no longer show hidden files, and those that found it (1683, 3501, 5802) run with the suite, 62 in all.
- **N-9.** What may begin and when to wake are looked for by one reading of the clock (`Asked::next`, `Asked::due`): a request that became old enough between the two was begun by neither. A place that gave no answer is read again by itself five times (six threads of the sixteen); after that only Reload reads it again (`Requests::anew`), and the pane says "This folder does not answer, and is not asked again: Reload asks it". This replaces the limit above that sixteen threads would be taken in time.

Limits: keys typed within a second after a name was refused, a field went away or Tab found nothing next are dropped also where the user had seen it; a press, Escape or the second ends that. A key that no text field keeps (F5, Ctrl+L) typed in a name's field is carried out as before. After a press the keys wait while a job that gives or makes a name still runs, five seconds at the most.

### Fix round 4 (the keys frame by frame, and the promise of a field)

What the re-review of fix round 3 found, in the merged code; "B-3" in "Review round 1: the window" describes the keys as they are now.

- **A** (a field that goes in the frame after it opened left the keys to the list): a field that was about to have the keyboard counts as one that had it, and an entry whose item is gone leaves the keys nobody's in any case.
- **B** (of two things made, the older one's end took the newer one's place in `App::to_rename`): only what the keys are for is put there (`Keys::to_be_named`, `App::finished`).
- **C** (what was made was awaited for two seconds, and then nothing was said): `LISTED_WITHIN` is gone; `NAME_WITHIN`, five seconds, holds for everything, and what is typed then is dropped and said to be.
- **D** (Tab with the release of a click in a name's field left the field): egui makes a clicked field a new one with no keys of its own, so the field says which it keeps in every frame that it has the keyboard (`rename::name_field`). And a field that got the keyboard in the frame in which the window lost it counts as new (`rename::frame_ends`).
- **E** (keys behind an Escape or a press were routed before that was done, and the same Escape or press was handled twice): `App::for_name` routes one event at a time, leaves the first that is not for this frame and all behind it untouched, and stops behind a press, a button let go, Escape and a command that ends a run. With that **an entry made by a press is an entry** (H): what is typed behind a click on New folder while another name is pending is the folder's name.
- **G**: each thing that is awaited has a clock of its own (`Due`). Escape right behind a refused Enter waits the frame until the field has the keyboard again, and closes it.
- **Every entry promises a field** (the revised sentence; it replaces "nothing typed, nothing swallowed" and "F2 typed with nothing pending is nothing"). New folder refused in a folder that cannot be written to, F2 with nothing selected: an arrow is the list's at once, a name typed blind is dropped and said to be, with why. `Keys::entry` is gone with the distinction it made.
- **J: a refused name goes when the user leaves its field** (`App::leave_refused`), where it stayed on its row in a field without the keyboard. This reverses "refused at once after a press it only says why and waits for a click".
- **Found by the chains**: where a press lands was looked up by `Context::read_response`, which between two frames knows the frame before the last; a press in the frame after Tab on the item that was named before was taken for one into the next one's field, and what waited for that was then done to what was pressed. `App::field_at` looks at the last frame.
- **The chains** have a third kind, frame by frame (`chains::FRAMES`, from seed 200 000): none, one or two frames after each step, listings late or in just one frame, what the test holds ending between any two frames, several events in one frame around a press, a release and Escape, two makings ending in the wrong order, Undo, the path, the filter and a tab. On the code as it was it finds A (200692, 200780), B (201476, 201529), C (200236, 200518), D (201826, 202051), E (201233) and the missing promise (200455, 202270); these and the first 24 run with the suite. A chain that fails or panics prints its seed and its steps.
- **Expectations changed**: `letters_after_f2_are_the_name_s`, `f2_for_an_item_that_is_listed_no_more_…` (the sentence said), `a_job_that_hangs_is_waited_for_once_…`, `keys_for_a_name_that_never_comes_…`, `a_name_that_failed_or_is_taken_…`; and a second's pause in `what_is_in_the_trash_is_not_changed`.

Decisions, where the ruling left room
- What waited for a field that does not come is dropped up to the first key that a name has no use for; that key and what is behind it are looked at anew, and since what is typed for a name within a second of the failure is dropped, x, Down, Delete behind a refused New folder moves the focus and deletes nothing. An F2 among them was for that name, and is dropped.
- While a refused name's field is there, an arrow does not end the run (N-1 would be back: Enter, Down, F2 and the next name would be typed into the refused one), and a command that does not lead away from it (F5) does not either.
- Ctrl+W is a tab's where no field came, as ruled; in a field it deletes a word. Typed blind for a name that does not come, it closes the tab. (Taken back in fix round 5.)

Limits: a listing that takes more than five seconds while a sheet lies over the window counts as late, as if the sheet were not there; the new thing then keeps its first name.

### Fix round 5 (a refused name and the next one)

What the re-review of fix round 4 found, with its reviewer's cures (2f12d41), and a plain test for each. Every one of the tests was seen failing without its cure.

- **New folder after a refused name renamed the old item**: F2, a taken name, Enter, Ctrl+Shift+N, `docs`, Enter made `bdocs.txt` of `a.txt`, and no folder. Where another name is asked for, a refused one is left first and its reason said (`App::name_waits`): `new_folder_after_a_refused_name_…`.
- **An arrow that left a refused name did so in the middle of a frame**: with Delete in the same frame, before it or behind it, `a.txt` was trashed. The arrow waits a frame behind a key of the field, and what is behind the arrow waits one too (`App::for_name`, `App::close_refused`): `an_arrow_that_leaves_a_refused_name_…`.
- **An F2 was taken out from among commands that are kept** (rare): of what waited for a New folder that is refused, an F2 behind another Ctrl+Shift+N is that one's, and stays (`App::nobody`): `f2_behind_another_new_folder_…`.
- **A name's field and the window's keyboard**: `Response::has_focus` is false while the window lacks the keyboard, so a field clicked in just then kept no Tab of its own. Its filter goes by egui's memory (`rename::name_field`), and a frame's `focused` by the events that the frame gets (`raw_input_hook`): `a_name_s_field_keeps_its_keys_…`.
- **Two jobs that wait for each other**: two New folders with selection that both ask held each other's question back for good. A job that asks holds back no other's (`App::names`): `two_jobs_that_make_what_is_to_be_named_…`.
- **Ruling: Ctrl+W typed blind for a name that does not come is dropped**, as every key that a name's field takes (there it deletes a word); on the last tab it asked the window to close. `ctrl_w_typed_for_a_name_…`.
- **The line about dropped keys says how to end it**: "… is dropped · pause, click or press Escape" (`HOW`, added in `App::dropped_one` alone). Delete pressed every half second never gets through, since each renews the second, and nothing said why. When the run has ended and the line still stands, those words are taken from it: they are no longer true.
- **The chains**: all three kinds, 3 000 seeds of each (20001, 120001 and 220001 on): 1 and 17 failed in the second and third kind, all by what the generator took for granted, and none fails now. The 17: its step "Ctrl+T and Ctrl+W" came within a second of a field that did not come, where Ctrl+W is now dropped and the new tab stays; the chain presses it once more after a pause, if the status row says that keys are dropped. The one (120678, one run in ten on a busy machine, and as often before this round): its clock went on by a second while the window still had frames to draw, so that two clicks a second apart came to it as a double click, which opened the file. A window draws those frames at once.

Seen with that, and left: Ctrl+W, like every key that a name's field takes, is also dropped in the new tab when Ctrl+T and Ctrl+W come within a second of the failure.

Limits, all three in one and the same frame, and left: a press into a name's field as a listing moves its row leaves the field; F5 in a name's field whose item goes from the listing counts as leaving it; a click into a field that is just opening overtakes the letters that wait for it, which then go in where it was clicked.

## Review round 2: how it looks

What the second look at every screen found (W-1 to W-12), and what was built for each. Looked at off screen in Gruvbox dark and Solarized light at 1100×700, 700×500 and 520×360, tiled alone at 5120, and the chosen segment's contrast also in Catppuccin Mocha and Latte.

- **W-1. A row of the list is one thing** for every button and for a drop (`Drawn::whole`): the other button anywhere in it selects it (unless it is one of several selected) and opens the items' menu, the middle one opens a folder in a tab, and a folder's whole row takes what is dropped, outlined, with its line in the status row. A press beside the name that is let go over another row does nothing, whichever button (the rule of B2-4, now for all three). Under a drag only what takes it lights up: a file's row does not. The grid and the columns are as they were. **The folder's own menu** is in three places: under the rows (`items::rows` leaves a row's height of empty space after the last, also when the list scrolls), on the crumb of the place shown (the other button: `Cmd::FolderMenu(at)`, which drops the selection as the empty space does; a place that is no folder has its one crumb), and its Paste, Open terminal here and Properties are in ⋯, in the groups that were there (after New file; after Add to bookmarks). In ⋯ they act on the pane as it is when chosen, as every entry there: with something selected Properties is the selection's, as its key is.
- **W-2.** A search's Location is the folder from the one searched on (`.` for that itself); Recent and the Trash say the whole path from `~` on. A path too long for its cell is cut at its start, before a slash (`list::tail`).
- **W-3. The chosen one of several** is `marks::segments`: joined segments, the chosen one filled with the accent and written in `t.on(accent, bg)` (`marks::chosen`, which the toolbar's view buttons take their fill from too: `marks::chosen_button`). The settings' three choices, the tabs of Rename and the formats of Compress are drawn with it. Text on the fill: 5.5:1 in Gruvbox dark, 3.4 in Solarized light, 8.3 in Catppuccin Mocha, 4.3 in Latte. The current crumb and the sidebar's place are as they were.
- **W-4.** `menu::more` paints a band of the card's fill 14 high at a cut edge, the arrow on it, and a fade under it; what Tab or an arrow reaches is scrolled clear of the band (`menu::into_view`). The jobs' few lines keep the fade alone (`menu::more_lines`).
- **W-5. One note** in the middle of the view for all of it (`items::nothing`, drawn by `interact`, so in every view and each column): reading, a folder that can't be read or does not answer (these two in `error`), a search that has found nothing yet ("Searching…"), and the empty states as before. `ui::unread` and its line at the top left are gone; the list keeps its headers. The note wraps in a narrow column. A view with such a note is the view it would be if it were empty: its space takes a drop and has the folder's menu.
- **W-6.** In what the row shows only (`jobs::line`, `fraction`, and the row's own `named`): a job whose things are not counted (Extract, Compress: the engine knows how much of the archive was read, no more) says the rate and no time left, its bar moves by itself once all is read and it still runs, and the row does not repeat the name that the title has.
- **W-7.** `names::count` and `names::items`: from 10 000 up a count is "12,345". Used in the status row, the list's Size column (104 wide for "200,000 items", 98 before), a job's row and title (`ops::what`), Properties and Quick Look (`sum_lines`), the preview, the Trash's strip and the titles of sheets (`act::counted`). Not in `jobs::news` (another line of work is rewording it).
- **W-8.** `menu::beside_handle`: what scrolls in a `Ui` ends 8 short of the edge while there is a handle (egui's `floating_allocated_width`), in the list, each column, Settings and Properties. The list's headers end with the rows (`items::gutter`, the frame before's). Not the icons, whose tiles have their own margin.
- **W-9.** The filter's field has "Filter" in `dim` before what is typed and a ✕ that does what Escape does (`App::end_filter`; not for Tab); the status row says "9 of 26 items" (`Pane::unfiltered`: hidden files are not among the 26 unless they are shown).
- **W-10.** A tab's × is drawn on the tab shown and the one under the pointer; its hover text is the folder from `~` on; the other button has Close, Close others (`Cmd::CloseOtherTabs`: each can be opened again) and Duplicate (`Cmd::DuplicateTab`: after it, and shown). None has a key.
- **W-11.** New folder is a button left of the views in a window 700 wide or more (a folder with a plus: a plus alone is the new tab's). Greyed in Recent, the Trash, among results, and in a folder that can't be written to: `App::can_make` asks the worker (`Req::Landing(None, folder)`, as a drop does) once for a folder and again whenever it is listed, and takes it for writable until the answer is there.
- **W-12.** An archive's menu has Extract here and Extract to… after Open with. Paste is in a folder's menu ("Paste into folder") and the folder's own, not in a file's or that of several. New file is an entry while there are no templates. Sort by says ↑ or ↓ after the key it goes by. **The path field**: ↓ and ↑ go through what Tab found (`PathField::step` in `rustop-common`, `Cmd::Candidate`, sent by the field as Tab and Enter are: plain arrows are not in `cmd::for_key`, whose test says so, and are the field's own keys); each is put into the field as it is come to, so Enter takes it and Tab goes on from it; what is selected in the field is in the text's colour (`marks::strong_selection`); its error is "“~/nope” can't be opened: no such file or directory". Properties: "1 folder could not be read and is not counted", "Links have no permissions of their own: 2 are left out." A job that ended with things left out is called by what it did (`jobs::done_title`: "Copied 0 of 4 items", "Nothing was copied" of one), in `text`, and only "4 items were left out" is in `error`. Quick Look says "A frame of the video" under a video's thumbnail. Hidden files that are shown have their names in `subtle` (`items::name_ink`) and their icons veiled (`items::veil`), in all three views. The wheel beside an open menu is taken out of what egui is given (`App::wheel_is_a_menu_s`). A bookmark has Open in new window.

Left
- **W-6, the member being written**: the engine runs `bsdtar` without `-v` and reads only its complaints; the row cannot know which file it is at. It needs the engine's `child.rs`.
- **W-12, Quick Look on a video**: the frame is drawn no larger than the thumbnail is, as before. What is blurred is the thumbnail itself: the desktop's thumbnailer enlarges a small clip to the 1024 it is asked for, and the video's own size is not known here.
- **W-12, one undo for New folder with selection**: the undo stack is a list of operations, one a job, and this is two jobs (the folder, then the move into it). One undo for both needs an operation of two steps or a mark on the stack: a new mechanism, in the engine's files. `a_new_folder_with_the_selection_is_undone_in_two` stands.
- **W-8 in the icon view**: not done; a tile's fill ends 3 from the edge.
- In ⋯, Properties with something selected is the selection's, not the folder's (its key's meaning): the folder's own is on the crumb and under the rows.
- The test tool sends Alt, a letter and Alt's release in one frame, and the letter then also finds a name (Alt+P selected `porto-bridge.jpg`): `items::keys` goes by the modifiers at the frame's end. Not met with a real keyboard; not changed.

Measured (release, 1100×700, off screen, a folder of 20): 105.6 MB resident at rest (105.4 MB before the round), 0.0 % CPU and no tick in ten idle seconds. At rest the window differs from before the round only by the new button and the Size column's six points (sidebar, status row, toolbar's left half and the Kind column compared pixel by pixel: the same).

## Review round 2: the merge

`file-explorer-ui` (input, threads, drag and drop; then how it looks) merged into `file-explorer` (the user's data, the sheets, pictures, the shared library), and what each of the three had to leave because it lay in another's files. The rebuild of the keys typed for a name (`ui/keys.rs`, `ui/rename.rs`, `worker.rs`, `ui/tests/keys.rs`) is another line of work that comes after this: none of those four files was changed here.

What conflicted
- **This ledger**: both sides appended. All three sections are kept: the user's data, then input and threads, then how it looks.
- **`ops/mod.rs`**: `counted` (this side: the one function, a name on one line) against `what` with `names::items` (the other). `counted` it is, with the other side's grouped digits (`names::items`); `Op::CopyOut` has its words through it.
- **`ui/act.rs`**: `counted` is this side's one-line adapter to `ops::counted`.
- **`ui/jobs.rs`**, four places. `begin`: this side had moved what a row is made of into `Row::of`; the other side's `Op::CopyOut` is added there to what puts things at a place. `line`: this side's `stands` ("Paused", "Waiting for an answer") and the other side's rule that the time left is said only where the things are counted. `Row::draw`: both, and the other side's `named` and two inks. The tests of `a_row_s_words`: the other side's three new lines, in this side's form of the call (`None`, `Some("Paused")`).
- **`ui/quicklook.rs`**: the imports of both (`names::items` for the counts, `is_svg`).

What merged without a conflict, and was looked at
- **Tests**: 724 pass after the merge, which is 640 + 32 (this side) + 52 (the other). By name, every test of either side is there. None was deleted or weakened, and no expectation of either side changed.
- **`Op::CopyOut` against what the status row says** (this side's `news`). A copy out of the Trash puts each thing at a place, so it is among `makes`: "Copied 3 items", "Copied 3 items · 2 left out", "Nothing was copied: 3 left out", and nothing when the user's own Skip left everything out. Those four are in `what_is_said_of_a_job_that_did_all_some_or_none_of_it` now. In the engine it goes through `transfer`, so through this side's checks of a job's own sources and of links.
- **The title of a row that stays, against `makes`** (one thing the two sides had built apart, and the only code in the merge commit beyond the conflicts). The other side's `done_title` counts what was made against what the job was given ("Copied 3 of 4 items"), and was written when `makes` meant one thing made for each given. This side had since put Compress and Extract among `makes`: merged as it was, three things compressed with one left out read "Compressed 1 of 3 items" (the archive being the one thing made), and a move to the Trash that moved nothing kept the title "Moved 3 items to Trash" beside a status row that said "Nothing was moved to Trash". `Row::each` says whether a job makes one thing for each; `jobs::ended_title` gives `done_title` that, and says what the status row says where none of it was done (`Row::undone`). Test: `a_row_that_stays_calls_the_job_as_the_status_row_did` (seen to fail with "Compressed 1 of 3 items").
- **`trash::records()` gone, `forget_gone` changed**: `ui/drag.rs` as merged calls `forget_gone(out.items, …)`, and nothing of the other side's drags asks for the records.
- **The sheets**: the first button that Tab reaches is Cancel (`frame::button_row_from_first`) in the sheets whose choices are now joined segments too; seen off screen (below). The bands at a cut edge of Properties and Settings, and `menu::into_view`, stand with this side's error sentences there.
- **Quick Look**: this side's `is_svg` for the line of pixels and the other side's "A frame of the video" are in one `match` and do not meet. `session.shown` is `pub(super)`, as this side needs it.

What was left across the split
1. **The link rule's record.** Fix round 4 above now names the one form that remains and is allowed, and no longer says that the rule refuses it; the manual's Limits has its line. In the property test each case sits four folders down in folders of its own (`<seed>/in/in/in/forest`), so a link's text that leads up and out of the forest finds nothing, whatever lies in the temporary folder of the machine. The seeds give the verdicts they gave: 975 of the 3000 cases replace something, 980 things in all, and a sum over every seed's verdict is the same before and after (printed once, not kept in the test).
2. **One function for counts** (`names::count`) is now used by what the status row says of a job ("10,000 replaced", "11,999 left out", "10,500 deleted for good", "11,000 kept under another name", what an undo left out, how far a rename of several got), by the search's count of what could not be read, Rename several, Properties ("N of the M are not yours", the links left out), "Open N files?", the folders a launch asks for beyond twenty, and the question before closing. W-7's "not in `jobs::news`" above no longer holds.
3. **New folder with selection stays two undos**, with its line in the manual's Limits. **W-8 is done in the icon view**: while it scrolls, the tiles are laid out in what the handle leaves (`menu::beside_handle`; the room is remembered from the frame before, `items::leaves`, which `items::rows` now calls for the list's headers too). W-8's "not the icons, whose tiles have their own margin" above no longer holds: that margin is 3, and the handle is 4 wide at rest and 10 under the pointer. Test: `rows::the_icons_end_short_of_the_scroll_handle_when_there_is_one` (the room right of a line's last tile against the room left of its first: the same while all is in view, 8 more while it scrolls).
4. **W-6, the member being unpacked: left.** `ops/child.rs` does not read `bsdtar` line by line for its progress: how far it is comes from `/proc/<pid>/io`, and of what it writes to its standard error only the last 64 KiB are kept, as bytes, and taken apart into complaints after it has ended (each begins with `bsdtar: `, and "a name in one can have a newline"). With `-v` the names of 60 000 members would push the complaints out of what is kept, and a member's name with a line break in it would read as a complaint: what was left out, which the status row counts, would be wrong. Showing the member needs the reader to take lines apart as they come and to tell a name from a complaint, which is not a small change. The manual's Limits says that the row has the speed and not the file.
5. **Two `shortcut:` comments are gone with what they named**: what Empty Trash waits with, and that the question before closing lies over a sheet, were kept in egui's data because `ui/mod.rs` was another fixer's. They are fields of `App` (`to_empty`, `closing_over`). Every other `shortcut:` in `file-explorer/src`, and the one this branch added to `rustop-common` (emoji of a colour font), has its line in the manual's Limits; one was missing (a menu opened on tens of thousands of files goes on looking at their types) and is there now.
6. **The manual** was gone through against the code, with the sentences of the two other fixers: the list's row and the three ways to the folder's own menu, the New folder button, a tab's menu, the filter, where a search's results are, the path field's arrows, what a menu does when the selection under it changes, a folder that does not answer and when it is asked again, a copy out of the Trash, a drop let go too soon, what a job's row says while it runs and after, grouped counts, capitals-only renames, and the keyboard in a sheet. The paragraph on keys typed ahead for a name, and its line under Limits, are as they were, under a comment for whoever merges the rebuilt keys. The hand-over list ("What is yours to do") has what changed for the notification daemon and the launcher, and that file-preview and the shared file picker still draw an SVG in their own process without a limit of time.
7. **The screenshots**: all ten that the two READMEs name are there. Four were opened (`list-dark`, `icons-light`, `properties-dark`, `split-light`): each shows the window as it is (the New folder button, the Size column, the job's row, Close and Apply). Nothing of this side's changes shows in any of them (a sheet's buttons are where they were: only the order in which Tab reaches them changed), and the icon view's change shows only while it scrolls, which none does. None was retaken.

Tests that failed now and then: three, and in each the test was wrong, not the program
- `hangs::the_free_space_of_a_mount_that_hangs_is_asked_for_again_only_after_a_while` failed once, in the root `make test` (the suite took 30 s there, 18 alone): two requests unanswered where one hangs. **The test was wrong, not the program.** Its helper counted what the worker had not answered right after a frame, having waited only for the toolbar's question (whether the folder can be written to); what else a listing asks apart is answered in a moment too, and a busy machine had not had that moment. The count is now given it: nothing new is asked while it waits, so the number only falls, and more than hang after five seconds still fail the test. With eight whole runs of the suite at once beside it, the one test failed 11 times of 60 before and 0 of 60 after. The five expectations that use the helper are as they were.
- `devices::a_mount_that_comes_or_goes_says_what_was_not_renamed_in_the_folder_left` and `merged::a_job_s_end_has_the_sidebar_read_again` failed together, once, in the sixth of ten whole runs in a row (a run of ordinary length; another checkout's tests were running beside it). Neither came back in 25 more whole runs in a row, in five at once, or in 100 runs of the two alone under load, so each was made to happen. **The first** looked at what UDisks2 had been asked right after the click that starts the thread which asks: with that thread held back 0.3 s it fails as it did (`([], Some("half.txt"))`), and it is the only test of its file that does, since every other reads what was asked after an answer was sent. It now waits until the stand-in has been asked. **The second** wrote the bookmarks file and expected the sidebar not to have it yet, without knowing that the sidebar's first reading, asked for as the window opens, was over: with that reading held back until after the write and the frame until after the reading, it fails at the same line. It now waits for that first reading, as `devices::the_free_space_follows_the_place` has done since D2-7. No expectation of either changed. (The worker was changed only for the length of that experiment, and is as it was.)

Decided beyond the brief
- **Enter presses the button that Tab is on**, whichever it is: Tab, Tab, Enter in "Delete … for good?" deletes. That is as it was and as a keyboard is used; what this round made sure of is that the first Tab reaches Cancel and that Enter without Tab presses the outlined button, which is never the one that cannot be taken back. The manual says all three.
- The meeting point of the two titles is in the merge commit, since the merged code was wrong without it; everything else is in commits of its own.

Looked at off screen (release build; Gruvbox dark and Solarized light; 1100×700 and 700×500; `FILE_EXPLORER_MOUNTS=/dev/null` checked in every call; stand-ins first in `PATH` for `gio`, the terminals and the dialogs, of which only `gio mime` was ever asked; my instances stopped by pid):
- The other button far right of a name in a row (the item's menu, the row selected), on the room under the last row and on the last crumb (the folder's own menu, each time): both schemes, both sizes.
- A file dragged onto a folder's row far from its name: the whole row outlined, "Moving “note-04.txt” to “Taxes”", moved, "· Undo"; held there longer, the folder opened and took it (dark 1100, light 700).
- "Delete … for good?" and "Delete 5 items in the Trash for good?" with the keyboard alone, both schemes: Cancel is outlined; Tab reaches Cancel, Tab again Delete or Empty Trash, Shift+Tab Cancel again; Enter or Space on Cancel, Enter without Tab, and Escape each give it up with nothing deleted; Tab, Tab, Enter and Tab, Tab, Space delete (the Delete sheet only: the Trash was never emptied).
- A link `docs/report.txt` → `../report.txt` copied over the `report.txt` it leads to: the question; Replace (by a click, and by five Tabs and Space); "it leads to, or into, what it would replace"; Skip; the row "Nothing was copied · 1 item was left out" and the status row "Nothing was copied: 1 left out"; the file as it was.
- A folder with a good SVG, `LOGO.SVG` and one of a billion nested shapes: the two have their thumbnails, the third its type's icon, and no child was left; Quick Look draws `LOGO.SVG` and says "SVG image · 161 B", with no pixels. (This hostile file was given up within a second and a half, not after ten: the ten seconds are the test's.)
- Settings and Properties at 520×360, both schemes: the joined segments, the band with its arrow at the cut edge, what Tab reaches scrolled clear of it.
- 12 000 files duplicated: "Copied 12,000 items · Undo", then "24,000 items · 12,000 selected, 0 B"; as icons, the last tile of a line ends left of the handle with the pointer on it.
- At rest (1100×700, a folder of 8): 0.0 % CPU, no tick in ten seconds, 105.9 MB resident.

Not checked: a job's row of 12 000 while it ran (it was over within a second); the hostile SVG that takes its whole ten seconds, off screen; any device, real application, terminal or portal; the other agent's keys.

### The keys, merged

`file-explorer-ops` (eb317a8: whose the keys are as a condition read from what is pending, `App::names_pending`, one place that routes each key, the chains at random, and a silent place read again by itself five times) merged into this branch after the merge above. Its two parts of the ledger ("Fix round 2", "Fix round 3") stand inside "Review round 2: input, threads, drag and drop", where they belong.

What conflicted
- **This ledger**: both kept; the other side's two parts first, since they continue the section they follow.
- **`ui/jobs.rs`**, `begin`: this side's `Row::of` makes the row; the other side's one line for it (`into` of a copy out of the Trash, so that its notification names the folder it went to) is added there.
- **`ui/mod.rs`**: this side had taken `unread` and `note` away (the view says all it has to say in its middle, `items::nothing`); the other side had given `unread` a sentence, "This folder does not answer, and is not asked again: Reload asks it" (`Pane::given_up`). The functions stay away, and the sentence is in `items::nothing`, with a line in `an_empty_view_says_why`.
- **`ui/tests/hangs.rs`**: both sides had repaired the same test (`the_free_space_of_a_mount_that_hangs_…`) for the same reason. This side's form is kept (the helper that gives the count its moment), which the file's other test uses too.

Tests: 746 pass and 5 are ignored after the merge, which is every test of either side by name (730 and 696 names, 751 together). None deleted or weakened; no expectation of either side changed.

Where the two lines of work meet, each looked at
- **A press is a press wherever it lands.** The keys know a press by its event (`Event::PointerButton`, any button), before anything is hit: that the list's row is now the item's for every button, and that the room under the last row is the folder's, changes nothing for them. Pinned by `keys::the_other_button_in_a_row_is_a_press_as_any_and_its_menu_leaves_no_key_for_the_list`: the other button far right in a row gives the name that is being typed and opens that row's menu; it takes back the field that Tab had planned, and what is typed behind it in the same frame is no name's and no command's; the same under the last row. What is typed while the menu is open is the menu's, and Escape closes it and does no more (the row stays selected, nothing waits, nothing is trashed).
- **New folder from its button is the entry that its key is**: the button sends `Cmd::NewFolder`, which is `App::make`, which says whose the keys are (`App::new_asked`). The press, the name and Enter in one frame name the folder (`keys::new_folder_from_its_button_is_named_by_what_is_typed_behind_the_press`).
- **One difference, which is the press's and not the button's, left and not decided.** What is typed behind a press is routed in the frame it comes in, before the press is done (it is *drawn* a frame later: `first_part` cuts there). With nothing pending it is passed on, and is held for the folder when the next frame routes it again. With a name pending at the press (a field open, which the press gives; a rename or a making still under way) it is held as commands in waiting, and the ask that the press then makes drops what waited, as every ask does ("What was typed is dropped", which the job's news replaces a frame later). Nothing is a command, the folder is made, its field waits; but the name typed for it is lost. The same holds for New folder or Rename chosen in a menu by a click. Within the letter of the rule (held or dropped, and said), so not changed here; the cure would be to route what follows a press only in the frame after it. Ignored test: `keys::what_is_typed_behind_a_press_on_new_folder_while_a_name_is_pending_is_the_folder_s_name`.
- **A name that a press gave was given before the press chose anything: fixed where it did not hold.** Found off screen, by the other button on a row while a name's field was open: the name was given, the row selected, its menu opened, and a moment later the menu closed by itself with the renamed item selected. The driver's press and release came in one frame. The field gives its name as it is drawn, but the job that gives it was begun after the click had chosen in that same frame; so it took nothing for chosen since it began, and selected what it had renamed when it ended, over the row the user had clicked (with the first button too: the next Delete would have been for the renamed item). With the release a frame later, as the window's tests and the chains made every click, the order was right. Now the job of a name given by a press counts from the choice before that frame (`App::chosen_before`, set as a frame begins; `rename::renamed`, three lines). This is the sentence of the generator's own model ("a name that a press gave was given before the press chose anything") made true in one more place, and was in neither side alone a fault of the merge: it is older than both. Tests: the chains below, and both buttons in `keys::the_other_button_in_a_row_…`.
- **A job's question that waits for a name** (`App::names`, this side) **and a job that fills a new folder counting as one that names** (`Row::names`, the other side): the filling job's own question is not made to wait by itself (`but`), so the two do not wait for each other. But it does wait while another name is typed or another thing is to be named, which is this side's rule, and that is what the chains met (below).
- **The moment in which keys are dropped after something was shown or a question went by itself** (`drop_stray_keys`) comes after the routing: a key that is held for a name in that moment is not dropped with the rest, and reaches its field. Left: it is the name's.
- **The view's sentence for a place that is asked no more**, above. **The path field's arrows** are the field's own keys, as every key of a path's field is whatever is pending.

The chains
- The 62 of the other side are as they were, step by step (their seeds make the same chains: what is new is drawn only from `chains::ROWS` = 100 000 on), and pass.
- **From seed 100 000 on** a chain also does: the other button on an item, in the list anywhere in its row, and Escape for its menu (which must close it, leave no key on its way, and leave the selection as the press made it); a press in a row beside the name; either of those with its release in the frame of its press, half of the time; a press, of either button, on the room under the last row; and a press on the New folder button with the name's first letter behind it in the same frame (real jobs, and only where the button is not greyed). In 300 of them: 258 presses of the other button on items, 45 in a row beside the name, 73 under the last row, and in 600 of them 70 on the button, each of which began a folder.
- **On the merged code as it was: 2 of 6 000 of the new chains and 1 of 4 000 of the earlier ones failed** (103696, 104143; 799), all three the same way and none by a step that is new: "a job that no name asked for runs or asks". New folder with selection, its item removed or renamed from outside, and the chain ending with a name half typed: what fills the folder asks about the item that is gone, and its question waits for the name to be given or left (`App::names`), which nobody does once the chain has ended. That is this side's rule working, and the generator's end did not know it: it now leaves such a name with Escape, so that the question comes and is left unanswered as every other; and `let_go` no longer spins for two thousand frames on a question that will not come. No program code changed for it. The three run with the suite.
- **With presses whose release comes in the same frame: 25 of 3 000 of the new chains failed** (100707, 101478 and others: "what the press selected is not what is selected once its menu is closed"), which is the fault above; its fix is the rule applied in one more place, so it was fixed.
- **After both: 6 000 new chains (100001 to 106000) pass, and 6 000 of the earlier ones (1 to 6000).** The suite runs the 62 of before and 29 more: the first 24 of the new ones and the five named here.

Decided, and left
- The generator's end now leaves a name that is half typed when a job asks in vain: an adaptation of the test to this side's rule, not a changed expectation of any chain.
- What is typed behind a press that asks for a name while another name is pending is dropped (above): left under its ignored test, for a ruling.
- Two notions of "a name is being typed or on its way" now stand side by side: `App::names` (what makes a question wait; no limit of time) and `App::names_pending` (whose the keys are; five seconds for each thing on its way). They agree on what they look at. They were not made one here.
- The suite takes about 24 s where it took 18: the chains are 91.

Looked at off screen (release build, Gruvbox dark and Solarized light, 1100×700, the driver): Home, F2, "x", Tab, "y", Enter in one burst (`x.txt`, `y.txt`); a press on the New folder button with "nx" and Enter behind it at once (a folder `nx`); F2 and "q" on that folder, then the other button far right in the row of `x.txt` (the folder is `q`, "Renamed “nx”", the row of `x.txt` selected with its menu open; Escape closes the menu and the row stays selected). At rest: 0.0 % CPU, no tick in ten seconds, 106.1 MB.

One failure that is not explained: in the ninth of the first ten whole runs in a row on the final code, the test of the 62 earlier chains failed once. Only the line of its panic was kept, not which chain or why. It did not come back in 30 more whole runs in a row, in 80 runs of the two chain tests alone, or in the root `make test`; the same 62 seeds pass in every hunt. Whoever sees it again: the assertion prints the chain and its steps.

Not checked: the silent place's five readings and its last sentence on a real mount that hangs (its table and the view's test); a touchpad, whose tap may be what puts a press and its release into one frame.

## Review round 3

The third and last reading of the whole program, and what was done about it. (The keys typed ahead for a name have a section of their own, by another hand.)

The user's data
- **A3-1: nothing is deleted for good that a running job still takes elsewhere.** `Op::needs` and `Op::deletes` say what a job takes and what it can delete, `Op::waits_for` whether two of them harm each other: the same thing, one in the other, or anything in a trash while anything is taken out of one. `App::must_wait` asks that of every running job (paused and asking ones too) in `App::begin`, where every job starts, in `App::again`, so that a refused undo stays on its stack, and in `App::confirm`, so that nothing is asked that would then be refused. Both orders are refused, none waits. It counts as taking out of the Trash also when Copy and Paste or a copy out of a trashed folder does it (`Op::Copy`). Beyond the Trash the same loss was there for Delete on what is being moved to another drive, and for Move to Trash where there is none and the user says Delete: the same rule.
- **Another window is another process, which the window's check cannot see.** The engine marks the trash's `files` folder with a lock for the whole of a job (`trash::busy`): shared to take out, alone to delete. It is taken away explicitly and not only closed, since a program that is just being started has the open file for a moment too (found by two tests failing now and then).
- **Pairs that were looked at and lose nothing**: two restores of one item, a copy and a restore, a copy or move with a Trash or a second move of its source (`two_jobs_that_take_one_thing_leave_every_file_somewhere`); Empty Trash while something is being trashed (what came after the count stays, and a record whose file comes later is known: tests of earlier rounds).
- **A3-2.** What undoes a move that merged folders is `Op::MoveBack`, with the mode of each folder that went; they are set once all is back in them. Any other folder made for what goes back (`trash::with_parents`) is 0700.
- **A3-3.** `trash::IN_PART` is what an interrupted deletion fails with once something is gone. Only Move to Trash lists it: a cancelled Delete is what it says.
- **A3-4.** A link moved to a place that is reached through itself is moved to the real place, and that is what is recorded.
- **A3-5.** No record of failure for a child that was not started or was stopped for its time. So that a hostile SVG is ended by its processor limit (10 s) and not by the clock, it is waited for 20 s.
- **A3-6.** (Taken back: see "Review round 3: how it looks".) An undo of which everything was skipped stays on its stack. Not one that nobody was asked about since it can never be done (gone from the Trash, no Trash there): it would be in the way of every undo before it. Left: one whose file another program deleted is asked about each time, and is in the way.
- **A3-7.** A warning is listed once after Retry; a closed folder deep in an archive is merged (`Run::unpacked`). `names::shown` and `ops::counted` are the one of each. Recorded as limits: the mode of a cancelled folder, the size summed without Pause.

The window
- **B3-1.** A band that begins ends the one before; what another launch asks for waits while a button is down.
- **B3-2.** The five readings by itself (fix round 3 of round 2, N-9) never happened and are not promised any more: `RETRIES`, `given_up`, `anew` are gone. `DEAD` (60 s) parts "is slow to answer" from "does not answer". What went with them is the cap on one place: (since changed, below: `OF_ONE`).
- A late reading could still be believed in the instant between the newer answer being sent and its being noted (a test failed once): the older ones are passed before the newer one is told.
- **B3-3 to B3-5.** Fifty closed tabs; the New folder button keeps its last answer until the next; only closing the tab shown gives up the path typed.
- **B3-6.** All held, the column too: left by Up or a click while a change of it was still to be read, it kept its old listing.

The whole
- **C3-1.** A folder has no "Opens with"; a default that is read back as another than the one picked is said.
- **C3-2 to C3-4** are the manual's: removing the program, `make install` for all, the table of what each program has.
- **C3-5.** (a) said now; (b) and (c) did not hold (tests of round 1 pin both); (d) a limit in the manual.

## Review round 3: how it looks

Three decisions on the section above
- **The refusal names the job**: "Wait until “Copying 3 items” has finished" (`Op::waits_for`); a job that is paused or asks counts as running. Two deletions in a trash are refused too, by "Wait until what is being deleted has gone", before the second is asked about: the lock in the trash is one deletion's alone, and it was refused after its question with a false reason. Of another window it is only said that the Trash is in use.
- **A3-6 is taken back.** Skip gives an undo up, Cancel keeps it: kept after Skip it would be in the way of every undo before it. Cancel also keeps one of which something was skipped first and nothing done.
- **The cap on one place is back** (`worker::OF_ONE`, six readings without an answer), without the retries. (In tests eight of a kind run at once in place of three, or the cap could not be met.)

The findings
- **Y-2.** `frame::button_row_from_first` draws the one outline itself, after the buttons: on the one with the keyboard, else on the default, also under the pointer. Which button destroys is known by its label (`sheets::DESTROY`) and handed in. `button` and `button_row` are as they were.
- **Y-3.** `Question::Failed` has `helps`; the engine's own failures that a retry cannot mend are `ErrorKind::InvalidInput`. Three sentences, since a way can also only come by what would be replaced: "is a link to", "leads into", "leads through what it would replace"; and one for a link that is being made. "A folder and a file can't replace each other" is never asked about: it is left out and listed. A link is called "Link" in the conflict.
- **Y-4.** `Progress::alone`, said by the engine, which knows what is a folder.
- **Y-5.** What the status row says after a job, as it is now:

| Job | All of it | Undone, done again |
|---|---|---|
| Copy, move, link, restore of several | "Copied 3 items" | "Undone: moved 3 items to Trash", "Redone: copied 3 items" |
| The same of one, under its name | "Copied “a”" | "Undone: moved “a” to Trash" |
| The same of one, under another (Keep both, a duplicate, a link) | "Copied “a” as “a 2”" | "Undone: moved “a 2” to Trash" |
| A rename of one; of several | "Renamed “a” to “b”"; "Renamed 3 items" | "Undone: renamed “b” to “a”" |
| Several, some under other names | "Copied 3 items · 1 kept under another name" | |
| Cancelled | "Copying 3 items was cancelled · 1 left out", and its row "Copying 3 items was cancelled" | "Undo: … was cancelled" |

  What an undo could not do is said as before ("Undo left out “a”: …").
- **Y-6.** `items::lights` is the one condition, `items::follow_hand` keeps it: a choice made in a frame without the pointer puts the light out, and the pointer's next move lights it again.
- **Y-7.** `QuickLook::scrolls`, from the frame before.
- **Y-8.** The Location of what lies in the searched folder itself is its name. "Empty Trash…" in the menus and over the list. "The Trash is empty", but "Nothing to restore" where things lie in it that cannot be (`Pane::leftovers`). Properties' Location and "Was in" from `~` on. "This picture can't be drawn". The detail of a question in `text`. Settings that scroll end with the card's margin. A list always keeps the 8 px of the scroll handle.
- **SVGs behind a hostile one**: see the limit in the manual. Thumbnails and the preview pane share one thread, and Quick Look has one of its own, which also finishes the SVG it is at before it looks at the next item.
- A button counts as down only while the pointer is in the window (`items::held`): its release outside may never be told.
