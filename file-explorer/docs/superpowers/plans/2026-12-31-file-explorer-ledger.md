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
- `shortcut:` a pane sorts on the caller's thread. 200 000 files, release build: a listing 340 ms, a filter's letter 40 ms, grouping by kind 470 ms. If the worker calls `order::sort` with the pane's sort before it answers, the pane's own pass over a list by name has little left to do.
- A reload drops the folders' counts (`items`) until they are counted again.
- `selected()` walks every entry (28 ms with 200 000 selected): keep its answer for a frame rather than call it per row.

Not checked: nothing on screen, since nothing draws this yet.

## Task 2: A window that browses

Decisions
- **A path at launch** is looked at by the worker, not before the window: `Req::Find` with an empty text asks what `from` itself is, whatever bytes it has. A folder is shown; a file's folder is shown with the file selected; a path that is not there is shown as the folder it would be, with its listing's error. `--select` needs no look (the parent, and the name to select). Such a start has no history: Back does not lead to the file. Only the first path is used until there are tabs.
- `--new-window` and `--service` are parsed and not yet acted on; the lock is the template's (a second launch focuses the window). Task 19.
- **Keys.** A key is a command or a widget's, never both: `cmd::for_widget(key, mods, typing)` says whose it is while something has the keyboard, and a key that is a command is taken out of egui's events, so no widget drawn afterwards acts on it too. A text field has the keys without Ctrl or Alt, and the Ctrl keys egui's fields edit with (A, C, H, K, U, V, W, X, Y, Z, the arrows, Home, End, Backspace, Delete). A button or a header reached with Tab has only Enter, Space and Tab (changed in Task 3: it had every key without Ctrl or Alt, which took the arrows from the view): every other key is a command or the view's, as if nothing had the keyboard. Escape, the function keys and every key with Alt are commands everywhere (Alt+Left in the path field goes back; egui would move a word). A task that adds a key which a text field also uses adds its line to `a_widget_s_keys`. A held key's repeats are no commands. An open menu takes every key. `/` or `~` typed while nothing has the keyboard opens the path field with it. egui's own zoom of the whole window (Ctrl with +, − and 0) is turned off: those keys are the icons' size.
- **The path field** closes on a click anywhere else and on Escape. Enter on a path that is wrong keeps the field, focused, with the error under it; an answer for a text that was typed on or given up is dropped. A typed name that starts with a dot turns hidden files on, so that it can be selected.
- **Rows.** Only the icon and the name select (the spec), the fill is the whole row's; a click on empty space selects nothing. The hover fill goes by the frame before (the name's width is known only once it is laid out).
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
- `shortcut:` only the first path of a launch; every view is the list; Open goes into one folder and does nothing for files; one window, by the template's lock.
- The status row calls `Pane::selected()` once a frame, which walks every entry whenever something is selected.
- Measured off screen, release build: 95 MB at Home, 176 MB with 203 000 entries, 447 MB with a million; 0.0 % idle; a million files took long enough to see "Reading this folder…".
- The row under a pointer that does not move keeps its old hover fill for a frame after the entries change.

Not checked: a place that is no folder on screen (nothing leads to one yet; a test runs `Go(Trash)` to its "not built yet"); a touch screen's long press; a mount that hangs; the side buttons of a real mouse (the virtual pointer's were Back and Forward).

## Task 3: Selecting, the keyboard, the filter, the context menu, watching

Decisions
- **`items::interact` is called inside the view's scroll area, after the items are painted**, and makes every response itself: the empty space first (a click, a right click, the band), then each item's `hit` over it. A view only paints; for the fill under the pointer and the hover text it asks `read_response(items::id(area, entry))`, the frame before's. An item senses drags too, so that a press on a name that moves is no band (nothing is made of it until Task 18). Neither the items nor the space is focusable (`Sense::CLICK | Sense::DRAG`, not `click_and_drag()`): Tab goes past them, and the view's keys stay the view's.
- **The band** keeps what it covers by path, in egui's temporary data: a reload moves indices, and what is scrolled out of view is no longer among the drawn. Held within 24 px of the top or bottom, or beyond, it scrolls up to 1200 pt a second. Ctrl is read when it begins. A plain click on empty space selects nothing; with Ctrl it changes nothing; a right click there selects nothing and opens the folder's menu.
- **A double click** opens only if the first click was on the same item, and no key was held.
- **Keys.** The view's keys (arrows, Home, End, Page Up and Down, Space, letters) are read in `interact`, unless a text field has the keyboard or a menu is open; they are not `Cmd`s. A button or header that Tab reached keeps only Enter, Space and Tab (`cmd::for_widget`): the arrows, typing and the commands go on as before, and Escape lets go of it, one level before the selection. For that `App::frame` tells egui each frame to leave the arrows and Escape alone while such a widget has the focus and no menu is open (`set_focus_lock_filter`): egui would otherwise move the focus with the one and drop it with the other before the window saw the key. It holds from the frame after the focus arrived. In one column Left and Right do nothing. Space toggles the focused item, with or without Ctrl, except in a name being typed, where it is a letter (`Pane::typing`). **Task 14 gives Space to Quick Look**: `App::keys` takes a command's key away before `interact` sees it, so that task decides when Space still toggles (the focused item not being selected is the case the spec means).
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
- **Bookmarks** are changed by path, not by index, since another program may have written the file. The sidebar is read again at start, after a change, and when the window gets the focus. A rename is kept when the field is left by a click elsewhere; Escape gives it up, and a name left as it was is not written. A failure is said in the status row.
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
