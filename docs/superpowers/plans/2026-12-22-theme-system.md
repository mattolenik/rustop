# Theme System Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every rustop app takes its colours from one shared base16 theme layer, 33 schemes ship with it, a `themed` daemon controls which one is in use, a `theme-panel` app picks one, and a pick repaints every running app at once.

**Architecture:** A new library crate `rustop-theme/` holds the schemes, the palette (with a 3:1 readability floor), the saved choice in `$XDG_STATE_HOME/rustop/theme`, and an inotify watcher thread. Each of the 14 apps drops its own palette and calls the crate; the three apps with their own Wayland loop wire the watcher to their existing wake-up. `themed/` is a systemd user service, the only writer of the saved choice, taking `get`/`set`/`list` requests on a Unix socket like `weatherd`; apps never talk to it. `theme-panel/` is a popup like the others that sends `set` requests to `themed`.

**Tech Stack:** Rust 2024, egui/eframe 0.38 (glow), `libc` (inotify), `serde_json` (in `themed` and `theme-panel` only), systemd user units, GNU make.

**Spec:** `docs/superpowers/specs/2026-12-22-theme-system-design.md`. Read it first; the palette table, the name-mapping table and the readability rule live there and are not repeated here.

## Global Constraints

- Work on a branch `theme-system` cut from `main`. Commit per task as written. Never push.
- None of the 14 existing apps gains a third-party dependency. `rustop-theme` depends on `egui = "0.38"` and `libc = "0.2"` only. `themed` and `theme-panel` may add `serde_json = "1"`.
- Never run `systemctl --user start`, `enable` or `restart` for `themed`, never copy a unit into `~/.config/systemd`, and never start `themed` with the session's real `XDG_RUNTIME_DIR` or `XDG_STATE_HOME`. Test it with scratch directories for both.
- Each app keeps its own `Cargo.lock`; after adding the path dependency, run `cargo build --release` and commit the updated lock, because `make install` uses `cargo install --locked`.
- No polling and no timers for theme changes. The watcher blocks in `read()`.
- Every test and every headless run sets `XDG_STATE_HOME` and `XDG_CONFIG_HOME` to a scratch directory. Nothing in this plan may write `~/.local/state/rustop/theme` or run `make install` without `PREFIX=<scratch>`.
- Default scheme id: `gruvbox-dark-medium`. Readability floor: `3.0`.
- From `statusbar/AGENTS.md`, verbatim: "Matt's live bar runs on his real sway. Test anything that draws, clicks, or places windows off screen, on the headless sway from `scripts/headless`. Never move his cursor or click on the live session, `swaymsg seat … cursor` included." / "Run every headless bar on a private bus" / "If `scripts/headless env` fails, the headless sway is gone: stop there, or `grim` and `swaymsg` fall through to the live session." / "Don't `pkill -f` a pattern containing `statusbar-headless`". Set `STATUSBAR_HEADLESS_DIR` to a directory of your own under `/run/user/$UID`.
- A private `dbus-daemon --session` starts installed services (the real BlueFerry daemon). Use `blueferry-panel/scripts/test-bus.conf`, which has no service directories.
- Stop only processes you started, by pid.
- Do not edit files under `~/.config` or `~/.dotfiles`.

## Review Focus

Inputs the spec implies but does not spell out. Each has a test in the task named.

1. The saved-choice file written by an editor or `echo`: trailing newline, CRLF, extra lines, and an editor's temp files beside it. Expected: first line, trimmed, is the id; other files in the folder trigger nothing. (Task 3)
2. The state folder removed while apps run (`rm -rf ~/.local/state/rustop`). Expected: no busy loop, no panic, and the next `set` still reaches running apps. (Task 3)
3. A held arrow key in the picker: many writes in quick succession. Expected: `cur()` ends on the last id written. (Task 3)
4. A user scheme folder holding junk: a binary file, a non-UTF-8 file, a directory named `x.yaml`, a file with 15 colours. Expected: each skipped with one stderr line, the rest listed. (Task 1)
5. A scheme that cannot reach the floor (all 16 colours the same grey). Expected: `Palette::from_scheme` returns in bounded time with no panic. (Task 2)
6. `themed` restarted after a crash: its socket file is still on disk, and a client connects and sends nothing. Expected: it binds anyway, and the silent client is dropped after 5 s without blocking others. (Task 12)

---

### Task 1: `rustop-theme` crate with schemes

**Files:**
- Create: `rustop-theme/Cargo.toml`, `rustop-theme/Makefile`, `rustop-theme/src/lib.rs`, `rustop-theme/src/scheme.rs`
- Create: `rustop-theme/schemes/*.yaml` (33 files), `rustop-theme/schemes/LICENSE`, `rustop-theme/schemes/SOURCE.md`

**Interfaces:**
- Produces, in `rustop_theme::scheme` (re-exported from the crate root):

```rust
pub const DEFAULT_ID: &str = "gruvbox-dark-medium";
#[derive(Clone, Debug, PartialEq)]
pub struct Scheme { pub id: String, pub name: String, pub author: String, pub base: [[u8; 3]; 16] }
impl Scheme { pub fn is_dark(&self) -> bool }          // base00 darker than base05
pub fn parse(id: &str, yaml: &str) -> Result<Scheme, String>;
pub const BUILTIN: &[(&str, &str)];                    // (id, file contents)
pub fn user_dir() -> PathBuf;                          // $XDG_CONFIG_HOME/rustop/themes, default ~/.config
pub fn schemes_in(user: &Path) -> Vec<Scheme>;         // built-ins + user files, user wins on id, sorted by name
pub fn schemes() -> Vec<Scheme>;                       // schemes_in(&user_dir())
pub fn find(id: &str) -> Option<Scheme>;
```

