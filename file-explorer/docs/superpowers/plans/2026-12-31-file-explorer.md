# file-explorer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `file-explorer`, rustop's file manager ("Files"): browse, find, open, copy, move, rename, trash and restore, with tabs, split view, three views, progress, conflicts, undo, drag and drop, and the desktop integration a file manager owes.

**Architecture:** A new workspace member in the house style: pure modules with tests (no egui) for every rule, one view over them, worker threads that answer over channels. Views only lay out and paint; one module owns what a click, a key or a drop on an item means, and every action is a `Cmd` that keys, menus and buttons all send. What the picker (`rustop_common::dialog::files`) already has is used from there or made public there, never copied.

**Tech Stack:** Rust 2024, eframe 0.38.1 (glow), `rustop-common` (features `dialogs`, new `portal`), zbus 5.19 (blocking), wayland-client 0.31 (drag and drop), wl-clipboard-rs 0.9, libc, png, md5.

**Spec:** `file-explorer/docs/superpowers/specs/2026-12-31-file-explorer-design.md`. Read it whole before your task; the plan argues from it and does not repeat it.

## Global Constraints

- **Where.** The git worktree `/home/matt/widgets/rustop/.worktrees/file-explorer`, branch `file-explorer`. Never the main checkout, never another branch. One shared `target/`.
- **Read first.** `rustop-skill/SKILL.md` (the house rules: they bind every task), the spec, and the code your task names. egui is 0.38: `eframe::App` has `logic` and `ui(&mut self, ui: &mut egui::Ui, …)`; learn the current API from `rustop-common/src/dialog/files/view/` and `file-preview/src/ui.rs`, and from `~/.cargo/registry/src/*/egui-0.38.1`, not from memory.
- **Shared code.** Before writing any helper look in `rustop-common/src/`. What the picker has (`dialog/files/`: places, bookmarks, devices, URIs, `absolute`, `Model::complete`, `matches`, `size_text`, the date text, row and sidebar painting) is used from there; make it `pub` there when it is private. Never copy it. A change to `rustop-common` keeps its other users building: run `cargo test -p rustop-common --all-features` and the tests of each crate you touched.
- **Colours** only from `rustop_common::cur()` at draw time; none defined or stored; anything with a colour baked in is rebuilt when the `Palette` it was made with differs from `cur()`. No window frame, title bar or rounded window corners.
- **Never block the UI thread** on disk, a command, D-Bus or decoding. Nothing repaints on a timer except while a job, a search, a folder count or a load is running.
- **Never panic on files or input.** No `unwrap`/`expect` on I/O, parsing or user text outside tests. Every failure the user caused or can fix is shown in the window.
- **Names are bytes.** `OsString`/`PathBuf` throughout; a name that is not UTF-8, or holds a newline, a `%` or a leading `-`, must list, select, rename, copy and trash like any other. Shown lossy. Commands get `--` before paths.
- **Dependencies.** Only those the spec's "How it is built" names. Ask (in your report) before any other.
- **Style.** As `rustop-common/src/dialog/files/`: long lines are fine, doc comments short and plain, comments only for the why. **Never run `cargo fmt`** (the repo is not rustfmt-clean). Tests make their folders under `std::env::temp_dir()` with the process id in the name and remove them; no `tempfile` crate.
- **Checks before every commit.** `cargo test -p file-explorer`, `cargo clippy -p file-explorer --all-targets -- -D warnings`, `cargo build --release -p file-explorer`, all clean.
- **Windows only off screen.** Begin every shell call that starts a window, takes a screenshot, clicks or talks to sway or D-Bus with `. /home/matt/widgets/rustop/.worktrees/file-explorer/file-explorer/dev/offscreen.sh` on a line of its own. A shell without it reaches Matt's live desktop. Start the program with `target/release/file-explorer … >/dev/null 2>&1 & echo $! >"$STATUSBAR_HEADLESS_DIR/fe.pid"` and stop it with `kill "$(cat "$STATUSBAR_HEADLESS_DIR/fe.pid")"`: never `pkill`/`killall`. Never run zenity, kdialog, xdg-open, gio open/launch of a GUI program, or a real portal from there: test callers with a stand-in first in `PATH` or on the test bus (`eval "$(statusbar/scripts/headless bus)"`). Never stop the off-screen sway.
- **Looking at a window.** `file-explorer/dev/scheme solarized-light` / `gruvbox-dark-medium` switches the scheme (it starts an off-screen themed once). Float it small as well as tiled: `swaymsg '[app_id="me.olenik.app.file-explorer"] floating enable, resize set 700 500'`. `grim -g "$(swaymsg -t get_tree | jq -r '.. | objects | select(.app_id? == "me.olenik.app.file-explorer") | .rect | "\(.x),\(.y) \(.width)x\(.height)"')" shot.png`, then **read the picture**. Pointer and keys: `target/release/examples/drive` (`cargo build --release -p file-explorer --example drive`; ops in its header: move, press, release, keys by evdev code, modifiers `M 4` Ctrl / `M 1` Shift) and `statusbar/scripts/headless click X Y right`, `… wheel X Y N`. Screenshots and scratch files go to `/tmp/claude-1000/s/494002673007/scratchpad/`, never into the repo.
- **Every UI task** ends with the window looked at in a dark and a light scheme, tiled wide and floating at 700×500, and the task's actions done there with the driver, not only unit-tested. Say in your report what you looked at and what you could not check.
- **Commits.** One or more per task, conventional subject `feat(file-explorer): …` (or `refactor(rustop-common): …`), ending with the line `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`. Commit the root `Cargo.lock` when dependencies change. Never push, never touch `main`, never `git stash`.
- **Ledger.** Append to `file-explorer/docs/superpowers/plans/2026-12-31-file-explorer-ledger.md` under your task's heading: decisions beyond the plan, any interface you changed (the code wins over this plan; later tasks read the code), `shortcut:` limits you left, and what you did not check.
- **The smallest code that fully does the task.** No option, abstraction or configurability the spec does not ask for. A known limit gets a comment `// shortcut: <the limit>, <when to upgrade>`.

## Review Focus

The inputs the spec implies and a person will meet; each is pinned by a test in the task that owns the code.

1. **Odd names**: not UTF-8, a newline, `%`, a leading `-`, 255 bytes. Expected: listed, selected, renamed, copied, trashed and restored, and round-tripped through the clipboard, like any other. (Tasks 1, 7, 8, 10, 17)
2. **An interrupted copy or move**: cancelled mid-file, disk full, an unreadable file in the tree. Expected: nothing under a final name that is not whole, no temporary file left, a move's source intact unless its copy is whole. (Task 8)
3. **A destination inside the source, the source itself, the same folder**: copy a folder into itself or a descendant, move onto itself, paste where it was copied from. Expected: refused with a reason; no-op; a "copy" name. (Task 8)
4. **Links**: to a folder, broken, in a loop. Expected: listed as links; delete, trash, size and search act on the link and never follow it. (Tasks 1, 7, 8, 15, 17)
5. **The folder shown goes away or cannot be read; a huge folder**: deleted underneath, permissions removed, 200 000 entries. Expected: the nearest existing parent with a message, or the error in the view; the window keeps drawing. (Tasks 1, 3, 20)

## File map

```
file-explorer/
  src/main.rs          arguments, the lock, hand-over, eframe
  src/args.rs          argv → Launch
  src/place.rs         what a pane shows: a folder, Trash, Recent, a search
  src/entry.rs         one listed item; reading a folder
  src/order.rs         sort keys, groups, the filter
  src/pane.rs          a pane's state: history, entries, selection, type-ahead
  src/tabs.rs          tabs, each of one or two panes; closed tabs
  src/cmd.rs           every action, and the keys that send it
  src/worker.rs        the general worker: listings, counts, completion, the sidebar, small reads
  src/watch.rs         inotify on the folders shown
  src/settings.rs      the settings file and the window's state files
  src/mime.rs          MIME type from a name or first bytes, its icon names and description
  src/thumbs.rs        the thumbnail cache's names, fields, validity; thumbnailer entries; the thumbnail thread
  src/names.rs         names for copies, links, new items; a name's stem and extension
  src/trash.rs         the Trash specification
  src/ops/             mod.rs (Op, Job, questions, Done), copy.rs (files and trees), run.rs (each Op)
  src/clipboard.rs     files on the clipboard: the formats, and wl-clipboard-rs
  src/rename.rs        the rules of renaming several
  src/apps.rs          applications for a type, starting one, the terminal
  src/portal.rs        the portals this program alone uses
  src/search.rs        walking a folder for names or contents
  src/recent.rs        recently-used.xbel
  src/volumes.rs       UDisks2
  src/archive.rs       bsdtar's commands
  src/dnd.rs           wl_data_device on the window's connection
  src/ipc.rs           the socket a second launch writes to
  src/fm1.rs           org.freedesktop.FileManager1
  src/ui/              mod.rs (App, layout), toolbar.rs, tabs.rs, sidebar.rs, items.rs (what happens to an item),
                       list.rs, grid.rs, columns.rs, menu.rs, status.rs, jobs.rs, sheets.rs (+ one file per sheet),
                       preview.rs, quicklook.rs, textures.rs
  examples/drive.rs    the test driver (exists)
  dev/                 offscreen.sh, scheme (exist)
rustop-common/src/natural.rs        the name order (moved from the picker and file-preview)
rustop-common/src/portal.rs         feature `portal`: a portal request and its answer; the folder chooser (moved from file-preview)
```

---

### Task 1: The model: entries, order, places, a pane's state

**Files:**
- Create: `rustop-common/src/natural.rs`, `file-explorer/src/{place,entry,order,pane}.rs`
- Modify: `rustop-common/src/lib.rs`, `rustop-common/src/dialog/files/model.rs`, `file-preview/src/folder.rs`, `file-explorer/src/main.rs` (the `mod` lines), `file-explorer/Cargo.toml` (`rustop-common` features `["dialogs"]`, `libc = "0.2"` is there)

