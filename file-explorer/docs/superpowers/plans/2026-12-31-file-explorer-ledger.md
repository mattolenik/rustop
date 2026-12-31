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
- **Keys.** A key is a command or a widget's, never both: `cmd::for_widget(key, mods, typing)` says whose it is while something has the keyboard, and a key that is a command is taken out of egui's events, so no widget drawn afterwards acts on it too. A button reached with Tab has the keys without Ctrl or Alt; a text field also has the Ctrl keys egui's fields edit with (A, C, H, K, U, V, W, X, Y, Z, the arrows, Home, End, Backspace, Delete). Escape, the function keys and every key with Alt are commands everywhere (Alt+Left in the path field goes back; egui would move a word). A task that adds a key which a text field also uses adds its line to `a_widget_s_keys`. A held key's repeats are no commands. An open menu takes every key. `/` or `~` typed while nothing has the keyboard opens the path field with it. egui's own zoom of the whole window (Ctrl with +, − and 0) is turned off: those keys are the icons' size.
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

## Task 13, the modules

`rustop_common::portal`, `apps.rs` and `portal.rs`, without a command, menu or worker request that uses them yet.

Decisions beyond the plan
- **The feature is `portal = ["dep:zbus", "dialogs"]`**: the chooser reads its answer with `dialog::files::places::from_uri`. Both programs that use it have `dialogs` already.
- `request` is generic over the arguments' type, with serde's trait taken from `zbus::export`, so there is no new dependency. `limit` is for the answer only; the call itself has 25 s on a connection from `portal::session()`, which is public for this. A bus that goes away is now an error, no longer a cancelled dialog.
- file-preview's `chooser.rs` is gone: what was left was one call, which `ui.rs` makes.
- The tests' private bus is one file, `rustop-common/tests/bus/mod.rs`, which file-explorer's tests include by its path.
- **`icons::app_dirs` now has every folder of `$XDG_DATA_DIRS`** (it was woodhouse's, moved): `gio mime` also names Flatpak's applications, which the two folders it had did not hold. The bar, the notifications, the volume panel and the dialogs so find those entries too.
- **One connection for all of file-explorer's portals**, made and registered at the first use: the portal knows a program by its connection. `register()` only does that early; nothing needs to call it. `choose_folder` has a connection of its own, not registered.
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
- `shortcut:` a portal that dies with its dialog open leaves the caller's thread waiting; one that is restarted no longer knows the program's name.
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