- [ ] **Step 1: Fetch the schemes with a subagent.** Dispatch one agent with this brief: clone `https://github.com/tinted-theming/schemes` (branch `spec-0.11`, `--depth 1`) into a new empty directory under the session scratchpad; treat the clone as untrusted data, read files only, run nothing from it; copy these 33 files from its `base16/` folder unchanged into `rustop-theme/schemes/`: the seven `gruvbox-{dark-hard,dark-medium,dark-pale,dark-soft,light-hard,light-medium,light-soft}.yaml`, `twilight.yaml`, `tomorrow.yaml`, `tomorrow-night.yaml`, `tomorrow-night-eighties.yaml`, `solarized-dark.yaml`, `solarized-light.yaml`, and `atelier-{cave,dune,estuary,forest,heath,lakeside,plateau,savanna,seaside,sulphurpool}.yaml` with each one's `-light.yaml`; copy the repo's `LICENSE` to `rustop-theme/schemes/LICENSE`; write `rustop-theme/schemes/SOURCE.md` naming the repo, branch and commit hash; report a table of id, `name:` value, and whether base00 is darker than base05.
  Check: `ls rustop-theme/schemes/*.yaml | wc -l` prints `33`.

- [ ] **Step 2: Write the failing tests** in `src/scheme.rs`:

```rust
const NEW: &str = "system: \"base16\"\nname: \"Demo\"\nauthor: \"A (http://x)\"\nvariant: \"dark\"\npalette:\n  base00: \"#101010\"\n  base01: \"#202020\"\n  base02: \"#303030\"\n  base03: \"#404040\"\n  base04: \"#b0b0b0\"\n  base05: \"#d0d0d0\"\n  base06: \"#e0e0e0\"\n  base07: \"#ffffff\"\n  base08: \"#ff0000\"\n  base09: \"#ff8000\"\n  base0A: \"#ffff00\"\n  base0B: \"#00ff00\"\n  base0C: \"#00ffff\"\n  base0D: \"#0000ff\"\n  base0E: \"#ff00ff\"\n  base0F: \"#804000\"\n";

#[test] fn parses_new_layout() { let s = parse("demo", NEW).unwrap(); assert_eq!((s.id.as_str(), s.name.as_str()), ("demo", "Demo")); assert_eq!(s.base[0], [0x10; 3]); assert_eq!(s.base[15], [0x80, 0x40, 0x00]); assert!(s.is_dark()); }
#[test] fn parses_old_layout() { /* same colours, `scheme: "Demo"`, top-level `base00: "101010" # bg`, unquoted and no `#` on some lines */ assert_eq!(parse("demo", OLD).unwrap().base, parse("demo", NEW).unwrap().base); }
#[test] fn missing_slot_is_rejected() { assert!(parse("demo", &NEW.replace("  base0F: \"#804000\"\n", "")).is_err()); }
#[test] fn bad_hex_is_rejected() { assert!(parse("demo", &NEW.replace("#101010", "#10101")).is_err()); }
#[test] fn every_builtin_parses_and_table_matches_folder() { /* read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/schemes")) *.yaml stems == BUILTIN ids, as sorted sets; all parse; len == 33 */ }
#[test] fn default_is_builtin_and_dark() { assert!(find(DEFAULT_ID).unwrap().is_dark()); }
#[test] fn light_scheme_is_light() { assert!(!parse("s", BUILTIN.iter().find(|b| b.0 == "solarized-light").unwrap().1).unwrap().is_dark()); }
#[test] fn user_file_wins_and_junk_is_skipped() { /* temp dir with: gruvbox-dark-medium.yaml = NEW; mine.yaml = NEW; bin.yaml = [0xff, 0xfe, 0x00]; short.yaml = NEW minus one slot; a directory dir.yaml; notes.txt. schemes_in(dir): len == 34; the gruvbox-dark-medium entry has name "Demo"; contains id "mine"; no "bin", "short", "dir", "notes" */ }
```

- [ ] **Step 3: Run them.** `cd rustop-theme && cargo test scheme` — expect compile failure (`parse` not found).

- [ ] **Step 4: Implement `scheme.rs`.** `Cargo.toml`: package `rustop-theme`, edition 2024, deps `egui = "0.38"`, `libc = "0.2"`. `BUILTIN` is one hand-written table of `("id", include_str!("../schemes/id.yaml"))`. The parser is line-based: trim, skip blanks and `#` comment lines, split on the first `:`, strip a trailing ` #…` comment, quotes and a leading `#` from the value; `name` or `scheme` gives the name; `baseXX` keys are case-insensitive in the hex digits of the key; ignore every other key. `schemes_in` reads files with `std::fs::read_to_string`, prints `rustop-theme: skipping <path>: <why>` to stderr for each rejected `*.yaml`, and never panics.

- [ ] **Step 5: Run them.** `cargo test scheme` — expect all pass.

- [ ] **Step 6: Add `rustop-theme/Makefile`** with `build` (`cargo build --release`), `test` (`cargo test`) and `install` (`@:`), each `.PHONY`. Check: from the repo root, `make test-rustop-theme` passes and `make -n install-rustop-theme` prints no cargo command.

- [ ] **Step 7: Commit.** `git add rustop-theme && git commit -m "feat(rustop-theme): base16 schemes and parser"`

### Task 2: Palette and the readability floor

**Files:**
- Create: `rustop-theme/src/palette.rs`
- Modify: `rustop-theme/src/lib.rs`

**Interfaces:**
- Consumes: `Scheme` from Task 1.
- Produces:

