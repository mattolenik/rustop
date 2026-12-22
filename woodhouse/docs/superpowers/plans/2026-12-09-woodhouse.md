# Woodhouse Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A resident Alfred-style launcher (apps, commands, open windows, web search) and a hold-and-release Alt+Tab switcher with live thumbnails, for Matt's swayfx desktop, replacing rofi there.

> **Changed 2026-12-10:** woodhouse is no longer a systemd service. sway starts one daemon per
> session (`exec /home/matt/.local/bin/woodhouse daemon`), the lock and socket are
> `$XDG_RUNTIME_DIR/woodhouse-$WAYLAND_DISPLAY.{lock,sock}`, a client with no daemon starts
> `woodhouse daemon` itself, and launched apps get the daemon's own (sway's) environment.
> `systemd/woodhouse.service` is gone. The steps below are kept as they were run; see the
> spec for the current design.

**Architecture:** One process, `woodhouse daemon`, started by sway (originally a systemd user service; see the note above). It keeps the app/command indexes (inotify-fresh), the window most-recent order (sway IPC events) and a small per-window thumbnail cache. `woodhouse apps|windows` is a tiny client that writes one line to a Unix socket. On show, the daemon maps a full-output layer-shell overlay on the output under the cursor and draws egui on it with egui_glow; on hide it destroys the surface and frees capture buffers.

**Tech Stack:** Rust 2024; `smithay-client-toolkit` 0.21 (layer shell, seat, keyboard via xkbcommon, pointer, outputs, foreign-toplevel list); `wayland-protocols` 0.32 (ext-image-copy-capture, ext-image-capture-source, linux-dmabuf); `egui` + `egui_glow` 0.38; `khronos-egl` + `wayland-egl`; `serde_json`; `resvg`; `libc`.

**Spec:** `docs/superpowers/specs/2026-12-08-woodhouse-design.md` — read it before any task. Source of copied code: `~/widgets/statusbar` (read its `AGENTS.md`).

## Global Constraints

- Rust 2024, egui/egui_glow **0.38**, the statusbar's exact dependency versions; a new dependency needs a reason in the commit message. Dev-dependencies for test tools are fine.
- Catppuccin Mocha + `/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf` (copy `theme.rs`). Look carried from rofi: 2 px accent `#89b4fa` border, 10 px radius, selected row on `#45475a`, match highlight bold `#f9e2af`.
- One instance per compositor: `flock` on `$XDG_RUNTIME_DIR/woodhouse-$WAYLAND_DISPLAY.lock`; a second `daemon` on the same compositor exits 0 silently. Socket: `$XDG_RUNTIME_DIR/woodhouse-$WAYLAND_DISPLAY.sock`.
- Never block the event-loop thread on disk, subprocesses or sway IPC; never panic on data files or user input; skip unreadable files.
- Idle while hidden: 0.0 % CPU in `top`; no full-size capture buffers and no GPU textures held while hidden.
- State files in `$XDG_STATE_HOME/woodhouse/` (default `~/.local/state/woodhouse/`), written to a temp file then `rename`d. Nothing imported from rofi.
- Spawned processes: detached (`setsid`, null stdio), `~/.local/bin` prepended to `PATH` if missing.
- Web search: `firefox https://duckduckgo.com/?q=<percent-encoded query>`.
- Every visual/input test runs on the headless sway (`~/widgets/statusbar/scripts/headless`). Never move Matt's cursor, click, or send keys on the live session.
- Install: `cargo install --path . --root ~/.local`. `cargo clippy --all-targets` warning-free at every commit. Commit subjects `feat:`/`fix:`/`test:`/`docs:`, ending with the `Co-Authored-By` line the session gives.

## Review Focus

1. **Odd `.desktop` files** (no `Name`, localized-only keys like `Name[de]`, `Exec` with quotes and `%%`, non-UTF-8 bytes, `[Desktop Action]` sections after the entry) → skipped or parsed correctly, never a panic. Pinned in Task 2.
2. **Non-ASCII titles and names** (`Café — Ünïcode`, emoji) → match highlights are char indices, no slicing panic. Pinned in Task 6.
3. **The selected window closes while the switcher is open** → selection clamps to a live window; switching never targets a gone `con_id`. Pinned in Task 9.
4. **Alt+Tab pressed several times before the overlay has keyboard focus** → each press steps; release switches to the stepped-to window, not the first. Pinned in Task 9.
5. **Shell and URL metacharacters in the query** (`a&b "c" ;`, `!w`) → web URL fully percent-encoded; only Ctrl+Enter hands text to `sh -c`. Pinned in Task 3.

---

## File Structure

```
Cargo.toml
src/main.rs            CLI: `daemon` | `apps` | `windows [--prev]`; daemon wiring
src/lock.rs            copied verbatim from statusbar
src/theme.rs           copied from statusbar (drop unused colours)
src/test_util.rs       copied from statusbar (calloop drain helper)
src/ctl.rs             socket protocol, client send, listener thread
src/apps.rs            desktop entry index
src/commands.rs        $PATH executable index
src/actions.rs         spawning, web URL, sway command strings
src/matcher.rs         fuzzy scorer
src/results.rs         merged result rows
src/history.rs         usage counts + query history files
src/windows.rs         sway tree → windows, MRU, app ↔ window mapping
src/sway/ipc.rs        copied from statusbar: Conn, encode/decode, Commander (popup code removed)
src/sway/worker.rs     window/workspace subscription → snapshots
src/watch.rs           inotify index refresher
src/icons.rs           copied from statusbar, loader keyed by icon name
src/launcher.rs        launcher key/selection state machine
src/switcher.rs        switcher state machine
src/thumbs.rs          thumbnail fit size, cache, capture scheduling
src/daemon.rs          Daemon state: messages in, view changes and actions out
src/ui.rs              egui drawing: card, rows, preview pane, tiles
src/wl/mod.rs          event loop, overlay show/hide, output probe
src/wl/gl.rs           EGL (surfaceless context + window targets), capture downscale + readback
src/wl/dmabuf.rs       copied from statusbar
src/wl/capture.rs      adapted from statusbar: sessions + shared buffer pool
src/wl/keyboard.rs     xkb keysyms/modifiers → egui events, Alt state
src/wl/input.rs        copied from statusbar (pointer → egui)
examples/keys.rs       virtual keyboard for headless tests
systemd/woodhouse.service
```