**Interfaces — Produces:**
```rust
// rustop_common
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering;   // capitals count for nothing, digit runs as numbers; file-preview's rules and tests

// place.rs
#[derive(Clone, Debug, PartialEq)]
pub enum Place { Folder(PathBuf), Trash, Recent, Search { root: PathBuf, text: String, contents: bool } }
impl Place { pub fn title(&self) -> String; pub fn folder(&self) -> Option<&Path>; pub fn parent(&self) -> Option<Place>; }  // a search's parent is its root

// entry.rs
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Kind { Folder, File, Special }
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf, pub name: OsString, pub kind: Kind,        // kind is the target's for a link that leads somewhere
    pub link: Option<PathBuf>, pub broken: bool, pub hidden: bool, // hidden: a dot name, or named in the folder's `.hidden`
    pub size: u64, pub items: Option<u64>,                         // a folder's count comes later (`Pane::counted`)
    pub modified: Option<SystemTime>, pub created: Option<SystemTime>, pub accessed: Option<SystemTime>,
    pub mode: u32, pub uid: u32, pub gid: u32,
    pub origin: Option<PathBuf>, pub deleted: Option<SystemTime>,  // Trash: where it was; search and Recent: `origin` is None
}
pub fn list(dir: &Path) -> io::Result<Vec<Entry>>;   // one lstat and, for a link, one stat an entry; never reads a sub-folder
pub fn read(path: &Path) -> io::Result<Entry>;
pub fn count(dir: &Path) -> Option<u64>;

// order.rs
#[derive(Clone, Copy, Debug, PartialEq)] pub enum SortKey { Name, Size, Modified, Created, Kind, Location, Deleted }
#[derive(Clone, Copy, Debug, PartialEq)] pub struct Sort { pub key: SortKey, pub descending: bool, pub folders_first: bool }
#[derive(Clone, Copy, Debug, PartialEq)] pub enum GroupBy { None, Kind, Modified, Size }
pub type KindOf = fn(&Entry) -> String;                      // Task 5 gives the MIME description; until then `by_extension`
pub fn by_extension(e: &Entry) -> String;
pub fn sort(entries: &mut [Entry], by: Sort, kind: KindOf);  // ties by natural name; folders first holds for every key and direction
pub fn group(e: &Entry, by: GroupBy, now: SystemTime, kind: KindOf) -> (u8, String);  // rank and title; Modified: Today, Yesterday, This week, This month, Earlier (local days); Size: Folders, Empty, Small (<1 MB), Medium (<100 MB), Large
pub fn passes(filter: &str, name: &OsStr) -> bool;           // substring without case; with `*` or `?`, the picker's `matches`

// pane.rs
#[derive(Clone, Copy, Debug, PartialEq)] pub enum View { Icons, List, Columns }
#[derive(Clone, Copy, Default)] pub struct Mods { pub ctrl: bool, pub shift: bool }
#[derive(Clone, Debug, PartialEq)] pub enum Row { Header(String), Item(usize) }
pub struct Pane { pub view: View, pub zoom: usize, /* private */ }
impl Pane {
    pub fn new(place: Place) -> Pane;
    pub fn place(&self) -> &Place;
    pub fn go(&mut self, place: Place);                 // history (100 at most), forward cleared, filter and selection cleared, loading
    pub fn back(&mut self) -> bool; pub fn forward(&mut self) -> bool; pub fn up(&mut self) -> bool;  // up selects the folder it came from, once loaded
    pub fn history(&self) -> (&[Place], &[Place]); pub fn jump(&mut self, steps: isize) -> bool;
    pub fn loading(&self) -> bool; pub fn error(&self) -> Option<&str>;
    pub fn loaded(&mut self, place: &Place, result: Result<Vec<Entry>, String>);  // another place's answer is dropped; selection, focus and anchor kept by path
    pub fn counted(&mut self, dir: &Path, items: u64);
    pub fn entries(&self) -> &[Entry];                  // the shown ones, in order
    pub fn rows(&self) -> &[Row];                       // with the groups' headers
    pub fn sort(&self) -> Sort; pub fn set_sort(&mut self, by: Sort);
    pub fn group(&self) -> GroupBy; pub fn set_group(&mut self, by: GroupBy);
    pub fn hidden(&self) -> bool; pub fn set_hidden(&mut self, show: bool);
    pub fn filter(&self) -> &str; pub fn set_filter(&mut self, text: &str);
    pub fn set_kind(&mut self, kind: KindOf);
    pub fn click(&mut self, i: usize, mods: Mods);      // plain: only it; ctrl: toggle; shift: the anchor's range (ctrl+shift adds the range)
    pub fn step(&mut self, by: isize, mods: Mods);      // the keyboard: focus moves, clamped; plain selects it alone, shift extends from the anchor, ctrl moves the focus only
    pub fn toggle_focused(&mut self);
    pub fn focused(&self) -> Option<usize>; pub fn is_selected(&self, i: usize) -> bool;
    pub fn selected(&self) -> Vec<usize>; pub fn selected_paths(&self) -> Vec<PathBuf>;
    pub fn select_all(&mut self); pub fn select_none(&mut self); pub fn invert(&mut self);
    pub fn select_matching(&mut self, pattern: &str) -> usize;
    pub fn band(&mut self, hit: &[usize], add: bool);   // the rubber band's items; `add` keeps what was selected when the band began
    pub fn select_paths(&mut self, paths: &[PathBuf]);  // now, or when the next listing has them
    pub fn type_ahead(&mut self, typed: &str, now: Instant) -> Option<usize>;  // forgets after a second; the first name starting with it, without case
}
```