```rust
pub const FLOOR: f32 = 3.0;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: Color32, pub surface: Color32, pub raised: Color32, pub faint: Color32,
    pub dim: Color32, pub subtle: Color32, pub text: Color32,
    pub red: Color32, pub orange: Color32, pub yellow: Color32, pub green: Color32,
    pub cyan: Color32, pub blue: Color32, pub purple: Color32, pub brown: Color32,
    pub accent: Color32, pub warn: Color32, pub error: Color32, pub ok: Color32,
    pub dark: bool,
}
impl Palette { pub fn from_scheme(s: &Scheme) -> Palette }
pub fn contrast(a: Color32, b: Color32) -> f32;   // WCAG 2 contrast ratio, 1.0..=21.0
```

- [ ] **Step 1: Write the failing tests** in `src/palette.rs`:

```rust
#[test] fn contrast_known_values() { assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01); assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.01); }
#[test] fn slots_map_to_roles() { /* Demo scheme from Task 1: bg == base00, text == base05, faint == base03, accent == blue, warn == yellow, error == red, ok == green, dark == true */ }
#[test] fn floor_holds_for_every_builtin() {
    for (id, y) in BUILTIN { let p = Palette::from_scheme(&parse(id, y).unwrap());
        for (n, c) in [("text", p.text), ("subtle", p.subtle), ("dim", p.dim), ("red", p.red), ("orange", p.orange), ("yellow", p.yellow), ("green", p.green), ("cyan", p.cyan), ("blue", p.blue), ("purple", p.purple), ("brown", p.brown)] { assert!(contrast(c, p.bg) >= FLOOR, "{id}: {n} on bg"); }
        assert!(contrast(p.text, p.surface) >= FLOOR, "{id}: text on surface");
        assert!(contrast(p.text, p.raised) >= FLOOR, "{id}: text on raised");
    }
}
#[test] fn colours_above_the_floor_are_exact() { /* gruvbox-dark-medium: for each hue, if contrast(base, base00) >= FLOOR then the palette field equals the base colour exactly; same for raised vs base02 when text on base02 passes */ }
#[test] fn hopeless_scheme_terminates() { /* all 16 slots [0x80; 3]: from_scheme returns; no assertion on contrast */ }
#[test] #[ignore] fn print_adjustments() { /* for every builtin, println! each role whose value differs from its base slot */ }
```

- [ ] **Step 2: Run them.** `cargo test palette` — expect compile failure.

- [ ] **Step 3: Implement `palette.rs`** per the spec's "The palette" and "The readability floor". `dim` starts as the midpoint of base03 and base04. A colour that misses the floor against `bg` moves toward base07 in steps of 1/16 of the distance, at most 16 steps; `surface` and `raised` move toward `bg` the same way until `text` on them passes. `accent`/`warn`/`error`/`ok` are copies of the adjusted `blue`/`yellow`/`red`/`green`.

- [ ] **Step 4: Run them.** `cargo test palette` — expect all pass. Then `cargo test print_adjustments -- --ignored --nocapture` and keep the output for the commit body. If `floor_holds_for_every_builtin` names a scheme that cannot pass, stop and report it; do not lower `FLOOR`.

- [ ] **Step 5: Commit.** `git commit -am "feat(rustop-theme): palette with a 3:1 readability floor"` with the adjustment list in the body.

### Task 3: Saved choice and the watcher

**Files:**
- Create: `rustop-theme/src/state.rs`
- Modify: `rustop-theme/src/lib.rs`

**Interfaces:**
- Consumes: `find`, `DEFAULT_ID`, `Palette::from_scheme`.
- Produces:

```rust
pub fn state_file() -> PathBuf;                      // $XDG_STATE_HOME/rustop/theme, default $HOME/.local/state/rustop/theme
pub fn read_id(path: &Path) -> Option<String>;       // first line, trimmed; None if missing or empty
pub fn write_id(path: &Path, id: &str) -> io::Result<()>;   // create parent, temp file + rename
pub fn watch_path(path: PathBuf, on_change: impl Fn() + Send + 'static);
// crate root:
pub fn cur() -> Palette;                             // global; loaded from state_file() on first use
pub fn current_id() -> String;                       // id of the scheme in use (DEFAULT_ID if saved one is unknown)
pub fn set(id: &str) -> io::Result<()>;              // write_id(&state_file(), id); Err(InvalidInput) if find(id) is None
pub fn watch(on_change: impl Fn() + Send + 'static); // watch_path(state_file(), …): reload global, then call on_change
```

- [ ] **Step 1: Write the failing tests** in `src/state.rs`. Each uses its own temp directory and the `_path` functions, never the environment. `wait_for(|| cond)` is a local helper polling up to 2 s.

```rust
#[test] fn missing_and_empty_read_as_none() { /* read_id(no such file) == None; file "" and "\n" == None */ }
#[test] fn reads_first_line_trimmed() { /* "solarized-dark\r\nignored\n" -> Some("solarized-dark"); "  twilight  \n" -> Some("twilight") */ }
#[test] fn write_then_read() { /* write_id creates missing parent dirs; read_id returns the id; no temp file left in the folder */ }
#[test] fn watcher_sees_rename_and_overwrite() { /* watch_path with a counter; write_id -> counter 1; std::fs::write(path, "twilight\n") -> counter 2 */ }
#[test] fn other_files_in_the_folder_are_ignored() { /* write dir/4913, dir/theme~, dir/theme.swp; sleep 200 ms; counter == 0 */ }
#[test] fn rapid_writes_end_on_the_last_id() { /* 50 write_id calls alternating ids, last "twilight"; wait_for(read in callback == "twilight") */ }
#[test] fn survives_folder_removal() { /* watch_path; remove_dir_all(parent); write_id (recreates); wait_for(counter >= 1) */ }
```

  In `lib.rs`: `#[test] fn unknown_saved_id_falls_back()` — a helper `palette_for(saved: Option<&str>) -> (String, Palette)` returns `(DEFAULT_ID, …)` for `None` and for `Some("no-such")`, and `("twilight", …)` for `Some("twilight")`.