Shared message type, defined in Task 1 in `src/daemon.rs` and extended by later tasks (each task adds only its own variants):

```rust
pub enum Msg {
    Ctl(ctl::Cmd),                          // Task 8
    Sway(windows::Snapshot),                // Task 7
    SwayGone,                               // Task 7
    Apps(Vec<apps::App>),                   // Task 7
    CommandsDir(PathBuf, Vec<String>),      // Task 7
    Icon(String, Option<ColorImage>, Option<ColorImage>), // Task 1 (name, 24 px, 96 px)
}
```

---

### Task 1: Scaffold, copied modules, CLI skeleton

**Files:**
- Create: `Cargo.toml`, `.gitignore` (`/target`), `src/main.rs`, `src/lock.rs`, `src/theme.rs`, `src/test_util.rs`, `src/sway/mod.rs`, `src/sway/ipc.rs`, `src/icons.rs`, `src/daemon.rs` (only `Msg` with the `Icon` variant for now)

**Interfaces:**
- Produces: `lock::acquire(&Path) -> io::Result<Option<File>>`; `sway::ipc::{Conn, Commander, RUN_COMMAND, SUBSCRIBE, GET_TREE, socket_path}` (make `socket_path` `pub`); `Commander::new() -> Commander`, `Commander::run(&self, String)`; `icons::spawn_loader(rx: mpsc::Receiver<String>, tx: calloop::channel::Sender<Msg>)` where each request is an **icon name or absolute path** (not an app_id) and the reply is `Msg::Icon(name, small_24, big_96)`; `icons::{find_icon, load, SIZE = 24, BIG = 96}`; `theme::apply(&egui::Context)`.

- [ ] **Step 1:** `Cargo.toml` with the statusbar's `[dependencies]` and `[profile.release] strip = true`, package `woodhouse`. Copy `lock.rs`, `theme.rs`, `test_util.rs` and `sway/ipc.rs` with their tests; remove `open_popup`/`place_popup`/`popup_x`/`spawn_worker*`/`snapshot`/`session` and their tests from `ipc.rs` (the worker is rewritten in Task 7). Change log prefixes to `woodhouse:`.
- [ ] **Step 2:** Copy `icons.rs`; change the loader to take icon names: `find_icon(name, roots, &["breeze", "hicolor"], size)`, or `load(path)` when the name is an absolute path. Drop `find_desktop`/`icon_name`/`fallback_glyph` (Task 2 parses entries). Keep and adapt its tests; `BIG` becomes a local `96`.
- [ ] **Step 3:** `main.rs`: parse args; `daemon` → take the lock (exit 0 if held), print `woodhouse: daemon stub` and exit 0; `apps`, `windows`, `windows --prev` → print the command (Task 8 wires them); anything else → usage on stderr, exit 2.
- [ ] **Step 4:** Run `cargo test && cargo clippy --all-targets`. Expected: copied tests pass, no warnings (use `#[allow(dead_code)]` only on modules later tasks consume, with a `// used from Task N` comment, removed by that task).
- [ ] **Step 5:** Commit `feat: scaffold woodhouse from the statusbar's sway, icon and theme code`.

### Task 2: Desktop entry index