- [ ] **Step 1: Move the name order.** `rustop_common::natural` with file-preview's behaviour and its tests; the picker's `model.rs` and `file-preview/src/folder.rs` call it and lose their copies. Run `cargo test -p rustop-common --all-features -p file-preview -p rustop-dialog` (the dialog crate's package name is in `dialog/Cargo.toml`). Expected: all pass, the picker's order tests included. Commit `refactor(rustop-common): one natural name order, for the picker, file-preview and the explorer`.
- [ ] **Step 2: Tests for `entry.rs`**, in a temp folder: `lists_what_is_there` (a file, a folder, a link to each, a broken link, a fifo: kinds, `link`, `broken`, sizes, mode); `hidden_by_dot_and_by_the_hidden_file` (`.a` and a name in `.hidden` are hidden, `.hidden` itself is); `names_that_are_not_text` (a name `b"\xff\n%-x"` is listed with its bytes and `path` joins them); `a_folder_that_cannot_be_read_is_an_error` (mode 000; skip when running as root); `count_is_the_entries` . Run: fail. Implement. Run: pass.
- [ ] **Step 3: Tests for `order.rs`**: `folders_first_for_every_key_and_direction`; `names_in_natural_order` (`["b", "A", "img10", "img2"]` → `A b img2 img10`); `ties_by_name`; `groups` (fixed `now`: a file modified the same local day is "Today", one 40 days before "Earlier"; sizes 0, 500 kB, 5 MB, 500 MB → Empty, Small, Medium, Large); `filter` (`"rea"` passes `README.md`, `"*.MD"` passes it, `"a?c"` passes `abc`, not `abbc`). Implement. Pass.
- [ ] **Step 4: Tests for `pane.rs`**: `history` (go a, b, c; back twice; forward once; `go` clears forward; 100 at most); `up_selects_where_it_came_from`; `an_answer_for_another_place_is_dropped`; `a_reload_keeps_selection_and_focus_by_path` (and drops what is gone); `an_error_is_kept_and_shown` (`loaded(place, Err("…"))` → `error()`, no entries, not loading); `click_ctrl_shift` (plain, ctrl toggle, shift range from the anchor in both directions, ctrl+shift adds); `step_and_extend` (down ×2 with shift selects three; ctrl moves focus alone; clamps at both ends); `band_adds_or_replaces`; `invert`, `select_matching("*.rs")`; `type_ahead` (`"re"` then within a second `"a"` finds `README`; after a second it starts over); `hidden_and_filter_change_what_is_shown_not_what_is_selected_elsewhere`; `rows_have_headers_only_when_grouped`. Implement. Pass.
- [ ] **Step 5: `place.rs`** with `title_and_parent` (`/` has no parent; `/a/b` → `/a`; Trash and Recent → None; a search → its root; titles: the last component, `/`, "Trash", "Recent", `"x" in b`).
- [ ] **Step 6: The checks, and commit** `feat(file-explorer): entries, order, places and a pane's state`.

### Task 2: A window that browses

**Files:**
- Create: `file-explorer/src/{args,cmd,worker}.rs`, `file-explorer/src/ui/{mod,toolbar,list,status}.rs`
- Modify: `file-explorer/src/main.rs`, delete the template's `src/ui.rs`; `file-explorer/Cargo.toml` (eframe feature `clipboard`)

**Interfaces — Consumes:** Task 1. **Produces:**
```rust
// args.rs
#[derive(Debug, PartialEq, Default)] pub struct Launch { pub new_window: bool, pub service: bool, pub select: bool, pub paths: Vec<PathBuf> }
pub fn parse(args: impl Iterator<Item = OsString>, cwd: &Path) -> Launch;   // paths made absolute in cwd with `dialog::files::absolute`; `--` ends the options; an unknown option is a path

// cmd.rs: every action is one of these; keys, menus and buttons all send them
#[derive(Clone, Debug, PartialEq)] pub enum Cmd { Back, Forward, Up, Home, Reload, EditLocation, Go(Place), SetView(View), ZoomIn, ZoomOut, ZoomReset, ToggleHidden, SortBy(SortKey), Open, Escape, /* later tasks add theirs */ }
pub fn for_key(key: egui::Key, mods: egui::Modifiers) -> Option<Cmd>;       // pure; the spec's key table

// worker.rs: one thread, the picker's shape (`dialog/files/worker.rs`): requests coalesced so the last of a kind counts
pub enum Req { List(Place), Count(Vec<PathBuf>), Complete(String), Find { text: String, from: PathBuf } }
pub enum Reply { Listed(Place, Result<Vec<Entry>, String>), Counted(PathBuf, u64), Completed(String, String, Vec<String>), Found(String, Result<(PathBuf, Option<OsString>), String>) }
pub fn spawn(ctx: egui::Context) -> (Sender<Req>, Receiver<Reply>);

// ui/mod.rs
pub const WIDTH: f32 = 1100.0; pub const HEIGHT: f32 = 700.0; pub const MIN: [f32; 2] = [520.0, 360.0];
pub struct App { /* one Pane for now; Task 4 makes it Tabs */ }
impl App { pub fn new(cc: &eframe::CreationContext, launch: Launch) -> App; pub fn run(&mut self, cmd: Cmd); }
```

- [ ] **Step 1: `args.rs`** with `parses` (`[]` → default; `["--new-window", "a", "/b"]` in `/home/m` → paths `/home/m/a`, `/b`; `["--select", "x"]`; `["--", "--odd"]` → path `/home/m/--odd`; `["--service"]`). Fail, implement, pass.
- [ ] **Step 2: `cmd.rs`** with `the_keys` asserting the spec's table for the commands above: Alt+Left and Backspace → Back, Alt+Right → Forward, Alt+Up → Up, Alt+Home → Home, F5 → Reload, Ctrl+L → EditLocation, Ctrl+1/2/3 → SetView, Ctrl+Plus/Equals → ZoomIn, Ctrl+Minus → ZoomOut, Ctrl+0 → ZoomReset, Ctrl+H → ToggleHidden, Enter → Open, Escape → Escape; a bare letter → None.
- [ ] **Step 3: `worker.rs`**: `List(Place::Folder)` is `entry::list`; other places answer `Err("not built yet")` until their tasks; `Count` answers one `Counted` per folder; `Complete`/`Find` are the picker's (`Model::complete`, and its `find`, made `pub` in `rustop-common` if it is not). Test `the_last_listing_of_a_burst_counts`.
- [ ] **Step 4: The window.** `main.rs`: `args::parse`, the template's lock for now (Task 18 replaces it), the app id `me.olenik.app.file-explorer` only (no popup, no `Focus`), title "Files". `ui/mod.rs`: the toolbar on top, the status row at the bottom, the list between; the first frame draws at once and the listing fills in; a listing that takes over 300 ms says "Reading…"; an error is shown in the view with the path.
  - `ui/toolbar.rs`: Back, Forward, Up (disabled when they cannot; a right click or a long press on Back or Forward lists that history, `Pane::jump`; the mouse's side buttons, `PointerButton::Extra1`/`Extra2`, are Back and Forward); the location as crumbs (each a button; the first fold into `…` when too wide), a click on the blank part or `Cmd::EditLocation` or typing `/` or `~` in the view turns it into a path field with Tab completion and the candidates shown, Enter goes (a file's path goes to its folder and selects it), Escape restores. Look at the picker's `toolbar.rs` (`arrow`, `crumbs`, `path_field`, `path_hint`) and use or publish what fits.
  - `ui/list.rs`: headers Name, Size, Modified, Kind (`order::by_extension` for now); a click sorts, again reverses; rows drawn only for what is in view (`ScrollArea::show_rows`); a folder's Size is its `items` ("12 items") once counted (the worker is asked for the folders in view, each once); the picker's `size_text` and date text. A double click or Enter on a folder goes into it. Single plain click selects (`Pane::click`); the rest of selection is Task 3.
  - `ui/status.rs`: "24 items" / "24 items · 3 selected, 4.1 MB".
- [ ] **Step 5: Look at it** off screen (see Global Constraints): `$HOME` (make some files and folders there first), `/usr/lib` (thousands of entries: it scrolls smoothly, nothing stalls), `/root` (the error), a path typed with Tab completion, Back/Forward/Up by key and by button, dark and light, wide and 700×500. Idle CPU: `top -b -n 3 -p $(cat "$STATUSBAR_HEADLESS_DIR/fe.pid")` shows 0.0 once it settles.
- [ ] **Step 6: The checks, and commit** `feat(file-explorer): a window that browses folders`.

### Task 3: Selecting, the keyboard, the filter, the context menu, watching

**Files:**
- Create: `file-explorer/src/watch.rs`, `file-explorer/src/ui/{items,menu}.rs`
- Modify: `cmd.rs`, `ui/{mod,list,status}.rs`

**Interfaces — Produces:**
```rust
// watch.rs: one thread, one inotify descriptor; poll() on it and a wake pipe
pub struct Watcher { /* … */ }
impl Watcher { pub fn new(on_change: impl Fn(&Path) + Send + 'static) -> Watcher; pub fn set(&self, folders: Vec<PathBuf>); }  // replaces the set watched; changes come at most five times a second a folder; a folder that goes away is reported once

// ui/items.rs: what happens to an item, the same in every view. A view lays out and paints, then hands over what it drew.
pub struct Drawn { pub index: usize, pub rect: Rect, pub hit: Rect }   // `hit`: what selects and drags (in the list: icon and name only)
pub struct Area { pub id: egui::Id, pub rect: Rect, pub columns: usize, pub page: usize }   // the view's space; items a row (1 in the list) and a page, for the arrow keys
pub fn interact(ui: &mut egui::Ui, area: &Area, drawn: &[Drawn], pane: &mut Pane) -> Vec<Cmd>;   // clicks, the rubber band from empty space (with Ctrl it adds), arrows/Home/End/PageUp/PageDown with Shift and Ctrl, Space after Ctrl+arrows, type-ahead, the context menu (item or empty space), a double click → Open

// ui/menu.rs
pub fn context(app: &App, on_item: bool) -> Vec<MenuItem>;   // MenuItem: a Cmd with its label and whether it applies now, a separator, or a submenu
pub fn main(app: &App) -> Vec<MenuItem>;                      // the toolbar's ⋯ menu: everything without a button (Sort by ▸, hidden files, and what later tasks add: Group by ▸, Split, the sidebar, the preview pane, New folder, Select matching…, Settings…)
```
Every later task that adds a `Cmd` puts it in `cmd::for_key` (with its line in the `the_keys` test), in `menu::context` where it applies, and in `menu::main` if it has no button.
`Cmd` gains: `SelectAll, Invert, SelectMatching, Filter, OpenInNewTab` (inert until Task 4), `ContextMenu`.

- [ ] **Step 1: `watch.rs`** with `a_change_is_reported` (create, rename and delete a file in a watched temp folder: the callback gets the folder within a second), `no_longer_watched` (after `set(vec![])` nothing comes), `a_burst_is_one_report` (100 files made in a loop: at most a handful of callbacks), `the_folder_itself_going_away_is_reported`. Fail, implement, pass.
- [ ] **Step 2: `ui/items.rs` and the list on it.** The list reports its `Drawn` rows; `interact` does the rest. Rubber band: begins on a press that is on no `hit`, selects by `rect` overlap, scrolls the view when held at its edge. Keys go to the view only while no text field has the focus. Type-ahead scrolls to what it finds. The context menu is egui's popup at the pointer, or at the focused row for the Menu key and Shift+F10; a right click on an unselected item selects it alone first.
- [ ] **Step 3: The filter.** `Cmd::Filter` (Ctrl+I) shows a field over the view; it calls `Pane::set_filter` as it changes; Escape empties and hides it; "no names contain …" when nothing passes.
- [ ] **Step 4: Escape and what goes away.** `Cmd::Escape` goes back one level in this order: an open menu, the path field, the filter, the selection. The watcher's report asks the worker to list again; if the folder shown is gone, the pane goes to the nearest parent that exists and the status row says "<name> is gone" (test `Pane`-level: `nearest_existing(path)` pure helper in `place.rs`, `/a/b/c` with only `/a` there → `/a`).
- [ ] **Step 5: Unit tests** for what is pure in `items.rs`: `band_hits` (rects against the band's), `arrow_steps` (Down in a grid of 4 columns is +4, Right +1, PageDown one page, Home/End to the ends).
- [ ] **Step 6: Look at it.** With the driver: Ctrl+click, Shift+click, a band dragged from the right of a row, Shift+Down ×3, Ctrl+Down then Space, Ctrl+A, typing a name, the filter, a right click on an item and on empty space, and a file created from a shell appearing by itself with the selection kept. Dark and light, wide and small.
- [ ] **Step 7: The checks, and commit** `feat(file-explorer): selection, keys, the filter, the context menu and a watched folder`.

### Task 4: The sidebar, tabs, split, and what is remembered

**Files:**
- Create: `file-explorer/src/{tabs,settings}.rs`, `file-explorer/src/ui/{sidebar,tabs}.rs`
- Modify: `rustop-common/src/dialog/files/{places,worker,mod}.rs` (publish; bookmark rename and reorder), `worker.rs`, `cmd.rs`, `ui/mod.rs`

**Interfaces — Produces:**
```rust
// tabs.rs
pub struct Tab { pub panes: Vec<Pane>, pub focused: usize }      // one pane or two
pub struct Tabs { /* … */ }
impl Tabs {
    pub fn new(place: Place) -> Tabs; pub fn len(&self) -> usize; pub fn active(&self) -> usize; pub fn tab(&self, i: usize) -> &Tab;
    pub fn open(&mut self, place: Place) -> usize;               // after the active one, and active
    pub fn close(&mut self, i: usize) -> bool;                   // false: it was the last, the caller closes the window. Remembers 10 closed places
    pub fn reopen(&mut self) -> bool; pub fn activate(&mut self, i: usize); pub fn next(&mut self); pub fn previous(&mut self); pub fn reorder(&mut self, from: usize, to: usize);
    pub fn pane(&self) -> &Pane; pub fn pane_mut(&mut self) -> &mut Pane;    // the focused pane of the active tab
    pub fn other(&self) -> Option<&Pane>; pub fn panes_mut(&mut self) -> impl Iterator<Item = &mut Pane>;  // every pane of every tab
    pub fn split(&mut self); pub fn unsplit(&mut self); pub fn focus_other(&mut self); pub fn focus_pane(&mut self, i: usize);  // split opens the second at the first's folder; unsplit closes the unfocused one
}
// settings.rs
#[derive(Clone, Debug, PartialEq)] pub struct Settings { pub restore_session: bool, pub single_click: bool, pub folders_first: bool, pub show_hidden: bool, pub per_folder_view: bool, pub view: View, pub zoom: usize, pub thumbnails: bool, pub thumbnail_limit_mb: u64, pub confirm_trash: bool, pub confirm_empty: bool, pub terminal: String }
impl Settings { pub fn parse(text: &str) -> Settings; pub fn print(&self) -> String; pub fn load() -> Settings; pub fn save(&self) -> io::Result<()>; }   // `key = value` lines; unknown keys and comments survive a save; defaults per the spec
#[derive(Clone, Debug, PartialEq, Default)] pub struct State { pub sidebar: bool, pub sidebar_width: f32, pub preview: bool, pub columns: Vec<(String, f32)>, pub session: Vec<PathBuf> }
impl State { pub fn parse(text: &str) -> State; pub fn print(&self) -> String; pub fn load() -> State; pub fn save(&self) -> io::Result<()>; }   // `state_dir()/file-explorer/window`, written with `write_atomic` when something changed, at most once a second
// rustop_common::dialog::files (published, with tests beside the existing ones)
pub fn sidebar(roots: &Roots) -> Sidebar; pub fn bookmark(file: &Path, folder: &Path, add: bool) -> Result<(), String>;
pub fn places::rename_bookmark(text: &str, path: &Path, label: &str) -> String; pub fn places::move_bookmark(text: &str, from: usize, to: usize) -> String;
```
`Cmd` gains: `NewTab, CloseTab, ReopenTab, NextTab, PreviousTab, Tab(usize), Split, OtherPane, ToggleSidebar, Bookmark, OpenInNewTab` (now real), `Quit`.

- [ ] **Step 1: `tabs.rs`** tests: `open_goes_after_the_active_one`; `closing_the_last_says_so`; `reopen_brings_back_the_last_ten`; `split_opens_at_the_same_folder_and_unsplit_closes_the_other`; `reorder`. Implement.
- [ ] **Step 2: `settings.rs`** tests: `defaults`; `a_round_trip`; `unknown_keys_and_comments_survive`; `nonsense_values_fall_back` (`zoom = banana` → the default, nothing panics); `state_round_trip`.
- [ ] **Step 3: The picker's sidebar made public**, and `rename_bookmark` / `move_bookmark` with tests (`rename_bookmark("file:///a\n", "/a", "Work")` → `"file:///a Work\n"`; an empty label removes it; `move_bookmark` leaves lines that are not local folders where they are). `cargo test -p rustop-common --all-features`.
- [ ] **Step 4: `ui/sidebar.rs`.** Sections Places (the picker's, then Recent and Trash, which answer "not built yet" for now), Bookmarks, Devices (the mounted ones from `places::devices` for now). The entry of the place shown is marked (the picker's `nearest`). A click goes, a middle click or Ctrl+click opens a tab; right click on a bookmark: Open in new tab, Rename (in place), Remove; `Cmd::Bookmark` (Ctrl+D) adds the selected folder, else the folder shown; drag a bookmark to reorder. The width is dragged (150 to 400) and kept in `State`. F9 hides it; under 620 px of window it hides itself.
- [ ] **Step 5: Tabs and split.** A middle click or Ctrl+Enter on a folder opens it in a new tab; "Open in the other pane" (`Cmd::OpenInOther`) when split. A crumb's ▸ lists its sub-folders (asked of the worker when it opens) and goes to the one picked. `App` holds `Tabs`; every place the watcher watches and the worker lists comes from all panes of the active tab. `ui/tabs.rs`: the row (only with two or more), the title is the place's, × and middle click close, + opens the current folder, drag reorders; Ctrl+T, Ctrl+W (the last tab closes the window: `ViewportCommand::Close`), Ctrl+Shift+T, Ctrl+Tab, Ctrl+Shift+Tab, Alt+1…9, Ctrl+Q. Split (F3): two panes side by side with a divider, each under a thin header with its folder's name, the focused one's in the accent; a click or F6 moves the focus; the toolbar, location and keys act on the focused pane.
- [ ] **Step 6: Remembered.** `Settings::load()` at start gives new panes their view, zoom, hidden and folders-first; `State` keeps the sidebar and, when the window closes or tabs change, the session's folders; a start without paths opens them if `restore_session`, else Home.
- [ ] **Step 7: Look at it**: bookmarks added, renamed, reordered and removed (the file is `$XDG_CONFIG_HOME/gtk-3.0/bookmarks` in the scratch home: read it), four tabs, split with different folders, F6, the window at 520, 700 and wide, dark and light.
- [ ] **Step 8: The checks, and commit** `feat(file-explorer): the sidebar, tabs, split view and what is remembered`.

### Task 5: Types and their icons; the icon view

**Files:**
- Create: `file-explorer/src/mime.rs`, `file-explorer/src/ui/{textures,grid}.rs`
- Modify: `worker.rs`, `ui/{list,sidebar,mod}.rs`, `cmd.rs`

**Interfaces — Produces:**
```rust
// mime.rs
pub struct Db { /* globs by weight, literals, generic icons */ }
impl Db {
    pub fn parse(globs2: &str, generic_icons: &str) -> Db;        // pure
    pub fn system() -> &'static Db;                                 // loaded once (first use is on the worker): /usr/share/mime and $XDG_DATA_HOME/mime
    pub fn of_name(&self, name: &OsStr) -> Option<&str>;            // the heaviest, then the longest pattern; literals first; case as the `:cs` flag says
    pub fn icons(&self, mime: &str) -> Vec<String>;                 // "text/x-rust" → ["text-x-rust", <its generic icon>, "text-x-generic", "unknown"]
}
pub fn sniff(head: &[u8]) -> &'static str;                          // "#!" script, ELF, PDF, zip, png, jpeg, gif, else text/plain without control bytes, else application/octet-stream; empty: application/x-zerosize
pub fn of(e: &Entry) -> String;                                     // inode/directory for a folder; else by name; else "application/octet-stream" (sniffing reads the file: only where a task says so)
pub fn description(xml: &str) -> Option<String>;                    // the first <comment> without xml:lang
pub fn kind(e: &Entry) -> String;                                   // a KindOf: the description if it has been read, else the MIME type; "Folder", "Link to …" prefix for links
// ui/textures.rs
pub struct Icons { /* by (name, pixels): a texture, or pending; a few hundred at most */ }
impl Icons { pub fn get(&mut self, ctx: &egui::Context, names: &[String], px: u32) -> Option<egui::TextureId>; }   // found and loaded on the worker (`rustop_common::icons::{find_icon, load}`), themes breeze-dark or breeze by `cur().dark`, then hicolor; None until loaded; all dropped when `dark` flips
pub fn folder_icon(path: &Path) -> Vec<String>;                     // user-home, folder-download, folder-documents…, folder
```

- [ ] **Step 1: `mime.rs`** tests on small fixture text: `the_heaviest_then_the_longest_glob` (`50:text/x-a:*.a`, `60:text/x-b:*.a` → b; `*.tar.gz` beats `*.gz`); `a_literal_name` (`Makefile`); `case` (`README.TXT` matches `*.txt`; a `:cs` glob does not); `icons_fall_back`; `sniffs` (each signature); `description_is_the_plain_comment`. And one against the real database, `#[ignore]`d: `Cargo.toml`, `a.png`, `a.tar.gz` have the types `xdg-mime query filetype` gives.
- [ ] **Step 2: Columns.** A right click on the list's header picks the columns shown: Size, Modified, Kind, and Created, Permissions (`rwxr-xr-x`), Owner; Location, From and Deleted appear by themselves where the spec says. The dividers are dragged (40 px at least); what is shown and how wide is kept in `State::columns`.
- [ ] **Step 2b: Kinds.** The worker reads `/usr/share/mime/<type>.xml` for the types in view, once each, and answers `Reply::Described(mime, text)`; `Pane::set_kind(mime::kind)`; the list's Kind column and sort use it.
- [ ] **Step 3: `ui/textures.rs`** and icons in the list rows and the sidebar (look at how `notifications/src/image.rs` picks Breeze's set for the scheme; the choice by `t.dark` is the one allowed use of it). A missing icon falls back to the picker's painted folder and file shapes.
- [ ] **Step 4: `ui/grid.rs`, the Icons view.** Cells of the zoom's size (48, 64, 96, 128, 256 px icons), the name under it, two lines at most, cut in the middle (`a very long na…me.txt`) with the whole name as the hover text; only the rows in view are laid out; it reports `Drawn` to `items::interact` with `columns` = cells a row. Ctrl+1/2, the toolbar's view buttons, Ctrl++/−/0 and Ctrl+wheel. Zoom also sizes the list's rows' icons (16 to 32).
- [ ] **Step 5: Look at it**: `/usr/share/applications`, a folder of mixed types, both views at each zoom, a 2 000-file folder scrolling, dark and light (the icons change set), small window. Memory after: `ps -o rss= -p <pid>`, note it in the ledger.
- [ ] **Step 6: The checks, and commit** `feat(file-explorer): file types, their icons, and the icon view`.

### Task 6: Thumbnails and the preview pane

**Files:**
- Create: `file-explorer/src/thumbs.rs`, `file-explorer/src/ui/preview.rs`
- Modify: `file-explorer/Cargo.toml` (`png = "0.18"` or the version `image` uses in the lock, `md5`), `ui/{textures,grid,list,mod}.rs`, `cmd.rs` (`TogglePreview`: F11, Alt+P)

**Interfaces — Produces:**
```rust
// thumbs.rs
pub fn uri(path: &Path) -> String;                                  // as GLib: unreserved and "!$&'()*+,;=:@/" stay, the rest %XX (upper case). NOT places::to_uri, which escapes more
pub enum Size { Normal, Large, XLarge, XXLarge }                    // 128, 256, 512, 1024; folders normal, large, x-large, xx-large
impl Size { pub fn for_pixels(px: u32) -> Size; pub fn pixels(self) -> u32; }
pub fn cache_file(cache: &Path, uri: &str, size: Size) -> PathBuf;  // <cache>/thumbnails/<folder>/<md5 hex>.png
pub fn fail_file(cache: &Path, uri: &str) -> PathBuf;               // <cache>/thumbnails/fail/rustop-file-explorer/<md5>.png
pub struct Meta { pub uri: String, pub mtime: i64, pub size: Option<u64> }
pub fn read(file: &Path) -> Option<(Meta, egui::ColorImage)>;       // tEXt, zTXt and iTXt fields
pub fn valid(meta: &Meta, uri: &str, mtime: i64, size: u64) -> bool; // the URI and mtime equal, the size if it is there
pub fn write(file: &Path, image: &egui::ColorImage, meta: &Meta) -> io::Result<()>;   // a temp file beside it, mode 600, renamed; folders 700; Thumb::URI, Thumb::MTime, Thumb::Size, Software
pub struct Thumbnailer { pub mimes: Vec<String>, pub exec: String, pub try_exec: Option<String> }
pub fn parse_thumbnailer(text: &str) -> Option<Thumbnailer>;
pub fn command(t: &Thumbnailer, input: &Path, output: &Path, px: u32) -> Vec<OsString>;   // %i %u %o %s %%; split on spaces, quotes honoured
pub struct Thumbs { /* the thread, the requests in view, the textures: 96 MiB, least recently drawn out first */ }
impl Thumbs { pub fn new(ctx: egui::Context) -> Thumbs; pub fn get(&mut self, e: &Entry, mime: &str, px: u32) -> Option<egui::TextureId>; pub fn frame_done(&mut self); }   // `get` queues what is missing; what was not asked for this frame leaves the queue
```

- [ ] **Step 1: Tests**: `the_standards_example` (`md5("file:///home/jens/photos/me.png")` is `c6ee772d9e49320e97ec29a7eb5b1697`); `uris_as_glib_writes_them` (`/a b/(1)+x,y.png` → `file:///a%20b/(1)+x,y.png`; `/ü#?` → `file:///%C3%BC%23%3F`; bytes that are not UTF-8 escaped); `a_round_trip_through_the_cache` (write then read: the picture's size and the three fields); `valid_only_for_the_same_file` (another mtime, another size, another URI); `a_png_without_fields_is_no_thumbnail`; `thumbnailer_entries` (`Exec=ffmpegthumbnailer -i %i -o %o -s %s -f` with a space in the input stays one argument; `MimeType=video/mp4;video/x-matroska;`); `sizes` (`for_pixels(96)` Normal, `(200)` Large, `(600)` XXLarge).
- [ ] **Step 2: The thread.** For a request: the cache if valid; else pictures (`image/*` the loader reads) through `rustop_common::dialog::picture::load` at the size's pixels, inside `catch_unwind`; else the first thumbnailer for the MIME type whose `TryExec` exists, run through `rustop_common::run` with a 10 s limit into a temp file, then read; the result written to the cache with its fields; a failure writes the fail file and is not tried again while it is valid. Never: a file over `Settings::thumbnail_limit_mb`, a path under `<cache>/thumbnails`, a file on a network mount (cifs, nfs, sshfs, or under `/run/user/*/gvfs`: `places::devices`' rules), anything when `Settings::thumbnails` is off. One at a time.
- [ ] **Step 3: In the views.** The grid and the list ask `Thumbs::get` for what they draw and fall back to the type icon. A picture's thumbnail is drawn with its own shape inside the cell.
- [ ] **Step 4: `ui/preview.rs`** (F11; hidden under 900 px of window): one item selected: its thumbnail at x-large, or for text (MIME `text/*` or sniffed as text) its first 4 kB in the monospace font, or the icon; then the name, kind · size, modified, created, where a link points, a picture's size in pixels (`picture::size` on the worker); several: "5 items", their total size; none: the folder shown, its item count and the volume's free space (`libc::statvfs`, on the worker). `State::preview` remembers it.
- [ ] **Step 5: Look at it**: a folder of pictures (copy some from `/usr/share/backgrounds` or `/usr/share/icons` into the scratch home), a PDF and a video if `/usr/share` has any (else make them: `ffmpeg -f lavfi -i testsrc=d=1 x.mp4` only if ffmpeg is there), the cache folder filling under the scratch `$XDG_CACHE_HOME`, a second start reading from it (no thumbnailer runs: check with `strace -f -e execve` or timestamps), the preview pane for each kind of selection, dark and light. Memory after scrolling 2 000 pictures: under 300 MB RSS; write the number in the ledger.
- [ ] **Step 6: The checks, and commit** `feat(file-explorer): thumbnails from the shared cache, and the preview pane`.

### Task 7: Names and the Trash

**Files:**
- Create: `file-explorer/src/{names,trash}.rs`
- Modify: `rustop-common` (publish the local-time helper the picker's date text uses, as `pub fn local_time(seconds: i64) -> Option<libc::tm>`), `main.rs`

**Interfaces — Produces:**
```rust
// names.rs
pub fn split(name: &OsStr) -> (OsString, OsString);                 // stem and extension with its dot: "a.txt" → ("a", ".txt"); "x.tar.gz" → ("x", ".tar.gz") (any .tar.*); ".bashrc" → (".bashrc", ""); "a." → ("a.", ""); "a.b.c" → ("a.b", ".c"); a folder's name is never split by callers
pub fn copy(name: &OsStr, n: u32, folder: bool) -> OsString;        // n=1 "a copy.txt", n=2 "a copy 2.txt"
pub fn both(name: &OsStr, n: u32, folder: bool) -> OsString;        // n=2 "a 2.txt"
pub fn link(name: &OsStr, n: u32, folder: bool) -> OsString;        // "a link.txt", "a link 2.txt"
pub fn fresh(base: &str, n: u32) -> OsString;                       // "New folder", "New folder 2"
pub fn free(dir: &Path, name: impl Fn(u32) -> OsString) -> PathBuf; // the first of n = 1, 2, … that nothing has (symlink_metadata), joined to dir
pub fn problem(name: &OsStr) -> Option<&'static str>;               // empty, ".", "..", holds '/', holds NUL, over 255 bytes
// trash.rs: Trash specification 1.0
pub struct Roots { pub home: PathBuf, pub mountinfo: String, pub uid: u32 }   // home: $XDG_DATA_HOME/Trash
impl Roots { pub fn system() -> Roots; }
#[derive(Clone, Debug, PartialEq)] pub struct Item { pub info: PathBuf, pub file: PathBuf, pub original: PathBuf, pub deleted: Option<SystemTime> }
pub fn info_text(original_as_stored: &Path, deleted: &libc::tm) -> String;    // "[Trash Info]\nPath=…\nDeletionDate=2026-12-31T14:05:09\n"; Path percent-encoded, '/' kept
pub fn parse_info(text: &str) -> Option<(PathBuf, String)>;
pub fn put(path: &Path, roots: &Roots, now: SystemTime) -> io::Result<Item>;  // the home trash for what is on its file system, else the mount's own ($topdir/.Trash/$uid only if .Trash is a real folder with the sticky bit, else $topdir/.Trash-$uid, made 0700); the info file first with O_EXCL (another name on EEXIST), then rename; never a copy: ErrorKind::CrossesDevices when neither will do. A folder's size goes into `directorysizes`. The link itself, never its target
pub fn list(roots: &Roots) -> Vec<Item>;                            // every trash: home, and each mount's two candidates; an info file without its file (or the reverse) is skipped
pub fn restore(item: &Item, to: &Path) -> io::Result<()>;           // parents made; fails with AlreadyExists when something is there (the caller asks); the info file removed after
pub fn remove(item: &Item) -> io::Result<()>;                       // for good: the file or tree (never following links), then the info, then its `directorysizes` line
```

- [ ] **Step 1: `names.rs`** tests asserting every example in the comments above, and `free_skips_what_is_there` (with a broken link of that name present), `problems`.
- [ ] **Step 2: `trash.rs`** tests in a temp folder standing for the home trash (`Roots { home: tmp/Trash, mountinfo: "", uid }`): `the_info_file` (`info_text("/home/m/a b.txt", tm 2026-12-31 14:05:09)` is exactly `"[Trash Info]\nPath=/home/m/a%20b.txt\nDeletionDate=2026-12-31T14:05:09\n"`); `parse_ignores_unknown_lines_and_takes_the_first_of_a_key`; `put_then_list_then_restore` (the file is back, both trash files gone); `two_of_one_name` (both kept, different names in the trash, each restores to its own content); `a_link_is_trashed_not_its_target` (Review Focus 4); `odd_names` (`b"\xff\n%-x"` round-trips: Review Focus 1); `restore_onto_something_fails_and_loses_nothing`; `remove_deletes_a_tree_without_following_links`; `a_folders_size_is_recorded` (a `directorysizes` line with its bytes and the encoded name); `orphans_are_not_listed`; and for another file system, when `/dev/shm` and the temp folder differ in `st_dev` (else the test returns early saying so): `on_another_file_system_the_mounts_own_trash_is_used` with a `mountinfo` text naming a temp folder there as a mount point.
- [ ] **Step 3: Implement, pass, the checks, commit** `feat(file-explorer): names for copies and new items, and the Trash specification`.

### Task 8: The operations

**Files:**
- Create: `file-explorer/src/ops/{mod,copy,run}.rs`
- Modify: `main.rs`

**Interfaces — Consumes:** `names`, `trash`. **Produces:**
```rust
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Copy(Vec<(PathBuf, PathBuf)>), Move(Vec<(PathBuf, PathBuf)>), Link(Vec<(PathBuf, PathBuf)>),   // (from, to): `to` is the full path it gets; Link: (target, the link's path)
    Trash(Vec<PathBuf>), Restore(Vec<trash::Item>), Delete(Vec<PathBuf>), EmptyTrash,
    NewFolder(PathBuf), NewFile { path: PathBuf, template: Option<PathBuf> },
}
pub fn into(sources: &[PathBuf], folder: &Path) -> Vec<(PathBuf, PathBuf)>;   // each source under its own name in `folder`
impl Op { pub fn title(&self) -> String; }                                   // "Copying 3 items", "Moving a.txt"…
#[derive(Clone, Debug, Default)] pub struct Progress { pub files: u64, pub files_total: Option<u64>, pub bytes: u64, pub bytes_total: Option<u64>, pub current: PathBuf }
#[derive(Clone, Debug, PartialEq)] pub enum Question { Conflict { from: PathBuf, to: PathBuf, merge: bool }, Failed { path: PathBuf, error: String } }
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Answer { Replace, Skip, KeepBoth, Retry, Cancel }
#[derive(Debug, Default)] pub struct Done { pub made: Vec<PathBuf>, pub inverse: Option<Op>, pub skipped: Vec<(PathBuf, String)>, pub replaced: usize, pub cancelled: bool, pub refused: Option<String> }
pub struct Env { pub trash: trash::Roots }
pub trait Control { fn progress(&self, p: &Progress); fn ask(&self, q: Question) -> (Answer, bool); fn wait_if_paused(&self) -> bool; }   // `ask` blocks; the bool is "for all the rest" of that kind; `wait_if_paused` returns false when cancelled
pub fn run(op: Op, env: &Env, control: &dyn Control) -> Done;                 // the whole of an operation, on the caller's thread: what the tests call
pub struct Job { pub id: u64, pub title: String, /* shared state */ }
pub fn start(op: Op, env: Env, wake: impl Fn() + Send + Sync + 'static) -> Job;   // a thread running `run`; `wake` after every change
impl Job { pub fn progress(&self) -> Progress; pub fn question(&self) -> Option<Question>; pub fn answer(&self, a: Answer, for_all: bool); pub fn paused(&self) -> bool; pub fn set_paused(&self, p: bool); pub fn cancel(&self); pub fn take_done(&mut self) -> Option<Done>; }
```
Rules the tests pin (the spec's "Copy and move"):
- A file is written as `.<name>.<random>.part` in the destination folder, given the source's mode and times, then renamed over the final name. Clone first (`ioctl(FICLONE)`), else `copy_file_range` in pieces of 8 MiB, else read and write; between pieces `wait_if_paused` is asked. A link is copied as a link; a fifo, socket or device is skipped with a reason.
- The count (files, bytes) runs on a second thread and fills `files_total`/`bytes_total` when done; copying does not wait for it.
- A move is `rename`; on `EXDEV` it is a copy, then the source removed, item by item, each only after its copy is whole.
- `to` exists: `Conflict` (`merge` when both are folders: Replace then means "merge into it" and asks again for what clashes inside). Replace of a file is the rename over it. KeepBoth takes `names::both`. Skip leaves both.
- Refused before anything is touched, with `Done::refused`: a folder copied or moved into itself or a descendant (by `absolute` paths, and by `canonicalize` of what exists); `from == to` for a move is a no-op; for a copy it becomes `names::copy` (that is Duplicate, and Paste where it was copied).
- `Delete` and `remove` never follow links.
- `inverse`: Copy and Link and NewFolder and NewFile → `Trash(made)`; Move → `Move` of the pairs actually moved, reversed; Trash → `Restore(items)`; Restore → `Trash(their original paths)`; Delete and EmptyTrash → None. What was skipped or replaced is not in it; `replaced` counts files overwritten.
- `Failed` is asked for an error on one item (Retry, Skip, Cancel); Skip records it in `skipped`.
- Cancel stops at the next piece: the temp file is removed, what was finished stays, `cancelled` is set, and `inverse` covers what was finished.

- [ ] **Step 1: A scripted `Control` for tests** (answers from a list, records the questions, can cancel after N pieces) and the tests, each in a temp folder:
  `copies_a_tree` (files, an empty folder, a link, a broken link: same bytes, modes, mtimes, links still links); `a_fifo_is_skipped_and_named`; `conflict_replace_skip_keep_both` (three runs; KeepBoth gives `a 2.txt`); `for_all_the_rest_is_asked_once`; `folders_merge_and_ask_inside`; `a_copy_onto_itself_is_a_copy_name` (`a copy.txt`; again `a copy 2.txt`); `into_itself_is_refused` (`/t/a` → `/t/a/b/a`, and through a link to `a`; nothing changed) (Review Focus 3); `a_move_is_a_rename` (same inode after); `a_move_across_file_systems_copies_then_removes` (between the temp folder and `/dev/shm` when their `st_dev` differ, else return early saying so); `cancel_mid_file_leaves_no_part_and_no_final` (a 64 MiB sparse file made with `set_len`, cancel after the first piece: no `.part`, no final name, the source whole) (Review Focus 2); `a_move_cancelled_across_file_systems_keeps_every_source_not_whole`; `an_unreadable_file_is_asked_about_and_skipped` (mode 000; skipped when root); `the_inverse_of_each` (run the inverse: the tree is as before, for Copy, Move, Link, NewFolder, NewFile, Trash); `inverse_leaves_out_what_was_replaced_or_skipped` (and `replaced == 1`); `delete_does_not_follow_links` (a link to a folder outside: the outside survives) (Review Focus 4); `odd_names_copy` (Review Focus 1); `new_file_from_a_template`; `empty_trash`; `pause_holds_and_resumes` (through `Job`); `progress_totals_arrive`.
- [ ] **Step 2: Fail, implement, pass.**
- [ ] **Step 3: The checks, and commit** `feat(file-explorer): copy, move, link, trash and delete as jobs with questions and an inverse`.

### Task 9: The operations in the window

**Files:**
- Create: `file-explorer/src/ui/{jobs,sheets}.rs`, `file-explorer/src/ui/sheets/{conflict,confirm}.rs`, `file-explorer/src/ui/rename.rs`
- Modify: `cmd.rs`, `ui/{mod,menu,status,items,list,grid}.rs`, `worker.rs` (templates)

`Cmd` gains: `NewFolder, NewFile(Option<PathBuf>), Rename, Duplicate, MakeLink, Trash, Delete, Undo, Redo, CopyToOther, MoveToOther`.

- [ ] **Step 1: Jobs.** `App` holds the running `Job`s, the undo and redo stacks (`Vec<Op>`, 50 each), and `fn start(&mut self, op: Op)`. A job's `Done`: `made` is selected in the pane that shows its folder (`Pane::select_paths`); `inverse` goes on the undo stack (a new job clears redo; undo runs the inverse and pushes *its* inverse on redo); the status row says what happened for two seconds, with the count of what Replace overwrote; `refused` and `skipped` are shown (a job that ended with either stays in the strip until dismissed, with the list). Undo of something that cannot be trashed is refused with the reason.
- [ ] **Step 2: `ui/jobs.rs`**, the strip above the status row: a row a job: its title, "14 of 230 · big.iso · 82 MB/s · 0:41 left", a bar (indeterminate until the total is known), Pause/Resume, Cancel. Speed is over the last three seconds; the time left only once the total is known. While any job runs the window repaints four times a second, and not otherwise.
- [ ] **Step 3: `ui/sheets.rs`**: one sheet at a time, drawn over the window with the rest dimmed and inert; Escape or its Cancel closes it; Enter presses the outlined button (`dialog::frame::button_row`). `sheets/conflict.rs`: for `Question::Conflict`: the name, both sides' size and date with the newer marked, "Merge" in place of "Replace" for two folders, Replace / Skip / Keep both, "for all the rest", Cancel (the job). For `Question::Failed`: the path and error, Retry / Skip / Cancel. `sheets/confirm.rs`: a question with a count and two buttons (used for Delete: "Delete 3 items for good? This cannot be undone.").
- [ ] **Step 4: The commands.** New folder (Ctrl+Shift+N): `names::fresh("New folder", n)` made at once, selected, in rename. New file ▸: "Empty file" and each regular file of the XDG Templates folder (`user-dirs.dirs`' `XDG_TEMPLATES_DIR`, listed by the worker when the menu opens). Duplicate (Ctrl+Shift+D), Make link, Delete (Shift+Delete, the confirm sheet), Trash (Delete; with `Settings::confirm_trash` the confirm sheet first; what cannot be trashed, `ErrorKind::CrossesDevices`, is asked about with "Delete for good" and "Skip"), Undo (Ctrl+Z), Redo (Ctrl+Shift+Z, Ctrl+Y), Copy/Move to the other pane (only when split). The context menu gets them, each only where it applies; in Trash, Recent and search results the ones that make things are absent.
- [ ] **Step 5: `ui/rename.rs`**, rename in place (F2 on one item): a text field over the name in whatever view, the stem selected (`names::split`; a folder's whole name); Enter renames (`Op::Move` of one pair, so it is undoable), Escape leaves, Tab renames and starts on the next item, Shift+Tab the previous; `names::problem` or a name that is taken is said under the field and nothing happens; clicking elsewhere renames. What was typed is never lost to a failed rename: the field stays with the error.
- [ ] **Step 6: Look at it.** In the scratch home: new folder and rename flow with Tab; duplicate; a copy of a few hundred MB between two folders on **disk** (make them under `/tmp/claude-1000/s/494002673007/scratchpad/big/`, e.g. `head -c 600M /dev/urandom`): the strip with speed and time, Pause, Resume, Cancel (no `.part` left: `ls -a`); a conflict of each kind answered each way; Delete's question; Undo and Redo of each; trash then undo. Dark and light, small window (the strip and sheets must fit 520×360).
- [ ] **Step 7: The checks, and commit** `feat(file-explorer): jobs with progress, questions, undo, and renaming in place`.

### Task 10: The clipboard

**Files:**
- Create: `file-explorer/src/clipboard.rs`
- Modify: `file-explorer/Cargo.toml` (`wl-clipboard-rs = "0.9"`), `cmd.rs`, `ui/{mod,menu,items}.rs`

**Interfaces — Produces:**
```rust
pub const URI_LIST: &str = "text/uri-list"; pub const GNOME: &str = "x-special/gnome-copied-files"; pub const KDE_CUT: &str = "application/x-kde-cutselection";
pub fn encode(paths: &[PathBuf], cut: bool) -> Vec<(&'static str, Vec<u8>)>;   // URI_LIST "file:///a%20b\r\nfile:///c\r\n"; GNOME "cut\nfile:///a%20b\nfile:///c" (or "copy"); KDE_CUT "1" or "0"; "text/plain;charset=utf-8" and "text/plain": the paths, a line each
pub fn decode(get: &dyn Fn(&str) -> Option<Vec<u8>>, types: &[String]) -> Option<(Vec<PathBuf>, bool)>;   // GNOME first; else URI_LIST with KDE_CUT's "1"; comment lines (#) and what is not a local file dropped; None when no files
pub fn set(paths: &[PathBuf], cut: bool) -> Result<(), String>;   // blocking: on the worker. wl-clipboard-rs `copy_multi`, served in the background
pub fn get() -> Option<(Vec<PathBuf>, bool)>;                     // blocking: on the worker
pub fn set_text(text: &str) -> Result<(), String>; pub fn clear();
```
`Cmd` gains: `Cut, Copy, Paste, CopyPath`.

- [ ] **Step 1: Tests**: `the_formats` (the exact bytes above for `["/a b", "/c"]`, cut and copy); `decode_prefers_gnome_then_kde` ; `decode_drops_comments_and_other_schemes` (`"#x\r\nsftp://h/a\r\nfile:///b\r\n"` → `/b`, copy); `odd_names_round_trip` (`b"/\xff\n%-x"` through `encode` then `decode`: Review Focus 1); `no_files_is_none`. And, `#[ignore]`d, to be run only inside the off-screen env: `set_then_get` (also `wl-paste --list-types` shows the five types).
- [ ] **Step 2: The commands.** Copy and Cut put the selection on the clipboard (on the worker); the window remembers the cut paths and draws them faint until the clipboard changes (checked when the window gains the focus) or they are pasted. Paste (into the folder shown, or into the one selected folder): `Op::Copy` or, for a cut, `Op::Move`, then the clipboard is cleared for a cut. Paste is disabled in the menu when the clipboard has no files (asked of the worker when the menu opens and on focus). Copy path (Ctrl+Shift+C): the paths as text, a line each.
- [ ] **Step 3: Look at it** off screen: copy and paste in the same folder (a "copy" name), cut and paste across folders (faint, then moved, clipboard empty: `wl-paste --list-types`), paste from a shell-made clipboard (`printf 'file:///…\r\n' | wl-copy --type text/uri-list`), copy path into `wl-paste`. Two windows (`--new-window` is Task 19: until then start the second with another `XDG_RUNTIME_DIR`… if that is awkward, say so and check with `wl-paste`/`wl-copy` alone).
- [ ] **Step 4: The checks, and commit** `feat(file-explorer): cut, copy and paste of files through the clipboard`.

### Task 11: Renaming several, and selecting by pattern

**Files:**
- Create: `file-explorer/src/rename.rs`, `file-explorer/src/ui/sheets/{rename_many,pattern}.rs`
- Modify: `cmd.rs`, `ui/{mod,menu,sheets}.rs`

**Interfaces — Produces:**
```rust
#[derive(Clone, Debug, PartialEq)]
pub enum Rule { Replace { find: String, with: String, case: bool }, Add { text: String, before: bool }, Number { name: String, start: u64, digits: usize } }
pub fn apply(rule: &Rule, names: &[OsString], folders: &[bool]) -> Vec<OsString>;   // Replace: in the whole name; Add: before the name or after the stem; Number: "<name> <n padded><ext>" in the order given, the extension kept
pub fn clashes(old: &[PathBuf], new: &[OsString], there: &dyn Fn(&Path) -> bool) -> Vec<Option<&'static str>>;   // a problem (`names::problem`), two becoming one name, or a name taken by something that is not itself being renamed away
pub fn order(pairs: Vec<(PathBuf, PathBuf)>) -> Vec<(PathBuf, PathBuf)>;            // so that a → b, b → c never overwrites (a swap goes through a temporary name)
```

- [ ] **Step 1: Tests**: `replace` (`find "IMG" with "Trip"`, with and without case); `add_before_and_after` (`after` on `a.txt` gives `a-x.txt`); `number` (`name "Trip", start 9, digits 3` on `[b.jpg, a.png]` → `Trip 009.jpg`, `Trip 010.png`); `clash_two_into_one`; `clash_with_a_bystander`; `no_clash_when_the_holder_moves_away` (`a→b, b→c`); `order_handles_a_chain_and_a_swap` (apply the ordered pairs to a temp folder: every content ends under its new name); `unchanged_names_are_left_out`.
- [ ] **Step 2: The sheet** (F2 with several selected): the three rules as tabs, their fields, and a scrolling list "old → new" for every item with clashes marked and named; Rename is disabled while any clash stands; it runs one `Op::Move` of the ordered pairs (one undo).
- [ ] **Step 3: Select matching…** (`Cmd::SelectMatching`): a sheet with one field; Enter calls `Pane::select_matching` and says how many. **New folder with selection**: `names::fresh("New folder", n)` made, then `Op::Move` of the selection into it, then rename in place of the folder (two ops: Undo twice; say so in the ledger).
- [ ] **Step 4: Look at it** (30 files renamed by each rule, a clash shown, undo), dark and light, small window.
- [ ] **Step 5: The checks, and commit** `feat(file-explorer): renaming several at once, and selecting by pattern`.

### Task 12: The Trash as a place

**Files:**
- Modify: `worker.rs`, `ops/run.rs` if needed, `cmd.rs`, `ui/{mod,menu,list,sidebar,sheets}.rs`

`Cmd` gains: `Restore, EmptyTrash`.

- [ ] **Step 1: Listing.** `Req::List(Place::Trash)` → `trash::list` as entries (`path` the file in the trash, `name` the original's, `origin` its original folder, `deleted`); the list view always shows From and Deleted there, sorted by Deleted, newest first. Test in `worker.rs`: `the_trash_lists_originals`.
- [ ] **Step 2: Commands there.** Restore (context menu, and a button in a strip over the view with "Empty Trash" beside it): `Op::Restore`; something already at the original place is the conflict sheet (Replace, Skip, Keep both). Delete there is `Op::Delete` of the trash's items through `trash::remove` (asked first). Empty Trash: asked when `Settings::confirm_empty`, with the count. Open on a trashed folder shows its contents read-only (its real path); on a file, nothing: the status row says "Restore it to open it". Cut, rename and New are absent there.
- [ ] **Step 3: The sidebar's Trash** shows the full or empty icon (`user-trash-full`, `user-trash`), kept current by watching the home trash's `info` folder.
- [ ] **Step 4: Look at it**: trash from two folders, the Trash view, restore one, restore onto a conflict, delete one, empty; Undo of a trash from the folder it came from. Dark and light.
- [ ] **Step 5: The checks, and commit** `feat(file-explorer): the Trash as a place, with restore and empty`.

### Task 13: Opening: applications, the terminal, the portals

**Files:**
- Create: `rustop-common/src/portal.rs` (feature `portal = ["dep:zbus"]`), `file-explorer/src/{apps,portal}.rs`
- Modify: `rustop-common/Cargo.toml`, `rustop-common/src/lib.rs`, `file-preview/src/chooser.rs` (becomes a call) and its `Cargo.toml`, `file-explorer/Cargo.toml` (`zbus = "5.19"`, feature `portal`), `worker.rs`, `cmd.rs`, `ui/{mod,menu}.rs`

**Interfaces — Produces:**
```rust
// rustop_common::portal
pub fn request(bus: &zbus::blocking::Connection, interface: &str, method: &str, body: impl FnOnce(&str /* handle_token */) -> B, limit: Option<Duration>) -> Result<(u32, HashMap<String, OwnedValue>), String>;   // listens for Response before calling; 0 ok, 1 cancelled, 2 other. (Shape it as zbus's types need; file-preview's `folder_on` is the model.)
pub fn choose_folder(title: &str, start: Option<&Path>) -> Result<Option<PathBuf>, String>;   // file-preview's `folder`, moved with its tests (the stand-in portal on a private bus)
// apps.rs
#[derive(Debug, PartialEq, Default)] pub struct Apps { pub default: Option<String>, pub others: Vec<String> }   // desktop ids
pub fn parse_gio_mime(output: &str) -> Apps;        // "Default application for “text/plain”: org.kde.kate.desktop", then Registered and Recommended lists; no default → None
pub fn apps_for(mime: &str) -> Apps;                // `gio mime <type>` through `rustop_common::run`; blocking
pub fn launch(app: &str, paths: &[PathBuf]) -> Result<(), String>;   // `gio launch <the desktop file's path> -- paths…`, environment from `launch_env`; the file found with `icons::find_desktop`
pub fn set_default(mime: &str, app: &str) -> Result<(), String>;     // `gio mime <type> <app>`
pub fn terminal(setting: &str, env: &dyn Fn(&str) -> Option<String>, installed: &dyn Fn(&str) -> bool) -> Option<Vec<String>>;   // the setting, $TERMINAL, xdg-terminal-exec, then ghostty, alacritty, foot, kitty
pub fn open_terminal(folder: &Path, setting: &str) -> Result<(), String>;   // started in the folder (`Command::current_dir`), `launch_env`
// portal.rs (this program's own)
pub fn register();                                   // host.portal.Registry.Register("me.olenik.file-explorer"); a failure is ignored
pub fn open_with_chooser(path: &Path) -> Result<(), String>;   // OpenURI.OpenFile, the fd opened O_PATH (never with O_NOFOLLOW: the portal refuses it), {ask: true}
pub fn email(paths: &[PathBuf]) -> Result<(), String>;         // Email.ComposeEmail {attachment_fds}
pub fn print(path: &Path) -> Result<(), String>;               // Print.Print
```
`Cmd` gains: `OpenWith(String), OpenWithOther, OpenTerminal, CopyTo, MoveTo, Email, Print, OpenInNewWindow` (inert until Task 19).

- [ ] **Step 1: The portal helper to `rustop-common`**, file-preview on it, its tests still passing: `cargo test -p rustop-common --all-features -p file-preview`. Commit `refactor(rustop-common): the portal's request and folder chooser, for file-preview and the explorer`.
- [ ] **Step 2: `apps.rs`** tests: `parses_gio_mime` (a captured sample with a default and both lists; one with "No default applications for …"); `the_terminal_in_order` (each rung, with fakes for env and installed); and `launch`/`set_default` argv built by pure helpers that the tests assert (`["gio", "launch", "/usr/share/applications/x.desktop", "--", "/a b"]`: check with `gio help launch` that `--` is accepted; if not, paths that start with `-` are passed as `./-x`-style absolute paths, which they already are).
- [ ] **Step 3: `portal.rs`** tested against a stand-in `org.freedesktop.portal.Desktop` on the test bus (as file-preview's chooser tests do): `open_with_chooser_sends_the_descriptor_and_ask`; `a_cancelled_chooser_is_not_an_error`; `no_portal_is_an_error_text`; `email_attaches`; `print_sends_the_pdf`.
- [ ] **Step 4: Open.** `Cmd::Open` on files: the worker groups the selection by MIME type (by name; where the name tells nothing, `mime::sniff` of the first 512 bytes), asks `apps_for` each type, and launches each default once with its files; a type without a default goes to `open_with_chooser`, file by file. More than ten files: the confirm sheet first. Without a session bus: `gio open`. Errors go to the status row. `Settings::single_click` makes one click open (and Ctrl/Shift clicks still select).
- [ ] **Step 5: The menu.** Open with ▸: the type's applications by their names and icons (`icons::app_name`, `find_app_icon`), filled by the worker when the menu opens, each starting all the selected files; Other… (the portal's chooser). Open terminal here (Shift+F4). Copy to… / Move to…: `rustop_common::portal::choose_folder` on a thread of its own, then the `Op`. E-mail…; Print… (only for `application/pdf`).
- [ ] **Step 6: Look at it** off screen, with stand-ins first in `PATH` for `gio` (a script that logs its arguments and, for `mime`, prints a canned answer) and for the terminal, and the stand-in portal on the test bus: a double click on a text file logs `gio launch … file`; five files of two types make two launches; Other… reaches the stand-in portal with `ask`; Shift+F4 logs the terminal with the right folder; Copy to… with the stand-in chooser's answer copies. **No real application or dialog is started.**
- [ ] **Step 7: The checks, and commit** `feat(file-explorer): opening files with their applications, Open with, the terminal, and the portals for choosing, e-mail and print`.

### Task 14: Columns, and Quick Look

**Files:**
- Create: `file-explorer/src/ui/{columns,quicklook}.rs`
- Modify: `pane.rs` (the column view's chain), `worker.rs`, `cmd.rs` (`QuickLook`: Space), `ui/{mod,items,toolbar}.rs`

- [ ] **Step 1: The chain** (pure, in `pane.rs`, with tests): in Columns view a pane shows its place's ancestors from a root (Home if the place is under it, else `/`) as columns, plus one more for a selected folder; `pub fn columns(&self) -> Vec<Column>` where `Column { place, entries, selected }`; listings for the ancestors come through the same `loaded` path (the pane asks for the places it needs: `pub fn wanted(&self) -> Vec<Place>`). Tests: `the_chain_from_home`; `selecting_a_folder_adds_its_column`; `selecting_a_file_ends_the_chain`; `left_and_right_move_between_columns`.
- [ ] **Step 2: `ui/columns.rs`**: columns of 220 px, scrolled sideways so the last is in view; each a list of icon and name with a ▸ on folders; a click selects (a folder opens beside), Right goes into the selected folder's column, Left back; the last column for a selected file is the preview pane's content. Selection, the band, the menu and keys within the focused column go through `items::interact`. Ctrl+3 and the toolbar's third view button.
- [ ] **Step 3: `ui/quicklook.rs`** (Space, when no text field has the focus and Ctrl was not just used to move the focus): covers the window; a picture at the window's size (`picture::load` with file-preview's limits: read `file-preview/src/worker.rs` for them; refuse over 64 MiB with a message), text (the first 256 kB, monospace, scrollable), what a thumbnailer draws at xx-large for other types, a folder's count and size (summed on the worker, counting up), else icon and facts. ← → go to the neighbours in the view's order, Enter opens, Space or Escape closes; the one picture is freed on close.
- [ ] **Step 4: Look at it**: the column view deep in a tree, wide and 700×500; Quick Look on a picture, a text file, a PDF if there is one, a folder, a binary; arrows through a folder of pictures (memory steady: note RSS before and after fifty). Dark and light.
- [ ] **Step 5: The checks, and commit** `feat(file-explorer): the column view and Quick Look`.

### Task 15: Search, Recent, groups

**Files:**
- Create: `file-explorer/src/{search,recent}.rs`
- Modify: `worker.rs`, `cmd.rs` (`Search`: Ctrl+F; `GroupBy(GroupBy)`), `ui/{mod,toolbar,list,grid,menu}.rs`

**Interfaces — Produces:**
```rust
// search.rs
pub struct Search { /* the thread and its stop flag */ }
pub fn start(root: PathBuf, text: String, contents: bool, hidden: bool, found: impl Fn(Vec<Entry>) + Send + 'static, done: impl Fn(Option<String>) + Send + 'static) -> Search;   // names: `order::passes` on each name under root, never following links, skipping dot folders unless `hidden`; batches of up to 200, at most every 100 ms; stops at 10 000 with done(Some("more than 10 000 …")); contents: `rg -l --null -F -i -- <text> <root>` when rg is installed, its lines read as they come
impl Search { pub fn stop(&self); }   // also on drop
// recent.rs
pub fn parse(xbel: &str) -> Vec<(PathBuf, i64)>;   // href (a local file) and `modified` as seconds, newest first; entities (&amp;) and percent-escapes undone; 200 at most
```

- [ ] **Step 1: Tests**: `finds_names_under_the_root`; `does_not_follow_links_or_loops` (a link to the root inside it: the walk ends) (Review Focus 4); `skips_hidden_folders_unless_asked`; `stops` (stop during a walk of a big temp tree: `done` comes at once and no more batches); `caps_at_ten_thousand` (with a small cap constant under `cfg(test)`); `recent_parses` (a sample with two bookmarks, one `sftp://`, one with `&amp;` and `%20`: one path, the right time); `recent_survives_nonsense`.
- [ ] **Step 2: Search in the window.** Ctrl+F or the toolbar's field: typing (after 250 ms without a key) goes to `Place::Search { root: the folder shown, text, contents }` in the same tab; results arrive in the list view with a Location column, "Searching…" then the count in the status row; a switch beside the field adds contents (absent when `rg` is not installed); Escape or emptying the field goes back to the root. Enter on a result opens it; "Open containing folder" in its menu goes to its folder with it selected. One search at a time a pane; leaving stops it.
- [ ] **Step 3: Recent.** `Req::List(Place::Recent)`: `recent::parse` of `$XDG_DATA_HOME/recently-used.xbel`, the ones that exist, as entries (Location column, sorted by Modified).
- [ ] **Step 4: Groups.** The ⋯ menu and the empty-space menu get Group by ▸ None, Kind, Modified, Size; the list draws `Row::Header` rows, the grid breaks its rows at a header. `items::interact`'s arrows skip headers.
- [ ] **Step 5: Look at it**: a name search under `/usr/share` (results stream, the window stays live, Escape stops it: CPU back to 0), contents with a stand-in `rg` or the real one on a scratch tree, Recent from a sample xbel placed in the scratch home, each grouping in both views. Dark and light.
- [ ] **Step 6: The checks, and commit** `feat(file-explorer): search, recent files, and groups`.

### Task 16: Volumes

**Files:**
- Create: `file-explorer/src/volumes.rs`, `file-explorer/src/ui/sheets/unlock.rs`
- Modify: `cmd.rs`, `ui/{mod,sidebar,status,sheets}.rs`, `worker.rs`

**Interfaces — Produces:**
```rust
#[derive(Clone, Debug, PartialEq)]
pub struct Volume { pub id: String, pub name: String, pub device: String, pub mount: Option<PathBuf>, pub size: u64, pub locked: bool, pub system: bool, pub ejectable: bool, pub can_power_off: bool, pub drive: Option<String> }
pub type Objects = HashMap<String, HashMap<String, HashMap<String, OwnedValue>>>;   // GetManagedObjects, by path, interface, property
pub fn volumes(objects: &Objects) -> Vec<Volume>;    // blocks with IdUsage "filesystem" or "crypto", not HintIgnore, not a crypto device that is unlocked (its cleartext device is shown instead); name: HintName, IdLabel, else "<size> volume"; system: HintSystem
pub enum Act { Mount, Unmount, Unlock(String), Eject }   // Eject: unmount everything of the drive, lock, Eject if ejectable, PowerOff if it can
pub fn act(volume: &Volume, act: Act) -> Result<Option<PathBuf>, String>;   // blocking, a thread of its own; `auth.no_user_interaction` is not set (polkit asks through the session's agent)
pub fn snapshot() -> Result<Vec<Volume>, String>;        // blocking
pub fn watch(changed: impl Fn() + Send + 'static);       // InterfacesAdded/Removed and PropertiesChanged on UDisks2; returns at once, a thread of its own
pub fn free(path: &Path) -> Option<(u64, u64)>;          // statvfs: free and total bytes; blocking
```

- [ ] **Step 1: Tests** for `volumes` over hand-built `Objects`: `a_mounted_partition`; `an_unmounted_stick` (named by its label); `no_label_is_named_by_size`; `ignored_and_non_filesystems_are_left_out` (swap, HintIgnore, a whole-disk device with a partition table); `a_locked_volume` and `an_unlocked_one_shows_its_cleartext_device`; `the_drive_decides_eject_and_power_off`; `device_names_drop_the_zero_byte`.
- [ ] **Step 2: The sidebar's Devices**: `snapshot()` at start and on `watch`'s report, merged with `places::devices` (mountinfo: the network mounts and whatever UDisks2 does not know; the same mount point is listed once); system volumes other than `/` are not listed unless mounted under `/run/media`, `/media` or `/mnt`. A click: mounted → go; unmounted → `Act::Mount`, then go; locked → the unlock sheet (a password field, never logged, cleared after), then mount and go. ⏏ on mounted or ejectable ones → `Act::Eject` (for a network mount from mountinfo: no button). A pane showing a place under a mount that goes away moves to Home with a status line. Errors (busy, refused) are shown in the status row with UDisks2's own words. A thin bar under each mounted entry: used space (`free`, asked on the worker, refreshed with the sidebar).
- [ ] **Step 3: Free space** at the right of the status row for the place shown ("212 GB free"), refreshed when the folder changes or a job ends.
- [ ] **Step 4: Look at it** off screen. The system bus is the real one: **only read from it** (`snapshot`, the sidebar's list, free space). Do not mount, unmount, unlock or eject anything on Matt's machine; those are covered by the unit tests and by reading the code against `udisksctl introspect`/`busctl --system introspect org.freedesktop.UDisks2 <path>` output for a real device. Say so in the report.
- [ ] **Step 5: The checks, and commit** `feat(file-explorer): volumes through UDisks2, and free space`.

### Task 17: Properties, permissions, archives

**Files:**
- Create: `file-explorer/src/archive.rs`, `file-explorer/src/ui/sheets/{properties,compress}.rs`
- Modify: `ops/{mod,run}.rs` (`Op::Compress`, `Op::Extract`, `Op::Chmod`), `worker.rs`, `cmd.rs`, `ui/{mod,menu,sheets}.rs`

**Interfaces — Produces:**
```rust
// archive.rs
pub fn is_archive(mime: &str, name: &OsStr) -> bool;                           // zip, tar and its compressed forms, 7z, rar, iso
pub fn compress(sources: &[PathBuf], archive: &Path) -> Option<Vec<OsString>>; // ["bsdtar", "-a", "-cf", archive, "-C", <their folder>, "--", names…]; None when the sources are not all in one folder
pub fn list(archive: &Path) -> Vec<OsString>;                                  // ["bsdtar", "-tf", "--", archive]
pub fn extract(archive: &Path, into: &Path) -> Vec<OsString>;                  // ["bsdtar", "-xf", archive, "-C", into]; no absolute paths or ".." (bsdtar's default; say which flag makes it sure)
pub fn single_top(listing: &str) -> Option<String>;                            // the one top-level name every line starts with
pub fn folder_name(archive: &OsStr) -> OsString;                               // "a.tar.gz" → "a"
// ops: Op::Compress { sources, archive }, Op::Extract { archive, into: PathBuf, own_folder: bool }, Op::Chmod(Vec<(PathBuf, u32)>)
```
`Cmd` gains: `Properties, Compress, ExtractHere, ExtractTo`.

- [ ] **Step 1: `archive.rs`** tests: the argv of each; `single_top` (`"a/\na/b\na/c/d\n"` → `a`; `"a\nb\n"` → None; `"./a/x\n"` → `a`); `folder_name`; `odd_names_stay_one_argument` (Review Focus 1). In `ops`: `compress_then_extract_round_trips` (needs `bsdtar`: return early saying so if it is missing), `extract_makes_its_own_folder_unless_one_top_item`, `a_cancelled_extract_kills_the_child_and_says_so`, `chmod_and_its_inverse`. The jobs run the command as a child, report "items done" from its `-v` lines if cheap, else an indeterminate bar; Cancel kills it; its last error line is the failure. Extract has no inverse; Compress's is `Trash([archive])`; Chmod's is the old modes.
- [ ] **Step 2: Compress… sheet**: a name field ending in a type picked from zip, tar.zst, tar.gz, 7z (default: the single item's name, or "Archive", `.zip`); the archive is made beside the items (`names::free`). Extract here; Extract to… (the portal's folder chooser).
- [ ] **Step 3: `sheets/properties.rs`** (Alt+Enter; for the selection, or the folder shown when nothing is selected): icon and name (a field: Enter renames), kind and MIME type (sniffed when the name tells nothing), location, size (a folder's summed on the worker, never following links, shown counting up with the item count; stopped when the sheet closes) (Review Focus 4), created, modified, accessed, the link's target; **Opens with**: the default application's name and icon, and Change…, which lists the type's applications and sets the one picked (`apps::set_default`); **Permissions**: owner and group by name (`libc::getpwuid_r`/`getgrgid_r`; the number when unknown), a 3×3 grid of read/write/execute, Apply (enabled when changed; `Op::Chmod`, so undoable; only for files the user owns, else the grid is read-only and says why). A mount point: its file system, capacity bar and free space. Several items: count, total size, and the permission boxes they share (mixed ones shown as mixed and left alone unless clicked).
- [ ] **Step 4: Look at it**: properties of a file, a folder (size counting up), a link, a broken link, twenty items, `/` (the volume); chmod and undo; compress three files to each type and extract each; a cancelled extract of something large. Dark and light, 520×360 (the sheet scrolls).
- [ ] **Step 5: The checks, and commit** `feat(file-explorer): properties and permissions, compress and extract`.

### Task 18: Drag and drop

**Files:**
- Create: `file-explorer/src/dnd.rs`
- Delete: `file-explorer/examples/dnd_spike.rs` (read it first: it is the proof this task is built from, with its log of what sway sends)
- Modify: `ui/{mod,items,sidebar,toolbar,tabs,list,grid,columns}.rs`, `portal.rs` (FileTransfer), `clipboard.rs` (FileTransfer on copy)

**Interfaces — Produces** (the spike's recommended shape):
```rust
pub use wayland_client::protocol::wl_data_device_manager::DndAction;
pub struct Dnd { /* owns the thread on winit's wl_display (Backend::from_foreign_display); Drop wakes and joins it */ }
pub struct DropId(u64);
pub enum Event {
    Over { pos: egui::Pos2, own: bool, files: bool },
    Left,
    Dropped { id: DropId, pos: egui::Pos2, paths: Vec<PathBuf>, own: bool, ctrl: bool, shift: bool },   // the modifiers as they arrive right after the drop
    Ended,                                                                                                 // our own drag is over, taken or not
}
impl Dnd {
    pub fn new(cc: &eframe::CreationContext) -> Option<Dnd>;                 // None when the display is not Wayland's: then nothing drags, and nothing else changes
    pub fn start(&mut self, paths: &[PathBuf], ctrl: bool, shift: bool) -> bool;   // offers text/uri-list, text/plain and the portal's types; actions narrowed by the modifiers held at the start (Ctrl: copy only; Shift: move only; else copy, move and ask)
    pub fn raw_input(&mut self, raw: &mut egui::RawInput);                   // after `start`: the button's release and PointerGone; during a drag over us: PointerMoved from the drag's motion
    pub fn poll(&mut self) -> Option<Event>;
    pub fn accept(&self, action: Option<DndAction>);                         // what dropping here would do, whenever it changes; None refuses
    pub fn finish(&self, id: DropId, action: Option<DndAction>);
}
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Drop { Copy, Move, Link }
pub fn action(same_fs: bool, ctrl: bool, shift: bool) -> Drop;             // pure: Ctrl+Shift link, Ctrl copy, Shift move, else move on one file system and copy across
```
What the spike found, which this must respect: a protocol error on the shared connection kills the window, so every request is guarded (`set_actions` once on a source; `finish` only for a drop whose action is not none; nothing sent to an object after its `cancelled`/`leave`); wlroots sends `cancelled` after `dnd_finished`: the first ends the drag; `leave` comes after `drop`; the pointer and keyboard are made on the seat's `capabilities`; egui stays "dragging" unless the release is injected; surface coordinates divided by `ctx.zoom_factor()` are egui points; reading a drop's data is on its own thread with a size cap (16 MiB) and a timeout (woodhouse's `read_capped`/`write_timed` in `woodhouse/src/wl/clip.rs` are the model: move them to `rustop-common` behind a feature if they can be shared without dragging woodhouse's types along, else note why not).

- [ ] **Step 1: `dnd.rs`** from the spike, with the pure parts tested: `the_action_for_the_keys` (the table above); `uri_list_out` and `uri_list_in` reuse `clipboard::{encode, decode}`.
- [ ] **Step 2: Sources.** `items::interact` starts a drag when a press on an item's `hit` moves 6 px: the selection if the item is in it, else that item alone (which it then selects). Nothing follows the pointer (sway shows no icon without a surface): the dragged items are drawn faint while the drag lasts, and the status row says "Moving 3 items" / "Copying…" as the target under the pointer decides.
- [ ] **Step 3: Targets**, one function: `fn target_at(&self, pos) -> Option<Target>` where a target is a folder item, a crumb, a sidebar place, Trash, the Bookmarks header, a tab, a pane's empty space. The target under the pointer is outlined in the accent; `Dnd::accept` is told what a drop there would do (None over nothing, over the dragged items themselves, or over a folder being dragged). Held 700 ms over a folder item or a tab: it opens. On `Dropped`: the `Op` by `action(...)` with the modifiers that came with the drop (Trash → `Op::Trash`; Bookmarks → bookmark each folder), `finish` with it, and a drop from another program selects what it made.
- [ ] **Step 4: The portal's FileTransfer**, in `portal.rs`: `pub fn transfer_key(paths: &[PathBuf]) -> Result<String, String>` (`StartTransfer {writable: false, autostop: true}`, `AddFiles` 16 descriptors a call) and `pub fn transfer_files(key: &str) -> Result<Vec<PathBuf>, String>` (`RetrieveFiles`), on `org.freedesktop.portal.Documents`, tested against a stand-in on the test bus. A drag's source answers a `send` for `application/vnd.portal.filetransfer` or `application/vnd.portal.files` with a key made then (on the reading thread, never the UI's); a drop that offers no `text/uri-list` but one of those is read through `transfer_files`. The clipboard's copy offers the key too only if it can be made lazily; if `wl-clipboard-rs` needs the bytes up front, leave the clipboard without it and write the `shortcut:` comment.
- [ ] **Step 5: Look at it** off screen with the driver (`m`, `d`, `l`, `u`, `M`): a file onto a folder (moved), with Ctrl held from the start (copied), onto a sidebar bookmark, onto a crumb, onto the other pane, onto a tab after it switches, onto Trash; between two windows of the program (the second with another `XDG_RUNTIME_DIR` until Task 19's `--new-window`: both on the same `WAYLAND_DISPLAY`); from the window into `mpv`/another real target only if one is safe to start off screen with a stand-in, else skip and say so; a drop from `wl-copy`-less sources cannot be faked: a second instance is the other program. After each: egui is not stuck (a click selects), and no protocol error in the program's stderr.
- [ ] **Step 6: The checks, and commit** `feat(file-explorer): drag and drop inside the window and with other programs`.

### Task 19: A part of the desktop

**Files:**
- Create: `file-explorer/src/{ipc,fm1}.rs`, `file-explorer/org.freedesktop.FileManager1.service`, `file-explorer/src/ui/sheets/settings.rs`
- Modify: `main.rs`, `portal.rs` (Inhibit, Notification), `settings.rs` (per-folder views), `ui/{mod,sheets,menu}.rs`, `cmd.rs`, `file-explorer/{Makefile,file-explorer.desktop}`, `wm/sway/config`

**Interfaces — Produces:**
```rust
// ipc.rs
#[derive(Debug, PartialEq)] pub enum Request { Open(Vec<PathBuf>), Select(Vec<PathBuf>), Properties(Vec<PathBuf>) }
pub fn encode(r: &Request) -> String; pub fn decode(line: &str) -> Option<Request>;   // one line: the verb, then file:// URIs (`places::to_uri`/`from_uri`) separated by spaces
pub fn socket() -> PathBuf;                                                            // runtime_dir()/file-explorer.sock
pub fn listen(to: Sender<Request>, wake: impl Fn() + Send + 'static) -> io::Result<()>;   // the lock's holder: removes a stale socket, binds, a thread; every line of every connection is a request
pub fn send(r: &Request) -> io::Result<()>;                                            // a later launch
// fm1.rs
pub fn serve(to: Sender<Request>, wake: impl Fn() + Send + Sync + 'static);            // a thread: the session bus, the object /org/freedesktop/FileManager1 with ShowFolders, ShowItems, ShowItemProperties (as, s), then the names org.freedesktop.FileManager1 (not replacing an owner; fine if refused) and me.olenik.FileExplorer. No bus: returns quietly
// portal.rs
pub struct Inhibited(/* the request's handle */); pub fn inhibit(reason: &str) -> Option<Inhibited>;   // Inhibit.Inhibit(window "", flags 4|1: suspend and logout); released on drop
pub fn notify(id: &str, title: &str, body: &str);                                       // Notification.AddNotification
// settings.rs
pub struct Views { /* folder → (view, zoom, sort, group), 500 at most, oldest out */ }
impl Views { pub fn parse(text: &str) -> Views; pub fn print(&self) -> String; pub fn get(&self, folder: &Path) -> Option<…>; pub fn set(&mut self, folder: &Path, …); }   // state_dir()/file-explorer/views
```

- [ ] **Step 1: `ipc.rs`** tests: `a_round_trip_of_each_request` with odd names; `two_senders_at_once_lose_nothing` (two threads sending 50 requests each to a listener in a temp runtime folder: 100 arrive); `a_stale_socket_is_replaced`; `nonsense_lines_are_dropped`.
- [ ] **Step 2: `main.rs`.** Without `--new-window`: `single_instance("file-explorer")`; the holder listens and serves FileManager1; a later launch sends `Open(paths)` (or `Select` with `--select` or for a path that is a file; nothing but a focus request when it has no paths) then has sway focus the window, as the template does, and exits. With `--new-window`: no lock, no socket, no bus names; it opens its paths. With `--service`: no tab of its own until the first request, Home after two seconds without one. In the window: `Open` → a tab each (a folder already shown in a tab is activated instead); `Select` → the parent in a tab with the items selected and scrolled to; `Properties` → that, and the sheet. `Cmd::NewWindow` (Ctrl+N) and Open in new window start `current_exe() --new-window <place>`.
- [ ] **Step 3: `fm1.rs`** tested on the test bus: `show_items_arrives_as_a_select_request`; `show_folders_as_open`; `properties`; `uris_that_are_not_local_files_are_dropped`; `a_taken_name_is_not_fought_for`.
- [ ] **Step 4: Inhibit and notify.** While any job runs, one `Inhibited` is held ("Copying files"); a job that took over ten seconds and ends while the window does not have the focus sends one notification ("Copied 230 items to Backup", or how it failed). Both tested against the stand-in portal: `inhibits_while_a_job_runs_and_releases`, `notifies_only_when_unfocused_and_slow` (the rule as a pure function).
- [ ] **Step 5: Settings sheet** (Ctrl+,): the spec's list, each a toggle (`rustop_common::toggle`), a choice or a field, saved as it changes and applied to open panes. **Per-folder views**: when on, a pane's view, zoom, sort and group are saved to `Views` when changed and taken from it on `go`.
- [ ] **Step 6: The files.** `file-explorer.desktop` (`Name=Files`, `Comment=Browse and manage files`, `Exec=/home/matt/.local/bin/file-explorer %F`, `Icon=system-file-manager`, `MimeType=inode/directory;`, `Categories=System;FileManager;`, `StartupWMClass=me.olenik.app.file-explorer`); the `.service` file (`Exec=/home/matt/.local/bin/file-explorer --service`, with the comment the notifications one has); the `Makefile`'s `install` puts both in place, runs `update-desktop-database` on the applications folder if it is installed, and writes `$(XDG_CONFIG_HOME or ~/.config)/rustop-mimeapps.list` with `[Default Applications]` / `inode/directory=me.olenik.file-explorer.desktop` only if no such file exists, else prints the line to add. `wm/sway/config`: `bindsym $mod+Shift+f exec ~/.local/bin/file-explorer` beside the other program keys (check it is free there first), then `make test-wm`.
- [ ] **Step 7: Look at it** off screen (`make -C file-explorer install PREFIX=<a scratch prefix>` to see what it would install, never the real `~/.local`): a second launch with two folders adds two tabs and focuses; `--select` a file; `--new-window`; on the test bus `busctl --user call org.freedesktop.FileManager1 /org/freedesktop/FileManager1 org.freedesktop.FileManager1 ShowItems ass 1 file:///… ""` selects it; the settings sheet, each setting taking effect; per-folder views across a restart.
- [ ] **Step 8: The checks, and commit** `feat(file-explorer): hand-over, FileManager1, settings, and its place in the session`.

### Task 20: Fit and finish: sizes, speed, memory, the manual

**Files:**
- Create: `file-explorer/README.md`, `file-explorer/docs/screenshots/*.png`
- Modify: root `README.md`, `rustop-skill/SKILL.md` (the lists that name the launchable programs and the shared code), whatever the measurements show needs fixing

- [ ] **Step 1: Sizes.** At 520×360, 620, 700×500, 900, and tiled wide: nothing overlaps or is cut off; the preview pane hides under 900 px and the sidebar under 620 px and both return; the toolbar's search folds to its icon; sheets and the jobs strip fit the smallest. Fix what does not.
- [ ] **Step 2: A huge folder.** 200 000 empty files in a folder on disk under the scratchpad (`seq` and `xargs touch`): the first frame is immediate, the listing appears within two seconds, scrolling and Ctrl+A stay smooth, sorting by each key does not stall the UI (sort on the worker if it does), memory noted. A folder removed while shown; a folder made unreadable while shown (Review Focus 5): add `Pane`/`App`-level tests for whatever was fixed.
- [ ] **Step 3: After real use**: an hour's worth compressed into a script (open twenty folders in tabs and close them, scroll 2 000 thumbnails, Quick Look fifty pictures, run and cancel copies, search twice): RSS before and after (`ps -o rss=`), idle CPU after (`top -b -n 3 -p`: 0.0), threads (`ls /proc/<pid>/task | wc -l`) back to the resting number. Anything that grew without bound is a bug to fix here.
- [ ] **Step 4: The manual.** `file-explorer/README.md`: what it is, the window's parts, the three views, every key (one table), the context menus, operations and their rules (conflicts, what undo does and does not), the Trash, search, volumes, drag and drop, what it reads and writes on disk, the desktop integration and the one step that is Matt's (`xdg-mime`/`rustop-mimeapps.list` for other sessions), the limits (the spec's non-goals, and every `shortcut:` in the code: `grep -rn 'shortcut:' file-explorer/src`), and testing (the `dev/` scripts). Root `README.md`: contents, the products table, "To run, per product" (bsdtar, gio, udisks2, rg optional…), a manual section with two screenshots, the sway key. Screenshots in a dark and a light scheme, taken off screen, named as the other products' are.
- [ ] **Step 5: `make test` at the root** (every project), `make test-wm`, the checks. Commit `docs(file-explorer): the manual, and what the measurements fixed`.

---

## After the plan

Three rounds of review and repair, each: a visual review (every screen in both schemes, at three sizes, against the house look and the three studied file managers) and a code review (correctness first: data loss, hangs, panics; then the house rules; then what can be deleted), by reviewers who did not write the code; the findings checked, fixed, and the fixes verified off screen. Then the branch is offered to Matt for merge and install: neither is done without his word.