- [ ] **Step 2: Run them.** `cargo test state` — expect compile failure.

- [ ] **Step 3: Implement.** `watch_path` creates the parent folder, then spawns one thread: `inotify_init1(IN_CLOEXEC)`, `inotify_add_watch(parent, IN_CLOSE_WRITE | IN_MOVED_TO | IN_DELETE_SELF | IN_MOVE_SELF)`, blocking `read`, call `on_change` once per batch that names the file. On `IN_IGNORED`/`IN_DELETE_SELF`, recreate the folder and re-add the watch; if that fails, the thread exits (no retry loop). The global is a `RwLock<(String, Palette)>` behind `OnceLock`.

- [ ] **Step 4: Run them.** `cargo test` — expect all pass. Run `cargo test state` five more times to catch timing flakes.

- [ ] **Step 5: Commit.** `git commit -am "feat(rustop-theme): saved choice and inotify watcher"`

### Task 4: egui visuals, fonts and `init`

**Files:**
- Create: `rustop-theme/src/visuals.rs`
- Modify: `rustop-theme/src/lib.rs`

**Interfaces:**
- Consumes: `cur`, `watch`.
- Produces:

```rust
pub fn visuals(p: &Palette) -> egui::Visuals;   // pure; from Visuals::dark() or ::light() by p.dark
pub fn apply(ctx: &egui::Context);              // ctx.set_visuals(visuals(&cur()))
pub fn fonts(ctx: &egui::Context);              // MesloLGM Nerd Font if present, as sway-widget/assets/theme.rs does today
pub fn follow(ctx: &egui::Context);             // apply, then watch: re-apply and ctx.request_repaint() on change
pub fn init(ctx: &egui::Context);               // fonts + follow; the one call an eframe app makes
```

- [ ] **Step 1: Write the failing test** in `src/visuals.rs`:

```rust
#[test] fn visuals_use_the_roles() {
    let p = Palette::from_scheme(&find("gruvbox-dark-medium").unwrap()); let v = visuals(&p);
    assert!(v.dark_mode); assert_eq!(v.panel_fill, p.bg); assert_eq!(v.window_fill, p.bg);
    assert_eq!(v.override_text_color, Some(p.text)); assert_eq!(v.extreme_bg_color, p.surface);
    assert_eq!(v.widgets.inactive.bg_fill, p.surface); assert_eq!(v.widgets.hovered.bg_fill, p.raised);
    assert_eq!(v.selection.bg_fill, p.raised); assert_eq!(v.selection.stroke.color, p.accent); assert_eq!(v.hyperlink_color, p.accent);
    assert!(!visuals(&Palette::from_scheme(&find("solarized-light").unwrap())).dark_mode);
}
```

- [ ] **Step 2: Run it.** `cargo test visuals` — expect compile failure.

- [ ] **Step 3: Implement `visuals.rs`.** Field for field what `sway-widget/assets/theme.rs` `apply` sets, with the spec's name mapping (`BASE`→`bg`, `MANTLE`/`SURFACE0`→`surface`, `SURFACE1`→`raised`, `BLUE`→`accent`, `TEXT`→`text`).

- [ ] **Step 4: Run all crate tests.** `cargo test` — expect all pass. `cargo clippy -- -D warnings` clean.

- [ ] **Step 5: Commit.** `git commit -am "feat(rustop-theme): egui visuals, fonts and init"`

### Task 5: power-button, the pattern

**Files:**
- Modify: `power-button/Cargo.toml`, `power-button/Cargo.lock`, `power-button/src/ui.rs`, `power-button/src/main.rs`
- Delete: `power-button/src/theme.rs`

**Interfaces:**
- Consumes: `rustop_theme::{init, cur}`.
- Produces: the migration pattern Tasks 7 and 8 copy.

- [ ] **Step 1: Migrate.** Add `rustop-theme = { path = "../rustop-theme" }`. Replace `theme::apply(&cc.egui_ctx)` in `ui.rs` with `rustop_theme::init(&cc.egui_ctx)`. At the top of each function that draws, `let t = rustop_theme::cur();` and replace each `theme::NAME` by the spec's mapping. Remove `mod theme;` and the file.

- [ ] **Step 2: Verify.** `cd power-button && cargo build --release && cargo test` pass. `grep -rn "from_rgb(0x" src/` prints nothing. `make install-power-button PREFIX=<scratch>/prefix` from the root exits 0 (proves `--locked` works with the path dependency); delete the scratch prefix.

- [ ] **Step 3: Prove the live switch on the headless sway.** Following `statusbar/AGENTS.md` and the Global Constraints: start `statusbar/scripts/headless` with your own `STATUSBAR_HEADLESS_DIR`, export scratch `XDG_STATE_HOME` and `XDG_CONFIG_HOME`, start `power-button/target/release/power-button` there (record its pid), `grim` it, run `echo solarized-light > "$XDG_STATE_HOME/rustop/theme"`, wait 300 ms, `grim` again. Expected: the first capture has the Gruvbox dark background `#282828`, the second the Solarized light background `#fdf6e3`, with no restart. Also confirm idle CPU: `ps -o time= -p <pid>` unchanged over 10 s with the popup open. Stop the popup by pid and the headless sway with `scripts/headless stop`.