**Files:** Create `src/apps.rs` (tests inline, `#[cfg(test)]`, tempdir via `std::env::temp_dir()` + unique name as the statusbar's icon tests do).

**Interfaces:**
- Produces:
  ```rust
  #[derive(Clone, Debug, PartialEq)]
  pub struct App { pub id: String, pub name: String, pub generic: Option<String>, pub comment: Option<String>,
                   pub keywords: Vec<String>, pub exec: String, pub icon: Option<String>, pub terminal: bool,
                   pub path: Option<PathBuf>, pub wm_class: Option<String> }
  pub fn parse(id: &str, text: &str) -> Option<App>
  pub fn scan(dirs: &[PathBuf]) -> Vec<App>            // earlier dirs win by id; sorted by name
  pub fn app_dirs() -> Vec<PathBuf>                    // $XDG_DATA_HOME/applications, then $XDG_DATA_DIRS/*/applications (default /usr/local/share:/usr/share)
  pub fn command_line(app: &App) -> String             // Exec minus field codes; Terminal=true → "ghostty -e <exec>"
  pub fn steam_game(exec: &str) -> Option<&str>        // "steam steam://rungameid/1062090" → Some("1062090")
  ```
- `id` is the desktop ID: path relative to the applications dir with `/` → `-` (e.g. `kde/foo.desktop` → `kde-foo.desktop`).
- Only the `[Desktop Entry]` group is read; unlocalized keys only (`Name`, not `Name[de]`). `parse` returns `None` for `Type` ≠ `Application`, `NoDisplay=true`, `Hidden=true`, `OnlyShowIn` without `sway`, `NotShowIn` containing `sway`, missing `Name` or `Exec`. `scan` reads files with `fs::read` + `String::from_utf8_lossy`, recurses into subdirectories, skips unreadable files.
- `command_line` is run with `sh -c` (Task 3). shortcut comment: desktop-spec quoting is treated as shell quoting, correct for the entries on this machine; implement the spec's escape rules if an entry breaks.

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[test] fn parses_basic_entry()        // Name/GenericName/Comment/Keywords=a;b;/Icon/Terminal/Path/StartupWMClass all land in App
  #[test] fn ignores_action_groups()     // "[Desktop Entry]\nName=A\nExec=a\n[Desktop Action new]\nName=B\nExec=b" → name "A", exec "a"
  #[test] fn localized_keys_ignored()    // only "Name[de]=X" → None
  #[test] fn hidden_entries_skipped()    // NoDisplay=true, Hidden=true, OnlyShowIn=GNOME;, NotShowIn=sway;, Type=Link → None each
  #[test] fn field_codes_stripped()      // Exec=firefox %u → "firefox"; Exec=app --x=%%y %F → "app --x=%y"; Exec="/opt/my app/run" %f → "\"/opt/my app/run\""
  #[test] fn terminal_wrapped()          // Terminal=true, Exec=htop → "ghostty -e htop"
  #[test] fn steam_game_id()             // steam_game("steam steam://rungameid/1062090") == Some("1062090"); steam_game("firefox") == None
  #[test] fn user_dir_overrides_system() // same id in dir0 and dir1 → dir0's Name wins
  #[test] fn subdir_id_and_bad_utf8()    // dir/kde/x.desktop → id "kde-x.desktop"; a file with invalid UTF-8 in Comment still parses
  ```
- [ ] **Step 2:** `cargo test apps::` → FAIL (not defined).
- [ ] **Step 3:** Implement the functions above.
- [ ] **Step 4:** `cargo test apps::` → PASS. Also an `#[ignore]` test `live_scan` that scans `app_dirs()` and asserts > 50 apps and that `firefox.desktop` is present; run it once by hand.
- [ ] **Step 5:** Commit `feat: desktop entry index`.

### Task 3: Command index and actions

**Files:** Create `src/commands.rs`, `src/actions.rs`.

**Interfaces:**
- Produces:
  ```rust
  // commands.rs
  pub fn path_dirs(path: &str, home: &Path) -> Vec<PathBuf>   // PATH order, de-duplicated, ~/.local/bin first if absent
  pub fn scan_dir(dir: &Path) -> Vec<String>                  // regular files/symlinks with any x bit, sorted
  #[derive(Default)] pub struct Commands { /* (dir, names) in PATH order */ }
  impl Commands {
      pub fn set_dir(&mut self, dir: PathBuf, names: Vec<String>)  // replace one dir's list, keep PATH order
      pub fn prefix(&self, q: &str, limit: usize) -> Vec<String>    // unique names starting with q (case-sensitive), shortest first then alphabetical
      pub fn contains(&self, name: &str) -> bool
  }
  // actions.rs
  pub fn web_url(query: &str) -> String                        // "https://duckduckgo.com/?q=" + percent-encoding of all but A-Z a-z 0-9 - _ . ~
  pub fn spawn_shell(cmdline: &str, cwd: Option<&Path>)        // setsid sh -c <cmdline>, null stdio, PATH fixed per Global Constraints; logs spawn errors
  pub fn spawn_argv(argv: &[String])                           // same, no shell (used for firefox)
  pub fn focus_cmd(con_id: i64, hidden: bool) -> String        // hidden → "[con_id=N] scratchpad show"; else "[con_id=N] focus"
  ```
- `focus_cmd` never sends `scratchpad show` to a shown scratchpad window (that would hide it).

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[test] fn local_bin_prepended()   // path_dirs("/usr/bin:/bin:/usr/bin", "/h") == ["/h/.local/bin", "/usr/bin", "/bin"]
  #[test] fn scan_only_executables() // tempdir: "a" 0755, "b" 0644, subdir "c" → ["a"]
  #[test] fn prefix_match_only()     // names ["firefox","fire","xfire"]: prefix("fire",5) == ["fire","firefox"]; prefix("fox",5) == []
  #[test] fn earlier_dir_dedupes()   // same name in two dirs → listed once
  #[test] fn web_url_encodes()       // web_url("!w a&b \"c\" ;") == "https://duckduckgo.com/?q=%21w%20a%26b%20%22c%22%20%3B"
  #[test] fn web_url_unicode()       // web_url("café") == "https://duckduckgo.com/?q=caf%C3%A9"
  #[test] fn focus_cmds()            // focus_cmd(7,true) == "[con_id=7] scratchpad show"; focus_cmd(7,false) == "[con_id=7] focus"
  ```
- [ ] **Step 2:** `cargo test commands:: actions::` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test commands:: actions::` → PASS.
- [ ] **Step 5:** Commit `feat: $PATH command index and launch actions`.

### Task 4: History files

**Files:** Create `src/history.rs`.

**Interfaces:**
- Produces:
  ```rust
  #[derive(Default)] pub struct History { /* counts: HashMap<String,u32>, queries: VecDeque<String> */ }
  impl History {
      pub fn load(dir: &Path) -> History                 // missing/malformed lines skipped
      pub fn count(&self, key: &str) -> u32
      pub fn bump(&mut self, key: &str)
      pub fn push_query(&mut self, q: &str)              // trimmed; empty ignored; moves an existing copy to front; keeps 100
      pub fn queries(&self) -> Vec<String>               // most recent first
      pub fn save(&self, dir: &Path) -> io::Result<()>   // history.tsv ("<count>\t<key>") and queries.txt, each temp + rename; creates dir
  }
  pub fn state_dir() -> PathBuf                          // $XDG_STATE_HOME/woodhouse or ~/.local/state/woodhouse
  ```
- Saving happens off the event-loop thread (Task 9 sends a clone to a short-lived thread or a writer thread).

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[test] fn roundtrip()           // bump x2 "app:a.desktop", push_query "fire" → save → load → count 2, queries ["fire"]
  #[test] fn malformed_skipped()   // history.tsv "3\tapp:a\nnonsense\n\tx\n" → count("app:a") == 3, nothing else
  #[test] fn queries_dedupe_cap()  // push 105 distinct then re-push #50 → len 100, first == #50
  #[test] fn save_is_atomic()      // after save, no *.tmp left in dir
  ```
- [ ] **Step 2:** `cargo test history::` → FAIL. **Step 3:** implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat: usage and query history`.

### Task 5: Windows, MRU and app ↔ window mapping

**Files:** Create `src/windows.rs`. Test fixture: `tests/fixtures/tree.json` — capture once from the **headless** sway with a few windows (two workspaces, one hidden and one shown scratchpad window, one floating), scrubbed of nothing private (headless has only test windows).

**Interfaces:**
- Produces:
  ```rust
  #[derive(Clone, Debug, PartialEq)]
  pub struct Win { pub con_id: i64, pub app_id: String /* app_id, else window_properties.class */, pub title: String,
                   pub workspace: Option<String> /* None = hidden in scratchpad */, pub ft_ident: Option<String>,
                   pub size: (u32, u32) /* rect w,h */ }
  #[derive(Clone, Debug, Default, PartialEq)]
  pub struct Snapshot { pub wins: Vec<Win>, pub focused: Option<i64>, pub focused_output: Option<String>, pub seed_order: Vec<i64> }
  pub fn snapshot(tree: &serde_json::Value) -> Snapshot  // seed_order: walk `focus` arrays depth-first (root → outputs → workspaces → cons)
  #[derive(Default)] pub struct Mru { /* order: Vec<i64>, hidden: HashSet<i64> */ }
  impl Mru {
      pub fn update(&mut self, s: &Snapshot)   // see rules
      pub fn order(&self) -> &[i64]
  }
  pub fn app_for_window(w: &Win, apps: &[App]) -> Option<usize>
  pub fn best_window(app: usize, apps: &[App], wins: &[Win], mru: &Mru) -> Option<i64>   // first in MRU order mapping to `app`
  ```
- `Mru::update` rules, in order: drop ids not in `s.wins`; on the first call, start from `s.seed_order`; append unseen windows at the end; windows newly hidden since the last update move to the end; `s.focused` moves to the front (so a hidden window brought back and focused rejoins at the front).
- `app_for_window` matches, case-insensitively: `app_id + ".desktop" == App.id`; else `App.wm_class == app_id`; else `app_id == "steam_app_" + steam_game(App.exec)`.

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[test] fn snapshot_from_fixture()       // counts, a hidden window has workspace None, shown scratchpad has Some(ws), ft_ident present, focused set
  #[test] fn xwayland_uses_class()         // node with app_id null and window_properties.class "Steam" → app_id "Steam"
  #[test] fn focus_moves_to_front()        // order [A,B,C], focus C → [C,A,B]
  #[test] fn minimized_goes_last()         // order [B,A,C] (B focused); B hidden + A focused → [A,C,B]; order()[1] != B
  #[test] fn unhidden_focus_rejoins_front()// then B shown and focused → [B,A,C]
  #[test] fn closed_dropped_new_appended() // C closes, D appears unfocused → [.., D] without C
  #[test] fn maps_by_id_class_and_steam()  // "firefox"→firefox.desktop; "Steam" class with wm_class "steam"; "steam_app_1062090" → exec "steam steam://rungameid/1062090"
  #[test] fn best_window_is_most_recent()  // two firefox windows, MRU order picks the earlier one
  ```
- [ ] **Step 2:** `cargo test windows::` → FAIL. **Step 3:** implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat: window list, most-recent order and app mapping`.

### Task 6: Matcher and result rows

**Files:** Create `src/matcher.rs`, `src/results.rs`.

**Interfaces:**
- Consumes: `apps::App` (Task 2), `commands::Commands` (Task 3), `windows::Win` (Task 5); usage comes in as a closure (`|k| history.count(k)` from Task 4) so results stay independent of the file format.
- Produces:
  ```rust
  // matcher.rs
  pub struct Match { pub score: i32, pub positions: Vec<usize> }   // char indices into text
  pub fn score(query: &str, text: &str) -> Option<Match>          // case-insensitive subsequence; None if not a subsequence or query empty
  // results.rs
  #[derive(Debug, PartialEq)]
  pub enum Row { App { idx: usize, running: bool, hl: Vec<usize> }, Window { con_id: i64, hl: Vec<usize> },
                 Command(String), Run(String), Web(String) }
  pub struct Inputs<'a> { pub apps: &'a [App], pub running: &'a HashSet<String> /* app ids */, pub windows: &'a [Win],
                          pub commands: &'a Commands, pub usage: &'a dyn Fn(&str) -> u32 }
  pub fn build(query: &str, inp: &Inputs) -> Vec<Row>
  pub const MAX_COMMANDS: usize = 5;
  ```
- Scoring weights are the builder's; required properties are in the tests. App match fields: `name` (highlighted), then `generic`, `keywords`, exec basename at a lower weight (no highlight). Usage keys: `app:<id>`, `cmd:<name>`.
- `build("")`: every app, ordered by usage desc then name; nothing else. `build(q)`: matching apps, then windows whose title matches, then up to `MAX_COMMANDS` prefix commands, then `Run(q)` if q's first word `commands.contains` and q has more words, then `Web(q)` last.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // matcher
  #[test] fn subsequence_required()     // score("ffx","Firefox").is_some(); score("xff","Firefox").is_none()
  #[test] fn prefix_beats_scattered()   // score("fi","Firefox") > score("fi","Profile Editor")
  #[test] fn word_start_beats_middle()  // score("t","Thunar") > score("t","Steam")
  #[test] fn unicode_positions()        // score("ün","Café — Ünïcode").unwrap().positions == vec![7, 8]
  // results
  #[test] fn web_only_when_nothing_matches()  // build("qqzzyx", ..) == vec![Row::Web("qqzzyx".into())]
  #[test] fn section_order()                  // a query matching an app, a window title and a command → App.., Window.., Command.., Web last
  #[test] fn run_row_for_command_with_args()  // commands has "ls": build("ls -la") contains Row::Run("ls -la") before Web
  #[test] fn commands_capped()                // 20 commands prefixed "g" → exactly MAX_COMMANDS Command rows
  #[test] fn empty_query_lists_apps_by_usage()// usage app:b=3 → [b, a, c] with no Web/Window rows
  #[test] fn usage_breaks_ties()              // two apps with equal match score, higher usage first
  #[test] fn running_flag()                   // running contains "firefox.desktop" → Row::App{running: true,..}
  ```
- [ ] **Step 2:** `cargo test matcher:: results::` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test matcher:: results::` → PASS.
- [ ] **Step 5:** Commit `feat: fuzzy matcher and merged result rows`.

### Task 7: Background workers — sway events and index watching

**Files:** Create `src/sway/worker.rs`, `src/watch.rs`; add `Msg::{Sway, SwayGone, Apps, CommandsDir}`.

**Interfaces:**
- Consumes: `sway::ipc::Conn`, `windows::snapshot`, `apps::{scan, app_dirs}`, `commands::scan_dir`.
- Produces:
  ```rust
  // sway/worker.rs
  pub fn spawn(tx: calloop::channel::Sender<Msg>)        // subscribe ["window","workspace"]; send Msg::Sway(snapshot(get_tree)) at start and after every event; on EOF/error send Msg::SwayGone and end
  // watch.rs
  pub fn spawn(app_dirs: Vec<PathBuf>, path_dirs: Vec<PathBuf>, tx: calloop::channel::Sender<Msg>) -> mpsc::Sender<()>
  ```
- `watch::spawn`: at start sends `Msg::Apps(scan(app_dirs))` and one `Msg::CommandsDir` per path dir. One inotify fd (`libc::inotify_init1(IN_CLOEXEC)`), `inotify_add_watch` per existing dir with `IN_CREATE|IN_DELETE|IN_MOVED_TO|IN_MOVED_FROM|IN_CLOSE_WRITE|IN_ATTRIB`, recursive for app dirs. Blocking `poll` on the fd plus a ~500 ms debounce after the first event; then rescan **only** affected dirs (any app dir → all apps; a path dir → that dir). The returned `Sender<()>` is poked by the daemon on every show: the thread retries `inotify_add_watch` on dirs that were missing (wake it by also polling a pipe/eventfd, or check on the next inotify wake — builder's choice, but a poke must take effect within 1 s without busy-waiting).

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[test] fn worker_sends_snapshot_then_gone()  // fake sway socket (pattern: statusbar ipc.rs `serve` test) answers SUBSCRIBE and GET_TREE, emits one window event, closes → [Sway, Sway, SwayGone] via test_util::drain
  #[test] fn new_executable_reported()          // tempdir as a path dir; after spawn, create 0755 file "newcmd" → a CommandsDir(dir, names) containing "newcmd" within 2 s
  #[test] fn new_desktop_file_reported()        // tempdir app dir; write x.desktop → Msg::Apps containing id "x.desktop" within 2 s
  #[test] fn burst_is_debounced()               // create 50 files quickly → exactly one CommandsDir for that dir after the initial one
  #[test] fn missing_dir_picked_up_after_poke() // path dir absent at spawn; create it + file; poke → CommandsDir within 2 s
  ```
- [ ] **Step 2:** `cargo test sway::worker:: watch::` → FAIL. **Step 3:** implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat: sway event worker and inotify index refresh`.

### Task 8: Control socket and client

**Files:** Create `src/ctl.rs`; wire `apps`/`windows` in `main.rs`; add `Msg::Ctl`.

**Interfaces:**
- Produces:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq)] pub enum Cmd { Apps, Windows, WindowsPrev }
  pub fn parse(line: &str) -> Option<Cmd>      // "apps" | "windows" | "windows-prev"
  pub fn line(cmd: Cmd) -> &'static str
  pub fn socket_path() -> PathBuf              // $XDG_RUNTIME_DIR/woodhouse.sock
  pub fn send(path: &Path, cmd: Cmd) -> io::Result<()>   // connect + write line; if connect fails: `systemctl --user start woodhouse`, retry every 50 ms for 2 s
  pub fn listen(path: &Path, tx: calloop::channel::Sender<Msg>) -> io::Result<()>  // remove stale socket file, bind, accept thread: each connection's lines → Msg::Ctl
  ```
- Client mode must not touch Wayland, GL, or the lock. Unknown lines are logged and ignored.

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[test] fn parse_roundtrip()          // for each Cmd: parse(line(c)) == Some(c); parse("bogus") == None
  #[test] fn listen_delivers()          // listen on tempdir socket; send(Windows) → Msg::Ctl(Windows)
  #[test] fn stale_socket_replaced()    // a leftover socket file at the path doesn't stop listen
  ```
- [ ] **Step 2:** FAIL. **Step 3:** implement (the `systemctl` fallback is not unit-tested; keep it in a small fn). **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat: control socket and woodhouse apps/windows client`.

### Task 9: Launcher, switcher and daemon state

**Files:** Create `src/launcher.rs`, `src/switcher.rs`; fill `src/daemon.rs`.

**Interfaces:**
- Consumes: everything from Tasks 2–8.
- Produces:
  ```rust
  // launcher.rs
  pub enum Key { Up, Down, Enter, ShiftEnter, CtrlEnter, Esc }        // Tab/Shift+Tab and Ctrl+N/P map to Down/Up in ui
  pub enum Mode { Search, History }
  pub enum Outcome { None, Close, Activate { row: usize, new_instance: bool }, RunTyped(String), FillQuery(String) }
  pub struct Launcher { pub query: String, pub sel: usize, pub mode: Mode }
  impl Launcher {
      pub fn edited(&mut self)                                       // query changed: sel = 0, mode = Search
      pub fn key(&mut self, k: Key, rows: usize, history: &[String]) -> Outcome
  }
  // switcher.rs
  pub enum Out { Stay, Switch(i64), Cancel }
  pub struct Switcher { pub order: Vec<i64>, pub sel: usize }
  impl Switcher {
      pub fn open(order: Vec<i64>) -> Switcher                       // sel = 1 if len > 1 else 0
      pub fn step(&mut self, forward: bool)                          // wraps
      pub fn refresh(&mut self, order: Vec<i64>)                     // keep the selected con if still present, else clamp
      pub fn alt(&mut self, down: bool) -> Out                       // !down → Switch(order[sel]) or Cancel when empty
      pub fn key(&mut self, k: launcher::Key) -> Out                 // Up/Down step, Enter → Switch, Esc → Cancel
  }
  // daemon.rs
  pub enum View { Hidden, Launcher, Switcher }
  pub enum Effect { Show(View), Hide, Sway(String), Shell(String, Option<PathBuf>), Argv(Vec<String>) }
  pub struct Daemon { /* apps, commands, history, snapshot, mru, launcher, switcher, view, rows, icons-requested set */ }
  impl Daemon {
      pub fn new(history: History) -> Daemon
      pub fn on_msg(&mut self, m: Msg) -> Vec<Effect>
      pub fn on_alt(&mut self, down: bool) -> Vec<Effect>
      pub fn on_key(&mut self, k: launcher::Key) -> Vec<Effect>
      pub fn on_query_edited(&mut self)                               // rebuilds rows via results::build
      pub fn rows(&self) -> &[Row]
  }
  ```
- Launcher keys: Up/Down move within `rows` (clamped). With `query` empty, `sel == 0` and mode Search, **Up** enters History (`sel = 0` in the history list); in History Up/Down move, Enter → `FillQuery(q)` (and mode Search), Esc → back to Search with empty query. In Search: Enter → `Activate{row: sel, new_instance: false}`, ShiftEnter → `new_instance: true`, CtrlEnter → `RunTyped(query)` if non-empty, Esc → clear query (returns `None`) or `Close` when already empty.
- Daemon routing: `Ctl(Apps)` toggles the launcher (Hidden/Switcher → `Show(Launcher)` with a fresh `Launcher`; Launcher → `Hide`). `Ctl(Windows|WindowsPrev)`: Hidden/Launcher → `Show(Switcher)` with `Switcher::open(mru.order())` (and for `WindowsPrev` one step back); Switcher → `step`. `Sway(s)` → `mru.update`, `switcher.refresh`; `SwayGone` → caller exits 0. Activation of `Row::App`: `best_window` exists and not `new_instance` → `Sway(focus_cmd)`; else `Shell(command_line, path)`; `Row::Window` → `Sway(focus_cmd)`; `Command(n)` → `Shell(n)`; `Run(q)`/`RunTyped(q)` → `Shell(q)`; `Web(q)` → `Argv(["firefox", web_url(q)])`. Every activation also bumps usage (`app:<id>` or `cmd:<first word>`), pushes a non-empty query to history, saves history off-thread, and ends with `Hide`.

- [ ] **Step 1: Write the failing tests**
  ```rust
  // launcher
  #[test] fn esc_clears_then_closes()
  #[test] fn up_on_empty_opens_history()      // query "", Up → mode History; Enter → FillQuery(history[0])
  #[test] fn up_with_text_moves_selection()   // query "f", sel 2, Up → sel 1, mode Search
  #[test] fn shift_enter_new_instance()
  #[test] fn ctrl_enter_runs_typed()          // query "ls -la" → RunTyped("ls -la"); empty query → None
  // switcher
  #[test] fn opens_on_second()                // open([A,B,C]).sel == 1; open([A]).sel == 0
  #[test] fn quick_tap_switches_to_previous() // open([A,B]).alt(false) == Switch(B)
  #[test] fn steps_wrap()                     // [A,B,C] step×2 → sel 0
  #[test] fn selected_window_closes()         // sel on C, refresh([A,B]) → sel 1; alt(false) == Switch(B)   (Review Focus 3)
  #[test] fn empty_cancels()                  // open([]).alt(false) == Cancel
  // daemon
  #[test] fn apps_toggles()                   // Ctl(Apps) → [Show(Launcher)]; again → [Hide]
  #[test] fn repeated_alt_tab_before_focus()  // Ctl(Windows)×3 with MRU [A,B,C,D] then on_alt(false) → Sway("[con_id=D] focus")   (Review Focus 4)
  #[test] fn running_app_focuses()            // firefox running hidden in scratchpad → Activate → Sway("[con_id=N] scratchpad show"), Hide
  #[test] fn shift_enter_launches_anyway()    // same → Shell("firefox", None)
  #[test] fn web_row_opens_firefox()          // query "rust egui" with no matches → Argv(["firefox", "https://duckduckgo.com/?q=rust%20egui"])
  #[test] fn activation_bumps_usage()
  ```
- [ ] **Step 2:** `cargo test launcher:: switcher:: daemon::` → FAIL. **Step 3:** implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `feat: launcher and switcher state machines`.

### Task 10: Wayland overlay, keyboard, output probe and UI (no thumbnails yet)

**Files:** Create `src/wl/{mod.rs, gl.rs, dmabuf.rs, input.rs, keyboard.rs}`, `src/ui.rs`, `examples/keys.rs`; finish `main.rs` `daemon`.

**Interfaces:**
- Consumes: `Daemon` (Task 9), `ctl::listen`, `sway::worker::spawn`, `watch::spawn`, `icons::spawn_loader`, `Commander`, `actions::spawn_*`.
- Produces:
  ```rust
  // wl/mod.rs
  pub fn run(daemon: Daemon, updates: calloop::channel::Channel<Msg>, watch_poke: mpsc::Sender<()>, icon_req: mpsc::Sender<String>) -> Result<(), String>   // Ok on compositor or sway gone
  // wl/gl.rs
  impl Gl { pub fn new(conn: &Connection) -> Result<Gl, String>               // EGL display + context, made current surfaceless (EGL_KHR_surfaceless_context)
            pub fn open(&mut self, s: &WlSurface, w: i32, h: i32) -> Result<(), String>
            pub fn resize(&self, w: i32, h: i32)
            pub fn paint(&mut self, size_px: [u32; 2], ppp: f32, prims: &[egui::ClippedPrimitive], tex: &mut egui::TexturesDelta) -> Result<(), String>
            pub fn close(&mut self) }                                         // destroys the window target, context stays
  // wl/keyboard.rs
  pub fn to_egui(ev: &KeyEvent, mods: Modifiers, pressed: bool) -> Vec<egui::Event>   // keysym → egui::Key, utf8 → Event::Text (not when ctrl/alt held)
  // ui.rs
  pub fn launcher(ctx: &egui::Context, d: &mut Daemon, icons: &HashMap<String, TextureHandle>, thumb: Option<&TextureHandle>) -> Vec<Effect>
  pub fn switcher(ctx: &egui::Context, d: &mut Daemon, icons: &HashMap<String, TextureHandle>, thumbs: &HashMap<i64, TextureHandle>) -> Vec<Effect>
  ```
- Start from the statusbar's `wl/mod.rs` loop (calloop, `WaylandSource`, paced redraw, `log_streak`, exit-0-on-disconnect). Differences:
  - No surface at start. `Effect::Show(view)` → pick the output: one output → it; more → map a transparent, input-accepting `Layer::Overlay` probe (anchored all edges, `KeyboardInteractivity::None`) per output, take the one that gets `wl_pointer.enter`, destroy the rest; no enter within 100 ms → the `wl_output` whose name equals `snapshot.focused_output`. Then create the visible surface on it: `Layer::Overlay`, anchors all edges, `exclusive_zone -1`, `KeyboardInteractivity::Exclusive`, namespace `woodhouse`. `Effect::Hide` → destroy the surface and the GL window target; poke the watcher on show.
  - Keyboard via sctk `SeatHandler`/`KeyboardHandler` (xkbcommon): key events → `keyboard::to_egui`; `update_modifiers` → `daemon.on_alt(mods.alt)` when the view is Switcher. Key repeat via sctk's repeat (calloop) so held arrows repeat.
  - Launcher keys are consumed in `ui::launcher` with `ctx.input_mut(|i| i.consume_key(..))` **before** the `TextEdit` (single-line, auto-focused, `query` bound) so arrows/Enter/Esc reach `Launcher::key`; a changed `query` calls `on_query_edited`.
  - Drawing: scrim `#11111b` at ~40 % alpha over the whole surface (a click on it → `Hide`); the card centered (~1040 × (input + 12 rows) px: 600 list + ~420 preview pane); rows with 24 px icons, highlight per `hl`, "running" tag, workspace/"scratchpad" on window rows, `$` glyph for commands, web glyph for Web; preview pane shows the big icon and `comment`/`generic` (thumbnail comes in Task 11). Switcher: centered tiles (icon 96 px for now) with title; wraps past 80 % of output width; selected tile 2 px accent border.
  - Icons: request `App.icon` (or the window's app icon via `app_for_window`, else its `app_id`) once each; textures made from `Msg::Icon` images in the draw closure, as the statusbar does.
  - `Effect::Sway` → `Commander::run`; `Shell`/`Argv` → `actions`.
- `examples/keys.rs`: a `zwp_virtual_keyboard_v1` client for the headless sway (dev-deps: `wayland-protocols-misc`, `xkbcommon`, keymap from `Keymap::new_from_names` "us"): `keys type "text"`, `keys press alt`, `keys tap Tab`, `keys release alt`, `keys tap Escape`.

- [ ] **Step 1:** Unit tests for `keyboard::to_egui`: `Return`→`Key::Enter`, `Up`→`ArrowUp`, `a`→`Text("a")`, `a` with ctrl → no Text, `Escape`→`Key::Escape`. Run → FAIL, implement, → PASS.
- [ ] **Step 2: Risk check on headless sway before building the rest** (record results in the commit message):
  1. `scripts/headless start` (from `~/widgets/statusbar`), `eval "$(… env)"`, `swaymsg create_output`; move the virtual pointer to output 2 (`examples/click.rs` moves before clicking — add a `move X Y` mode if needed); `woodhouse apps` → the card is on output 2 (`grim` both outputs). If no `wl_pointer.enter` arrives, the focused-output fallback must still show it, and report to Matt.
  2. Add `bindsym Mod1+Tab exec woodhouse windows` to the headless config; with two test windows (e.g. `foot`), `keys press alt; keys tap Tab; keys tap Tab; keys release alt` → the switcher opened, stepped (sway's binding fires while the overlay holds the keyboard), and focus changed (`swaymsg -t get_tree`). If the binding does not fire under exclusive keyboard, handle Tab/Shift+Tab inside the switcher instead (same `step`) and report it.
- [ ] **Step 3:** `cargo build --release`; on headless: `woodhouse daemon &`, `woodhouse apps` → first frame logged; log the time from socket line to first frame; must be under 50 ms (no rofi-like delay). `keys type "fire"` + `grim` → Firefox row selected; `keys tap Escape` twice → hidden; `top -b -n 3 -p $(pgrep -f 'woodhouse daemon')` → 0.0 % while hidden.
- [ ] **Step 4:** `cargo test && cargo clippy --all-targets` clean.
- [ ] **Step 5:** Commit `feat: overlay launcher and switcher on layer shell`.

### Task 11: Thumbnails — shared capture buffers, cache, live views

**Files:** Create `src/thumbs.rs`; adapt `src/wl/capture.rs` from the statusbar; extend `src/wl/gl.rs`, `src/wl/mod.rs`, `src/ui.rs`.

**Interfaces:**
- Produces:
  ```rust
  // thumbs.rs (pure)
  pub const PREVIEW_W: u32 = 420;
  pub const ONESHOT_GAP: Duration = Duration::from_secs(2);
  pub fn fit(w: u32, h: u32) -> (u32, u32)                    // ≤ PREVIEW_W wide and ≤ ¼ of w and h, aspect kept, never enlarged, ≥ 1
  #[derive(Default)] pub struct Sched { /* oneshot queue, last capture times, live rotation */ }
  impl Sched {
      pub fn seed(&mut self, cons: &[i64])                      // queue every window once (daemon start)
      pub fn focus_lost(&mut self, con: i64, now: Instant)      // queue unless captured within ONESHOT_GAP
      pub fn captured(&mut self, con: i64, now: Instant)
      pub fn next_oneshot(&mut self) -> Option<i64>
      pub fn next_live(&mut self, visible: &[i64], selected: Option<i64>) -> Option<i64>   // round robin, selected first in each cycle
      pub fn forget(&mut self, con: i64)
  }
  // wl/capture.rs
  pub struct Pool { /* full-size capture buffers keyed by (w, h, fourcc, modifier) or shm (w, h, format) */ }
  pub struct Capture { pub con_id: i64, /* session state as in statusbar */ }
  impl Capture { pub fn start(ft_ident: &str, con_id: i64, g: &Globals, qh: &QueueHandle<App>) -> Capture
                 pub fn request(&mut self, pool: &mut Pool, gl: &mut Gl) -> bool        // attach a pool buffer of the session's size, request one frame
                 pub fn poll(&mut self, now: Instant, pool: &mut Pool, gl: &mut Gl) -> CaptureState }   // Frame(ColorImage at fit size) | Pending | Failed | TimedOut
  impl Pool { pub fn clear(&mut self, gl: &mut Gl) }                                    // frees every buffer
  // wl/gl.rs
  impl Gl { pub fn shrink(&mut self, buf: &CaptureBuf, to: (u32, u32)) -> Result<ColorImage, String> }   // fence wait, GPU halving/mip to `to`, glReadPixels
  ```
- Keep from the statusbar unchanged: session/frame event handling, `stopped` → reopen, 1 s timeout, modifier choice (`pick_modifier`, never the DCC modifier past 2560 px), fence wait, shm fallback with CPU `downscale` (target now `fit`). Change: a capture no longer owns its buffer — it borrows one from `Pool` for the frame in flight and returns it on `ready`/`failed`; every result is a `ColorImage` at `fit(window size)` (read back on the GPU path), so the cache, the live views and the hidden one-shots share one path.
- Daemon side (`wl/mod.rs` owns the `Pool`, the live `Capture`s and `HashMap<i64, ColorImage>` cache; `Daemon` owns `Sched`):
  - Hidden: process `next_oneshot` one at a time — start session, one frame, store in cache, stop session, and `Pool::clear` once the queue is empty. `Msg::Sway` where `focused` changed from X → `focus_lost(X)`; window gone → `forget` + cache remove. At startup `seed(all windows)`.
  - Shown: on `Show`, upload every cached image as a texture (first frame draws them); open sessions for the visible windows (launcher: the selected row's window — `Row::Window` or a running `Row::App` via `best_window`; switcher: every tile); request frames one at a time via `next_live`, each new image replaces the cache entry and its texture (`TextureHandle::set`). On `Hide`: stop sessions, drop textures, `Pool::clear`.
  - `ui::launcher` shows the selected window's thumbnail in the preview pane (title + workspace under it); falls back to the big icon. `ui::switcher` draws each tile's thumbnail fitted to ~320 px wide, else the big icon.
- Pool size: one buffer per distinct size in flight; grow to two only if Step 4 shows choppy tiles (Matt's call in the spec).

- [ ] **Step 1: Write the failing tests**
  ```rust
  #[test] fn fit_caps_width_and_quarter()  // fit(5120,1440) == (420,118); fit(1000,800) == (250,200); fit(300,200) == (75,50); fit(0,0) == (1,1)
  #[test] fn oneshot_rate_limited()        // focus_lost(1,t) → next_oneshot == Some(1); captured(1,t); focus_lost(1,t+1s) → None; focus_lost(1,t+3s) → Some(1)
  #[test] fn seed_queues_all_once()        // seed([1,2,1]) → 1, 2, None
  #[test] fn live_round_robin_selected_first() // visible [1,2,3], selected 2 → 2,1,3,2,1,3
  #[test] fn forget_drops_queued()         // seed([1,2]); forget(1) → 2, None
  ```
  Keep the statusbar's capture tests (`pick_modifier`, `downscale`, `to_rgba`, pacing, timeout), adapted to `fit`.
- [ ] **Step 2:** `cargo test thumbs:: wl::capture::` → FAIL. **Step 3:** implement. **Step 4:** PASS.
- [ ] **Step 5: Headless checks** (record in commit): (a) daemon started with a `foot` window hidden in the scratchpad → after start, `woodhouse windows` first frame shows its thumbnail (cache), not the icon; (b) while hidden, once the one-shots finish, `drm-memory-vram`/`drm-memory-gtt` in `/proc/$(pgrep -f 'woodhouse daemon')/fdinfo/*` are back to their pre-capture values, and `top` reads 0.0 %; (c) a 5120-wide window captures via dma-buf (log line names the modifier, not DCC); (d) the surfaceless context path is used while hidden (log once which path: GPU or shm fallback); (e) switcher with 6 windows: every tile updates (`grim` twice 1 s apart differ for a window running `foot -e top`).
- [ ] **Step 6:** `cargo clippy --all-targets` clean; commit `feat: thumbnail cache and live previews with shared capture buffers`.

### Task 12: Install, systemd, wiring and docs

**Files:**
- Create: `systemd/woodhouse.service`, `README.md` (what it is, keys, install, test on headless).
- Modify (Matt may have uncommitted edits — re-read, change only these lines, never stash/checkout; don't commit dotfiles unless he asks): `~/.dotfiles/config/systemd/user/woodhouse.service` (copy of the unit), `~/.dotfiles/config/sway/config`, `~/.dotfiles/docs/linux-desktop/README.md`.
- Modify: `~/widgets/statusbar/src/actions.rs` (Apps button and its test) — separate commit in that repo.

- [ ] **Step 1:** Unit file exactly as in the spec (`ExecStart=%h/.local/bin/woodhouse daemon`, `Restart=on-failure`, `RestartSec=2`, no `[Install]`). Symlink `~/.config/systemd/user/woodhouse.service` → the dotfiles copy (single file, as weatherd); `systemctl --user daemon-reload`.
- [ ] **Step 2:** sway config: after `include /etc/sway/config.d/*` add `exec systemctl --user start woodhouse`; `set $menu /home/matt/.local/bin/woodhouse apps`; `bindsym Mod1+Tab exec /home/matt/.local/bin/woodhouse windows`; `bindsym Mod1+Shift+Tab exec /home/matt/.local/bin/woodhouse windows --prev` (keep any workaround Task 10 Step 2 required). Validate: `sway -C -c ~/.dotfiles/config/sway/config` → no errors.
- [ ] **Step 3:** statusbar `actions.rs`: `apps()` → `exec(&["/home/matt/.local/bin/woodhouse", "apps"])`, update its test; `cargo test` there; commit `feat: Apps button opens Woodhouse` in the statusbar repo.
- [ ] **Step 4:** `cargo install --path . --root ~/.local` (woodhouse; statusbar too). Docs README: hotkeys table (Super+Space/Super+D → Woodhouse; Alt+Tab / Alt+Shift+Tab → switcher), a Woodhouse section (rows, keys, running-app focus, history on Up, thumbnails, `journalctl --user -u woodhouse`), rofi section narrowed to power menu + labwc.
- [ ] **Step 5: Ask Matt** before `swaymsg reload`, starting the service on the live session, or restarting the statusbar. After he agrees: `systemctl --user start woodhouse`, `systemctl --user status woodhouse` active; `pkill -9 -f 'woodhouse daemon'` → systemd restarts it within 3 s.
- [ ] **Step 6:** Commit `docs: README and systemd unit` in woodhouse. Hand Matt the checklist: card centered and sized right; icons match the bar; typing feels instant; Firefox row shows its live thumbnail; Alt+Tab quick tap goes to the previous window; minimized window sits last; hold-Alt stepping and release; thumbnails look live, not choppy; Shift+Enter opens a second instance; Up on empty shows past searches; `!w` web search; a newly installed app appears without restart.

---

## Self-review notes

- Spec coverage: apps/run/web/merged list (2, 3, 6, 9), running-app focus + scratchpad (3, 5, 9), Shift+Enter (9), window rows (6), history on Up (4, 9), usage ranking (4, 6), switcher MRU + minimize-last + hold/release + Alt+Shift+Tab (5, 9, 10, 12), thumbnails + shared buffers + cache + one-shots (11), cursor output (10), overlay/scrim/Esc (10), systemd + exits 0 on session end (7, 10, 12), inotify (7), statusbar Apps button and docs (12), no rofi import (Global Constraints).
- The three unverified items in the spec are checked first in the task that needs them (Task 10 Step 2; Task 11 Step 5d).