- [ ] **Step 4: Commit.** `git commit -am "refactor(power-button): colours from rustop-theme"`

### Task 6: egui 0.38 for the three older apps

**Files:**
- Modify: `activity-monitor/Cargo.toml`, `fantical/Cargo.toml`, `wifi-panel/Cargo.toml`, their `Cargo.lock` files, and whatever source the upgrade breaks.

- [ ] **Step 1: Bump.** Set each app's `eframe` line to version `0.38` keeping its own feature list (and any `egui`/`egui_glow` line to `0.38`).
- [ ] **Step 2: Fix and verify, one app at a time.** `cargo build --release && cargo test` pass in each. No behaviour change is intended; fix only what the compiler reports.
- [ ] **Step 3: Commit, one per app.** `git commit -m "chore(<app>): eframe 0.38"`. Update the two `0.37` mentions in `sway-widget/SKILL.md` (lines 25 and 37) to `0.38` in the last of the three commits.

### Task 7: The simple eframe popups

**Files (each app):** `Cargo.toml`, `Cargo.lock`, `src/ui.rs` and any other file that names `theme::`, `src/main.rs`; delete `src/theme.rs`.
Apps: airdrop-panel, bluetooth-panel, blueferry-panel, brightness-panel, maccel-panel, volume-panel.

**Interfaces:**
- Consumes: `rustop_theme::{init, cur}` and the Task 5 pattern.

- [ ] **Step 1: Migrate each app** exactly as Task 5 Step 1. Where a `Color32` from the theme is stored in a struct or baked into a texture (check `volume-panel/src/icons.rs`), read it from `cur()` at draw time instead, or rebuild it when the palette changes: keep the last `Palette` seen and compare each frame.
- [ ] **Step 2: Verify each app.** `cargo build --release && cargo test` pass; `grep -rn "theme::[A-Z]" src/` and `grep -rn "from_rgb(0x" src/` print nothing.
- [ ] **Step 3: Commit, one per app.** `git commit -m "refactor(<app>): colours from rustop-theme"`

### Task 8: The eframe apps with their own colour helpers

**Files (each app):** as Task 7, but `src/theme.rs` stays where it holds helpers.
Apps: activity-monitor (`cpu_fill`, `cpu_text`, `psi_color`), fantical (`bold`, `on_color`, `cal_color`, and colour assertions near `src/ui.rs:1075`), weather (uses `PEACH`, `MAUVE`, `MAROON`, `CRUST`), wifi-panel.

**Interfaces:**
- Consumes: `rustop_theme::{init, fonts, follow, cur, contrast}`.

- [ ] **Step 1: Migrate each app.** Delete the palette constants and `apply` from `src/theme.rs`; keep the helpers, rewritten to read `rustop_theme::cur()`. fantical loads a bold font: keep its font code in its `theme.rs`, call it once, then call `rustop_theme::follow(ctx)` instead of `init`. `on_color` picks `bg` or `text` by `rustop_theme::contrast`. For `MAROON` and `CRUST`, read how weather uses each and pick per the spec's mapping table.
- [ ] **Step 2: Update tests** that assert Catppuccin values to assert against a `Palette` built from `gruvbox-dark-medium`, or against the helper's rule (for example `on_color` returns whichever of `bg`/`text` has the higher contrast).
- [ ] **Step 3: Verify each app.** `cargo build --release && cargo test` pass; `grep -rn "from_rgb(0x" src/` prints only test fixtures for calendar colours, if any.
- [ ] **Step 4: Commit, one per app.**

### Task 9: statusbar

**Files:**
- Modify: `statusbar/Cargo.toml`, `statusbar/Cargo.lock`, `statusbar/src/theme.rs`, `statusbar/src/wl/mod.rs`, `statusbar/src/ui.rs`, the `Update` enum's file, and every file naming a theme constant.

**Interfaces:**
- Consumes: `rustop_theme::{apply, watch, cur}`; the bar's existing `channel::Sender<Update>`.
- Produces: `Update::Theme`.

- [ ] **Step 1: Write the failing test.** Beside the existing `on_update` tests: `Update::Theme` makes `on_update` return `true` (the bar marks itself dirty).
- [ ] **Step 2: Run it** — expect compile failure (`Update::Theme` missing).
- [ ] **Step 3: Implement.** `theme.rs` keeps `FONT_SIZE` and the font loading only. Add `Update::Theme`. Where `wl/mod.rs` calls `theme::apply` for `ctx` and `popup_ctx` (lines 215–217), call `rustop_theme::apply` on both, then `rustop_theme::watch` with a closure that sends `Update::Theme` on a clone of the updates sender; handling `Update::Theme` on the loop thread re-applies visuals to both contexts. The bar background becomes `cur().bg` (today `BG` is `Color32::BLACK`). Map `DIM`, `ACCENT`, `WARN`, `LINE`, `URGENT`, `DARK`, `SURFACE0` per the spec. Icons or tray textures tinted with a theme colour are rebuilt on `Update::Theme`.
- [ ] **Step 4: Verify.** `cargo build --release && cargo test` pass. On the headless sway with a private bus (see Global Constraints), start the bar, `grim` the bar strip, `echo atelier-dune-light > "$XDG_STATE_HOME/rustop/theme"`, `grim` again: background changes from `#282828` to the scheme's base00, text stays legible, and a popup opened from the bar afterwards (`scripts/headless click`) uses the new scheme. Stop what you started.
- [ ] **Step 5: Commit.** `git commit -am "refactor(statusbar): colours from rustop-theme; bar background follows the scheme"`

### Task 10: notifications

**Files:**
- Modify: `notifications/Cargo.toml`, `notifications/Cargo.lock`, `notifications/src/theme.rs` (or delete), `notifications/src/main.rs`, `notifications/src/wl/mod.rs`, `notifications/src/ui.rs`.

**Interfaces:**
- Consumes: `rustop_theme::{fonts, apply, watch, cur}`; the daemon's existing calloop `Ping` (`ctx.wake` in `src/dbus.rs`).

- [ ] **Step 1: Implement.** Replace `crate::theme::apply(&ectx)` at `wl/mod.rs:153` with `rustop_theme::fonts` + `rustop_theme::apply`. Call `rustop_theme::watch` with a closure that re-applies visuals to a clone of the egui context and pings a clone of the existing `Ping`. Map the constants (`SUBTEXT1`→`subtle`).
- [ ] **Step 2: Verify.** `cargo build --release && cargo test` pass. On the headless sway with a private bus using `blueferry-panel/scripts/test-bus.conf`: start the daemon, send one notification with `notify-send` on that bus, `grim`, switch scheme with `echo`, `grim` again while the bubble is still up: colours changed without a restart.
- [ ] **Step 3: Commit.** `git commit -am "refactor(notifications): colours from rustop-theme"`

### Task 11: woodhouse

**Files:**
- Modify: `woodhouse/Cargo.toml`, `woodhouse/Cargo.lock`, `woodhouse/src/theme.rs`, `woodhouse/src/wl/mod.rs`, `woodhouse/src/ui.rs`, the `Msg` enum's file.

**Interfaces:**
- Consumes: `rustop_theme::{apply, watch, cur}`; the existing `channel::Sender<Msg>` (`tx` in `wl::run`).
- Produces: `Msg::Theme`.

- [ ] **Step 1: Implement.** `theme.rs` keeps `FONT_SIZE`, `BOLD` and its font loading. Add `Msg::Theme`; `watch` sends it on a clone of `tx`; the handler at `wl/mod.rs:219` re-applies visuals and sets `dirty` only if the launcher is showing. Remove the private `SURFACE0` in `src/ui.rs:18`; `SCRIM` at line 16 stays as it is. Leave the test string in `src/ui.rs` that mentions a widgets path untouched.
- [ ] **Step 2: Verify.** `cargo build --release && cargo test` pass; `grep -n "from_rgb(0x" src/ui.rs src/theme.rs` prints nothing.
- [ ] **Step 3: Commit.** `git commit -am "refactor(woodhouse): colours from rustop-theme"`

### Task 12: `themed`, the theme daemon

**Files:**
- Create: `themed/Cargo.toml`, `themed/Makefile`, `themed/src/lib.rs`, `themed/src/proto.rs`, `themed/src/daemon.rs`, `themed/src/main.rs`, `themed/src/lock.rs`, `themed/tests/daemon.rs`, `themed/systemd/themed.service`, `themed/API.md`

**Interfaces:**
- Consumes: `rustop_theme::{schemes, find, current_id, set, state_file, read_id, write_id, DEFAULT_ID, Scheme}`.
- Produces, in `themed::proto`:

```rust
pub enum Request { Get, Set(String), List }                 // wire: {"get":"current"} {"set":"<id>"} {"list":"schemes"}
pub struct Info { pub id: String, pub name: String, pub dark: bool }
pub enum Reply { Current(Info), Schemes(Vec<Info>), Error(String) }
pub fn socket_path() -> PathBuf;                             // $XDG_RUNTIME_DIR/themed.sock, or /tmp/themed.sock
pub fn request(req: &Request) -> io::Result<Reply>;          // connect, one line out, one line in; 5 s timeouts
pub fn request_at(path: &Path, req: &Request) -> io::Result<Reply>;
```

  and in `themed::daemon`: `pub fn ensure_valid(state: &Path) -> io::Result<String>` (returns the id in force), `pub fn serve(listener: UnixListener, state: PathBuf)`, `pub fn notify_ready()`.
- Wire replies: `{"ok":true,"id":…,"name":…,"dark":…}` for `get` and `set`; `{"ok":true,"schemes":[{"id":…,"name":…,"dark":…}]}` for `list`; `{"ok":false,"error":"…"}` otherwise. Error texts: `no scheme "<id>"`, `bad request: <detail>`, `request too long`.

Model the layout, the transport and the tests on `weather/` (`src/proto.rs`, `src/daemon.rs`, `src/bin/weatherd.rs`, `tests/daemon.rs`, `systemd/weatherd.service`, `API.md`).

- [ ] **Step 1: Write the failing tests.** Unit tests in `src/daemon.rs` and `src/proto.rs`; every one uses a temp directory for the socket and the state file.

```rust
#[test] fn repairs_missing_empty_and_unknown() { /* ensure_valid on no file, "", "no-such\n": each returns "gruvbox-dark-medium" and the file then reads that */ }
#[test] fn leaves_a_valid_choice_alone() { /* file "twilight\n": returns "twilight"; file bytes unchanged */ }
#[test] fn get_set_list_round_trip() { /* serve on a temp socket; Get -> Current{id: "gruvbox-dark-medium", dark: true}; Set("solarized-light") -> Current{id: "solarized-light", dark: false}; read_id(state) == "solarized-light"; Get agrees; List has at least 33 entries incl. "twilight" (the user scheme folder may add more) */ }
#[test] fn unknown_id_changes_nothing() { /* Set("nope") -> Error("no scheme \"nope\""); read_id(state) unchanged */ }
#[test] fn bad_and_oversized_requests() { /* raw "hello\n" -> error starts with "bad request"; {"get":"current","x":1} -> bad request; 5000 bytes without newline -> "request too long" */ }
#[test] fn silent_client_does_not_block_others() { /* open a connection, send nothing; a second client's Get answers within 1 s */ }
#[test] fn ready_is_sent_after_bind() { /* bind a UnixDatagram at tmp/notify; with NOTIFY_SOCKET passed as a parameter to an inner notify_ready_to(path); datagram == b"READY=1" */ }
```

  Integration, in `tests/daemon.rs`, spawning the built binary with `XDG_RUNTIME_DIR`, `XDG_STATE_HOME`, `XDG_CONFIG_HOME` and `NOTIFY_SOCKET` all inside a temp directory (kill the child by its pid at the end):

```rust
#[test] fn starts_ready_and_valid() { /* wait for READY=1 on the datagram socket; at that moment the state file exists and reads "gruvbox-dark-medium", and a Get on the socket succeeds */ }
#[test] fn stale_socket_is_replaced() { /* create a plain file at themed.sock first; the daemon still becomes ready and answers */ }
#[test] fn second_instance_exits_zero() { /* start two; the second's exit status is 0 and the first still answers */ }
```

- [ ] **Step 2: Run them.** `cd themed && cargo test` — expect compile failure.

- [ ] **Step 3: Implement.** `Cargo.toml`: lib + bin, deps `rustop-theme = { path = "../rustop-theme" }`, `serde_json = "1"`, `libc = "0.2"`. `main`: take the lock at `$XDG_RUNTIME_DIR/themed.lock` (`lock.rs` verbatim from `sway-widget/assets/lock.rs`; held lock means exit 0), `ensure_valid(&state_file())`, remove any existing file at the socket path, bind, `notify_ready()`, `serve`. `serve` handles each connection on its own thread with 5 s read and write timeouts and a 4096-byte request limit, as `weatherd` does. `notify_ready` writes `READY=1` to the datagram socket named by `NOTIFY_SOCKET` (a leading `@` means an abstract socket) and does nothing when the variable is unset. `set` validates with `rustop_theme::find` before writing. Log to stderr, one line per error.

- [ ] **Step 4: Unit file, Makefile and API document.** `systemd/themed.service` exactly as in the spec's "The daemon" section (`Type=notify`, `TimeoutStartSec=5`). `Makefile` as `power-button/Makefile` without the scripts line. `API.md` follows `weather/API.md`'s shape: transport, quick start with `socat`, the three requests, replies, errors, the state file ("treat it as read only"), daemon behaviour, and the unit's install command.

- [ ] **Step 5: Verify.** `cargo test` passes (run it five times for timing flakes); `cargo clippy -- -D warnings` clean. `systemd-analyze verify --user themed/systemd/themed.service` reports no error other than the missing `%h/.local/bin/themed` executable. From the root, `make test-themed` passes and `make install-themed PREFIX=<scratch>/prefix` installs `themed` only. Idle check: start it by hand with scratch `XDG_RUNTIME_DIR`/`XDG_STATE_HOME`, confirm `ps -o time= -p <pid>` does not change over 10 s, then kill that pid.

- [ ] **Step 6: Commit.** `git add themed && git commit -m "feat(themed): theme daemon with a control socket"`

### Task 13: `theme-panel`

**Files:**
- Create: `theme-panel/Cargo.toml`, `theme-panel/Makefile`, `theme-panel/src/main.rs`, `theme-panel/src/lock.rs`, `theme-panel/src/sway_focus.rs`, `theme-panel/src/model.rs`, `theme-panel/src/ui.rs`, `theme-panel/scripts/theme-panel-toggle`

**Interfaces:**
- Consumes: `rustop_theme::{init, cur, schemes, current_id, Scheme, Palette}`; `themed::proto::{request, Request, Reply}` from Task 12. The picker never writes the saved choice itself.
- Produces: binary `theme-panel`, app id `me.olenik.theme-panel`, script `theme-panel-toggle`.

Scaffold with the `sway-widget` skill's conventions: `lock.rs` verbatim from `sway-widget/assets/lock.rs`, `sway_focus.rs` and the close-on-blur wiring as in `power-button`, the toggle script from `sway-widget/assets/toggle-popup.sh`, the `Makefile` copied from `power-button/Makefile` with the script name changed.

- [ ] **Step 1: Write the failing tests** in `src/model.rs`:

```rust
pub struct Row { pub id: String, pub name: String, pub dark: bool, pub swatch: [Color32; 9] }  // bg + eight hues
pub struct Model { pub rows: Vec<Row>, pub sel: usize, original: String }
impl Model {
    pub fn new(schemes: Vec<Scheme>, current: &str) -> Model;  // dark group first, each group sorted by name; sel = current
    pub fn step(&mut self, delta: isize) -> &str;              // move sel, clamped; returns the id to apply
    pub fn pick(&mut self, i: usize) -> &str;
    pub fn sync(&mut self, current: &str);                     // follow an outside change
    pub fn revert(&self) -> Option<&str>;                      // Some(original) if sel differs from it
}

#[test] fn groups_dark_then_light_sorted() { /* three demo schemes: light "A", dark "Z", dark "B" -> names ["B","Z","A"] */ }
#[test] fn selection_starts_on_current_and_clamps() { /* sel on current; step(-1) at 0 stays 0; step(+99) lands on last */ }
#[test] fn unknown_current_selects_default() { /* Model::new(builtins, "nope").rows[sel].id == "gruvbox-dark-medium" */ }
#[test] fn revert_only_when_changed() { /* new -> revert() None; step(1) -> revert() Some(original) */ }
#[test] fn sync_moves_selection() { /* sync("twilight") selects twilight; revert still returns the original */ }
```

- [ ] **Step 2: Run them** — expect compile failure.
- [ ] **Step 3: Implement the model, then `ui.rs`.** Layout per the spec's sketch: headings "Dark" and "Light", one row per scheme with a dot on the saved one, the display name, and the nine-colour strip. Up/Down call `step`, a click calls `pick`, each followed by `themed::proto::request(&Request::Set(id))` on a worker thread so a slow daemon cannot freeze the popup; the selected row scrolls into view. Escape: if `revert()` is `Some(id)`, send `Set(id)`; then close. Each frame, `sync(&rustop_theme::current_id())`. If a request fails to connect, show the line "themed isn't running" above the list and leave the selection where the saved choice is. `Cargo.toml` adds `themed = { path = "../themed" }`. Rows and strip are reachable by keyboard and each row's accessible label is the scheme name.
- [ ] **Step 4: Verify.** `cargo build --release && cargo test` pass. On the headless sway with scratch state: start `themed` inside the headless environment (its `XDG_RUNTIME_DIR` is the headless one, so its socket is not the live one; record the pid), then the bar and `theme-panel`, send Down three times with `scripts/headless key`, `grim`: bar and panel show the fourth scheme; send Escape: the panel closes and the bar is back on Gruvbox; `cat "$XDG_STATE_HOME/rustop/theme"` prints `gruvbox-dark-medium`. Kill `themed` by pid, reopen the picker, `grim`: the "themed isn't running" line shows and Down changes nothing. From the repo root: `make test-theme-panel` passes and `make install-theme-panel PREFIX=<scratch>/prefix` installs `theme-panel` and `theme-panel-toggle`.
- [ ] **Step 5: Commit.** `git add theme-panel && git commit -m "feat(theme-panel): scheme picker"`

### Task 14: Dark and light pass over every app

**Files:** whichever app sources need fixes.

- [ ] **Step 1: Capture.** On the headless sway with a private bus and scratch state, for each of the 14 apps plus `theme-panel`, capture it under `gruvbox-dark-medium`, `solarized-light` and `atelier-cave` (a scheme the floor adjusts). Popups that need a backend use the fakes their own READMEs and `examples/` describe (`blueferry-panel` `fake-daemon`, `brightness-panel` `fake_sunsetr`); an app that cannot be brought up without real hardware is captured in whatever state it reaches, and that is noted.
- [ ] **Step 2: Read every capture and fix.** Look for: text or icons invisible on their fill, shadows or outlines that assume a dark background, icons tinted with a fixed colour, a hover or selected row whose text is hard to read, anything still Catppuccin-coloured. Fix in the app, using palette roles only. Re-capture what was fixed.
- [ ] **Step 3: Whole-repo check.** From the root: `make -k test` exits 0; `make -k build` exits 0; `grep -rnE "Color32::from_rgb\(0x" --include='*.rs' --exclude-dir=target . | grep -v rustop-theme` prints only pixel-data and test lines (list them in the commit body).
- [ ] **Step 4: Commit, one per app fixed.** `git commit -m "fix(<app>): readable under light schemes"`

### Task 15: Documentation

**Files:**
- Modify: `README.md`, `sway-widget/SKILL.md`, `sway-widget/assets/theme.rs`, `sway-widget/assets/Cargo.toml`, `sway-widget/assets/main.rs`, and each per-project `README.md` that names Catppuccin
- Create: `theme-panel/README.md`, `themed/README.md`, `theme-panel/docs/screenshots/theme-panel.png`

- [ ] **Step 1: Screenshot.** Capture `theme-panel` on the headless sway under the default scheme into `theme-panel/docs/screenshots/theme-panel.png`.
- [ ] **Step 2: README.** Add `themed` and `theme-panel` to the products table and the Contents; add a "Themes" section: what the system does, what `themed` is for, the 33 built-in schemes by family and their source and licence, `~/.local/state/rustop/theme` (read only) and switching from a script with a `set` request through `socat` (link `themed/API.md`), adding a base16 file to `~/.config/rustop/themes/`, the readability floor in one sentence, and that sway, the terminal and other apps are not themed. Add the sway lines for the picker (a `bindsym` running `theme-panel-toggle` and a `for_window [app_id="me.olenik.theme-panel"]` rule modelled on power-button's). In the Sway setup section, change the bar's line to the spec's `exec sh -c 'systemctl --user start themed.service; until …statusbar; do sleep 2; done'` and say why. In the Install section's manual steps, add `install -Dm644 themed/systemd/themed.service ~/.config/systemd/user/themed.service && systemctl --user enable --now themed` beside the `weatherd` one. Do not run either command. Replace statements that the apps are Catppuccin Mocha.
- [ ] **Step 3: Skill.** In `sway-widget/SKILL.md`, replace "Catppuccin Mocha" (line 59) and the `src/theme.rs` = `assets/theme.rs` scaffold step (line 159) with: depend on `rustop-theme`, call `rustop_theme::init`, read colours from `rustop_theme::cur()`, never define a colour. Reduce `assets/theme.rs` to a comment-and-example of that, and add the path dependency to `assets/Cargo.toml`.
- [ ] **Step 4: Verify.** `grep -rniE "catppuccin|mocha" --include='*.md' --include='*.rs' --exclude-dir=target --exclude-dir=docs .` prints nothing outside `docs/superpowers/`. Every link and image path added to the README resolves (`test -f`).
- [ ] **Step 5: Commit.** `git commit -am "docs: the theme system and theme-panel"`
