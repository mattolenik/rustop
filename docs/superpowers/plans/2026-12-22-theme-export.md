# Other apps follow the rustop theme: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** With one switch on, Qt 6/KDE, GTK 3, GTK 4 and libadwaita apps running under sway show the rustop scheme in effect and change with it live.

**Architecture:** `themed` gains an `export` module: three pure generators (KDE colour scheme, Breeze `colors.css`, libadwaita `rustop.css`), file helpers, and one update sequence whose commands are injected. A third thread in `Desktop`, fed by the hand-off that already feeds the portal and the `gsettings` runner, runs the sequence; the bus thread also offers `org.gtk.Settings` while told to. The switch is one more field of the choice, of `choose` and of every state reply; the picker shows it.

**Tech Stack:** Rust 2024, `themed` (std threads, zbus 5.19 blocking, serde_json), `rustop-theme` (`Palette`, `contrast`, `write_id`), `theme-panel` (eframe/egui 0.38). External programs, all optional at run time: `gsettings`, `plasma-apply-colorscheme`, `systemctl`, `sha1sum`.

**Spec:** [docs/superpowers/specs/2026-12-22-theme-export-design.md](../specs/2026-12-22-theme-export-design.md). Read it whole, then [the GTK trial](../research/2026-12-22-gtk-export-spike.md) ("What a generator must write", "Traps", "How it was run") and the "Qt 6" section of [the earlier research](../research/2026-12-22-desktop-theme-sources.md).

## Global Constraints

From the spec; every task's requirements include these.

- Nothing from milestones 1 and 2 waits for the export: not `READY=1`, not a request's reply, not the saved-file write, not the portal or `color-scheme` announcement. `Desktop::publish` only sends on channels.
- With the switch off and never turned on, `themed` runs no export command and writes nothing outside rustop's own state folder.
- The export acts only when `systemctl --user show-environment` prints an `XDG_CURRENT_DESKTOP=` line whose value, split on `:`, contains `sway` (ASCII case ignored). The check is made at each update, never cached. A failed command means "not sway".
- GTK theme name is always `Breeze`. Icon theme is switched only when it is `breeze` or `breeze-dark`.
- Waits are 200 ms, 300 ms, 200 ms, in the spec's order, and not shorter. The `high-contrast` flip is never skipped in an update that changes anything.
- `high-contrast` is never left changed: the original is written to the state folder before the flip and removed after the restore; at start an existing marker is restored first.
- No polling, no timers except those waits.
- Colours come only from `rustop_theme::Palette` roles. No colour literal in the generators.
- A missing tool, theme or folder skips only its own part.
- **The live desktop.** A real `themed`, portal, `kded6`, Firefox and the user's real settings are live on this machine, and the shell has the live session's environment. Tests and manual runs use scratch `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME`, `XDG_RUNTIME_DIR`; D-Bus only on a private bus by explicit address (`blueferry-panel/scripts/test-bus.conf`); never the real `gsettings` (injected tools in unit tests; stub programs first on `PATH` for a spawned `themed`; `GSETTINGS_BACKEND=keyfile` with scratch config for real GTK apps off screen, after proving `gtk-theme` does not read `'Materia'`); never `systemctl` for real (stub it); never `plasma-apply-colorscheme` without scratch `XDG_CONFIG_HOME` and a private bus; anything that draws runs on `statusbar/scripts/headless` with its own `STATUSBAR_HEADLESS_DIR`; stop only your own processes, by pid; never `make install` without a scratch `PREFIX`. Never start `themed` or `theme-panel` without the scratch folders.
- Commits: one or more per task on the work branch, files staged by name, never pushed.

## Review Focus

Inputs the spec implies and that bite people; each has its test in the task named.

1. A target that cannot be written (read-only `gtk-4.0`, `colors.css` is a directory): that part is noted, the other parts and the reload still run, nothing panics. → Task 3.
2. `gtk.css` already imports the file in another spelling (`@import "colors.css";`, `@import url("colors.css");`, extra spaces): no second line is added. → Task 2.
3. `font-name` in the shapes `gsettings get` prints: `'Noto Sans  10'`, `'Noto Sans 10'`, `'Monospace Bold 10.5'`, `'Sans'` (no size: skipped), a name with an escaped apostrophe. → Task 3.
4. Five changes in a second, then the switch turned off while an update is in its waits: only the newest is applied, sequences never overlap, the flip marker is gone at the end, and the last state is the originals. → Task 4.
5. Restore when a saved original no longer exists (the GTK theme was removed, the KDE scheme file is gone, there was no `colors.css` before): each is skipped or removed as the spec says, the rest is restored, the save file is removed. → Task 3.

---

### Task 1: The three generators

**Files:**
- Create: `themed/src/export/mod.rs`, `themed/src/export/kde.rs`, `themed/src/export/breeze.rs`, `themed/src/export/adw.rs`
- Modify: `themed/src/lib.rs` (add `pub mod export;`)

**Interfaces:**
- Consumes: `rustop_theme::{Palette, Scheme, contrast, FLOOR}`; the built-in schemes as the existing tests in `themed` load them.
- Produces:
  - `export::Surfaces { pub window, pub view, pub header, pub selection, pub text: Color32 }` and `export::surfaces(p: &Palette) -> Surfaces`, with `window == p.bg`, `text == p.text`, `selection == p.accent`; `view` and `header` are the builder's choice of role.
  - `export::on_fill(p: &Palette, fill: Color32) -> Color32`: `p.on(fill, p.text)` when `fill` is `p.bg`, `p.surface` or `p.raised`; otherwise whichever of `p.bg` and `p.strong` has the higher `contrast` with `fill`.
  - `kde::IDS: [&str; 2] = ["RustopA", "RustopB"]`; `kde::colors(p: &Palette, id: &str) -> String`.
  - `breeze::NAMES: &[&str]`; `breeze::css(p: &Palette) -> String`.
  - `adw::NAMES: &[&str]`; `adw::css(p: &Palette) -> String`.

- [ ] **Step 1: Write the failing tests** (in each module's `#[cfg(test)]`; a shared helper parses `@define-color NAME #rrggbb;` lines and `Key=r,g,b` lines under `[Group]` headers)

  - `breeze::names_are_the_trial_s_69_and_kde_s_extras`: `NAMES` has 86 entries, all ending `_breeze`, no duplicates; it contains each of the 69 names in the trial report's list and every name in a fixture copied (read-only, names only) from the user's real `~/.config/gtk-3.0/colors.css`.
  - `breeze::every_name_is_defined_once`: for every built-in scheme, `css` has exactly one `@define-color` line per `NAMES` entry and no other line.
  - `adw::every_name_is_defined_once`: same, for the names the spec lists (13 pairs of `_bg_color`/`_fg_color` plus the eight single names: 34).
  - `kde::has_breeze_dark_s_groups_and_keys`: the output has the groups `General`, `KDE`, `WM`, `ColorEffects:Disabled`, `ColorEffects:Inactive`, `Colors:Button`, `Colors:Complementary`, `Colors:Header`, `Colors:Header][Inactive`, `Colors:Selection`, `Colors:Tooltip`, `Colors:View`, `Colors:Window`; each `Colors:` group has the 12 keys the research lists; `[General]` has `ColorScheme=<id>` and `Name=rustop`.
  - `mod::the_three_files_agree`: for every built-in scheme, `surfaces(p)` equals, in order (window, view, header, selection, text): KDE `Colors:Window/BackgroundNormal`, `Colors:View/BackgroundNormal`, `Colors:Header/BackgroundNormal`, `Colors:Selection/BackgroundNormal`, `Colors:Window/ForegroundNormal`; Breeze `theme_bg_color_breeze`, `theme_base_color_breeze`, `theme_header_background_breeze`, `theme_selected_bg_color_breeze`, `theme_fg_color_breeze`; libadwaita `window_bg_color`, `view_bg_color`, `headerbar_bg_color`, `accent_bg_color`, `window_fg_color`.
  - `mod::text_is_readable_on_every_fill`: for every built-in scheme, `contrast >= FLOOR` for: every libadwaita `X_fg_color` on `X_bg_color`; Breeze `theme_fg_color` on `theme_bg_color`, `theme_text_color` on `theme_base_color`, `theme_selected_fg_color` on `theme_selected_bg_color`, `theme_button_foreground_normal` on `theme_button_background_normal`, `theme_titlebar_foreground` on `theme_titlebar_background`, `tooltip_text` on `tooltip_background`; KDE `ForegroundNormal` on `BackgroundNormal` in each `Colors:` group.
  - `mod::on_fill_is_readable_on_the_four_hue_fills`: for every built-in scheme, `contrast(on_fill(p, f), f) >= FLOOR` for `f` in `accent`, `error`, `warn`, `ok`.

- [ ] **Step 2: Run** `cd themed && cargo test --lib export` — expected: fails to compile (module missing).
- [ ] **Step 3: Implement the four files.** Role per name is the builder's choice within the spec's rules; unfocused and disabled names take the role one step dimmer than their focused partner; text on a fill always goes through `on_fill`. Colour formats: `#rrggbb` in the two CSS files, `r,g,b` decimal in the KDE file. The two `ColorEffects` groups and `[KDE]`, `[WM]` copy the keys of `/usr/share/color-schemes/BreezeDark.colors`, with `[WM]` colours from the palette.
- [ ] **Step 4: Run** `cargo test --lib export` — expected: all pass. Then `cargo clippy --all-targets -- -D warnings`.
- [ ] **Step 5: Commit** `feat(themed): generate KDE, Breeze and libadwaita colours from the palette`.

### Task 2: Files, import lines, and the originals

**Files:**
- Create: `themed/src/export/files.rs`
- Modify: `themed/src/export/mod.rs`

**Interfaces:**
- Consumes: `rustop_theme::write_id` if it writes exactly the text given by atomic rename; otherwise the same technique locally.
- Produces:
  - `files::Paths { pub config: PathBuf, pub data: PathBuf, pub state: PathBuf, pub root: PathBuf }` — the user's config folder, data folder, rustop's state folder (the folder of the saved-choice file), and the filesystem root (`/` outside tests).
  - `Paths::from_env(saved: &Path) -> Option<Paths>`: `config` from `XDG_CONFIG_HOME` else `$HOME/.config`, `data` from `XDG_DATA_HOME` else `$HOME/.local/share`, `state` the parent of `saved`; `None` when a folder cannot be named (unset or empty variables and no `HOME`).
  - `files::write(path: &Path, text: &str) -> io::Result<bool>`: `Ok(false)` and no write when the file already has that content; otherwise creates parent folders and replaces by atomic rename. A symbolic link at `path` is replaced by a real file and its target is untouched.
  - `files::import(gtk_css: &Path, file: &str) -> io::Result<bool>`: adds the line `@import 'FILE';` at the top unless a line already imports that file; writes through a symbolic link; creates the file if absent.
  - `files::Originals { pub gtk_theme: Option<String>, pub icon_theme: Option<String>, pub kde_scheme: Option<String> }`
  - `files::save_originals(p: &Paths, o: &Originals) -> io::Result<bool>`: writes `STATE/apps-saved` (JSON) and copies `CONFIG/gtk-3.0/colors.css` and `CONFIG/gtk-4.0/colors.css`, where they exist, to `STATE/apps-saved-gtk3.css` and `STATE/apps-saved-gtk4.css`; `Ok(false)` and nothing written when `apps-saved` exists.
  - `files::saved(p: &Paths) -> Option<Originals>`; `files::restore_files(p: &Paths) -> io::Result<()>`: puts the two copies back (removes a `colors.css` that had no copy), writes an empty `CONFIG/gtk-4.0/rustop.css` if that file exists; `files::forget(p: &Paths)`: removes the three save files.
  - `files::kde_scheme_name(p: &Paths, sha1: &dyn Fn(&Path) -> Option<String>) -> Option<String>`: `[General] ColorScheme` in `CONFIG/kdeglobals`, else in `CONFIG/kdedefaults/kdeglobals`, else the file stem of the `.colors` file under `DATA/color-schemes` or `ROOT/usr/share/color-schemes` whose `sha1` equals `[General] ColorSchemeHash`.

- [ ] **Step 1: Write the failing tests** (each in a fresh temp folder)
  - `write_reports_change_and_leaves_same_content_alone`: first call `Ok(true)`, second `Ok(false)` with the file's modification time unchanged.
  - `write_replaces_a_link_and_keeps_its_target`: `colors.css -> elsewhere.css`; after `write`, `colors.css` is a regular file with the new text and `elsewhere.css` still has its old text.
  - `import_adds_one_line_and_keeps_the_rest`: a `gtk.css` holding `@import 'colors.css';\n.x{color:red}`; `import(.., "rustop.css")` gives `Ok(true)`, both lines kept, new line present once; a second call `Ok(false)`.
  - `import_knows_other_spellings` (Review Focus 2): files containing `@import "colors.css";`, `@import url("colors.css");`, `@import  'colors.css' ;` each give `Ok(false)` for `"colors.css"` and are unchanged.
  - `import_writes_through_a_link`: `gtk.css -> real.css`; after `import`, `gtk.css` is still a link and `real.css` has the line.
  - `originals_are_saved_once`: second `save_originals` with other values gives `Ok(false)`; `saved` returns the first values.
  - `restore_files_puts_back_and_removes`: with a gtk-3.0 copy and no gtk-4.0 copy, after `restore_files` gtk-3.0's `colors.css` has the original text and gtk-4.0's is gone; `rustop.css` is empty.
  - `kde_scheme_name_in_order`: three cases, one per source; the hash case uses a fake `sha1`.
  - `from_env`-free: `Paths` is built by hand in tests; add one test of the parsing helper behind `from_env` taking the three values as arguments (`None` when nothing names a folder; an empty variable counts as unset).
- [ ] **Step 2: Run** `cargo test --lib export::files` — expected: fails to compile.
- [ ] **Step 3: Implement `files.rs`.**
- [ ] **Step 4: Run** the tests — expected: pass. Clippy.
- [ ] **Step 5: Commit** `feat(themed): colour files, import lines and the saved originals`.

### Task 3: One update, one restore, with the commands injected

**Files:**
- Create: `themed/src/export/update.rs`
- Modify: `themed/src/export/mod.rs`

**Interfaces:**
- Consumes: Task 1's generators, Task 2's `files`.
- Produces:
  - `update::Tools` (trait, `Send + Sync`): `fn run(&self, args: &[&str], limit: Duration) -> io::Result<String>` (program first; standard output on success; an error when missing, failing or over the limit); `fn sleep(&self, d: Duration)`; `fn has(&self, program: &str) -> bool`.
  - `update::is_sway(t: &dyn Tools) -> bool` (the Global Constraints rule).
  - `update::unavailable(p: &Paths, t: &dyn Tools) -> Vec<String>`: any of, in this order and with exactly these texts: `not a sway session`; `GTK: gsettings not installed`; `GTK: Breeze theme not installed` (no `ROOT/usr/share/themes/Breeze` and no `DATA/themes/Breeze`); `GTK 3: live reload not installed` (no `libcolorreload-gtk-module.so` under `ROOT/usr/lib/gtk-3.0/modules`, `ROOT/usr/lib64/gtk-3.0/modules` or `ROOT/usr/lib/*/gtk-3.0/modules`); `Qt: plasma-apply-colorscheme not installed`.
  - `update::reload_module(p: &Paths) -> bool` (the module file exists).
  - `update::update(p: &Paths, t: &dyn Tools, palette: &Palette) -> Vec<String>`: runs the spec's "What an update does" when `is_sway`; returns what failed while running, for the log. Does nothing when not sway.
  - `update::restore(p: &Paths, t: &dyn Tools)`: the spec's "Turning the switch off"; does nothing when `files::saved` is `None`. Not limited to sway.
  - `update::repair(p: &Paths, t: &dyn Tools)`: if `STATE/apps-flip` exists, sets `high-contrast` to the value in it and removes it.
  - Exact commands, each with a 5 s limit:
    `systemctl --user show-environment`; `gsettings get|set org.gnome.desktop.interface gtk-theme|icon-theme|font-name [VALUE]`; `gsettings get|set org.gnome.desktop.a11y.interface high-contrast [true|false]`; `plasma-apply-colorscheme ID`; `sha1sum FILE`. `gsettings get` prints GVariant text: strip the single quotes and unescape `\'`.
  - Font nudge: the value's last space-separated field must parse as a number; one space before it becomes two, two or more become one; otherwise no nudge.

- [ ] **Step 1: Write the failing tests** with a fake `Tools` that records every `run` and `sleep` in order, answers `get`s from a map that `set`s update, and can make a program missing or failing.
  - `first_update_runs_the_proved_order`: sway session; originals `Materia`, `breeze`, kdeglobals naming `BreezeDark`; dark palette. With `gsettings get` and `sha1sum` calls left out, the recorded sequence is exactly: `systemctl --user show-environment`; `plasma-apply-colorscheme RustopA`; `gsettings set … gtk-theme Breeze`; `gsettings set … icon-theme breeze-dark`; sleep 200 ms; `gsettings set … high-contrast true`; sleep 300 ms; `gsettings set … high-contrast false`; sleep 200 ms; `gsettings set … font-name` with the spacing changed. At the first sleep the fake checks that the five files already exist with the generators' text (`DATA/color-schemes/RustopA.colors`, the two `colors.css`, `rustop.css`), that both `gtk.css` have their import lines, and that `apps-saved` holds the three originals; between the two `high-contrast` sets it checks that `apps-flip` holds `false`. Afterwards `apps-flip` does not exist.
  - `a_second_update_with_nothing_new_is_silent`: same palette again → the only commands are the environment check and `get`s; no `set`, no sleep, no file's modification time changes.
  - `a_new_palette_alternates_the_qt_id`: second palette applies `RustopB`, third `RustopA`; `apps-saved` unchanged.
  - `light_palette_sets_the_light_icon_theme`, and `a_foreign_icon_theme_is_left`: with `Papirus` there is no `icon-theme` `set`.
  - `the_flip_restores_what_it_found`: with `high-contrast` originally `true` the sequence is `set false`, sleep, `set true`.
  - `not_sway_does_nothing`: `XDG_CURRENT_DESKTOP=KDE`, missing, and a failing `systemctl` → no file, no command after the check. `XDG_CURRENT_DESKTOP=sway:wlroots` and `Sway` count as sway.
  - `each_missing_part_skips_alone`: without `plasma-apply-colorscheme` → GTK files, settings, flip, nudge still happen; without the Breeze folder → no `gtk-theme` set and no `colors.css`, but `rustop.css`, flip and nudge happen; without `gsettings` → files written, no `set`, no sleep.
  - `an_unwritable_target_stops_only_its_part` (Review Focus 1): `CONFIG/gtk-4.0/colors.css` is a directory → the returned notes name it, gtk-3.0 is written, the flip and nudge run.
  - `font_name_shapes` (Review Focus 3): table test of the nudge function for the five shapes.
  - `restore_puts_everything_back`: after an update, `restore` runs `plasma-apply-colorscheme BreezeDark`, sets `gtk-theme Materia`, `icon-theme breeze`, restores files, flips and nudges, and the three save files are gone; a second `restore` runs nothing.
  - `restore_skips_what_is_gone` (Review Focus 5): saved theme `Materia` with no `ROOT/usr/share/themes/Materia`, saved scheme with no `.colors` file, no gtk-4.0 copy → no `set gtk-theme`, no `plasma-apply-colorscheme`, gtk-4.0 `colors.css` removed, `icon-theme` restored, save files gone.
  - `repair_restores_a_left_over_flip`: `apps-flip` containing `false` → `set … high-contrast false`, marker removed; with no marker, no command.
  - `a_command_over_its_limit_is_a_note_not_a_stop`: `plasma-apply-colorscheme` errors → the GTK steps still run.
  - `unavailable_lists_in_order`.
- [ ] **Step 2: Run** `cargo test --lib export::update` — expected: fails to compile.
- [ ] **Step 3: Implement `update.rs`.** The no-op rule: Qt is unchanged when `kdeglobals` names `RustopA` or `RustopB` and that file equals `kde::colors(p, id)`; files are unchanged when `files::write` and `files::import` all return `Ok(false)`; settings are unchanged when the `get`s already match. Only if anything changed do the waits, the flip and the nudge run.
- [ ] **Step 4: Run** the tests — expected: pass. Clippy.
- [ ] **Step 5: Commit** `feat(themed): the export update, restore and flip repair`.

### Task 4: The switch in `themed`, and the export thread

**Files:**
- Modify: `themed/src/choice.rs`, `themed/src/proto.rs`, `themed/src/daemon.rs`, `themed/src/desktop.rs`, `themed/src/main.rs`, `themed/src/export/mod.rs`
- Test: `themed/tests/daemon.rs` (and its stub helpers)

**Interfaces:**
- Consumes: Task 3's `update`, `restore`, `repair`, `unavailable`, `Tools`; Task 2's `Paths`.
- Produces:
  - `export::Export { pub paths: Paths, pub tools: Box<dyn Tools> }`.
  - `choice::Choice.apps: bool`; saved as the JSON key `"apps"`; absent or not a boolean reads as `false`. `choice::changed(c, light, dark, mode, apps: Option<bool>, all)`.
  - `proto::Request::Choose { light, dark, mode, apps: Option<bool> }` — JSON `{"choose":{"apps":true}}`; the key takes a boolean, the others still strings.
  - `proto::State.apps: Option<bool>` (`None` when the reply has no `"apps"` key) and `State.apps_notes: Vec<String>` (JSON `"apps_notes"`, empty when absent). `themed` always writes both; notes are `unavailable(..)` when `apps` is on and empty when off.
  - `Daemon::start(saved, user, weatherd, retry_every, export: Option<Arc<Export>>)`. A `choose` with `apps: true` when `export` is `None` is refused with `other apps: no home or config folder`.
  - `Desktop::start(bus, run, export: Option<Arc<Export>>)`; `Desktop::publish(&self, a: Appearance, follow: Option<Palette>)` — `Some` when the switch is on.
  - A real `Tools` in `main.rs` (spawns the program with null stdin and stderr, kills it at the limit; `has` searches `PATH`).

- [ ] **Step 1: Write the failing tests**
  - `proto`: `choose_with_apps_round_trips`; `choose_apps_must_be_a_boolean` (`{"choose":{"apps":"yes"}}` → error); `a_state_without_apps_keys_reads_as_none_and_empty` (the previous version's reply line); `a_state_round_trips_with_notes`.
  - `choice`: `a_choice_file_without_apps_is_off`; `apps_is_saved_and_loaded`; `changed_sets_only_apps_when_only_apps_is_given`.
  - `desktop` (unit, fake `Tools`, `Paths` in a temp folder, no bus): `export_follows_each_publish` (publish `Some(p1)` then `Some(p2)` → files hold `p2`'s colours); `off_restores_once_and_then_is_idle`; `never_on_runs_nothing` (publish `None` three times → the fake recorded no command, the config folder is empty); `a_left_over_flip_is_repaired_before_the_first_update`.
  - `desktop::rapid_changes_then_off` (Review Focus 4): the fake's `sleep` blocks on a gate; publish five palettes, then `None`, then open the gate → updates never overlap (the fake asserts no `run` arrives between a flip's two `set`s from another sequence), at most two updates ran, the last thing done is the restore, `apps-flip` is gone, settings equal the originals.
  - `tests/daemon.rs` (spawned binary; `PATH` holds stub `gsettings`, `systemctl`, `plasma-apply-colorscheme` scripts that log their arguments to a file; scratch `HOME` and `XDG_*`): `apps_off_by_default_and_nothing_is_written` (start, `get` → `"apps":false`; `set` a scheme; the scratch config folder has no `gtk-3.0`, the stub log has only the `color-scheme` line); `turning_apps_on_writes_the_files_and_says_so` (`choose apps:true` → reply `"apps":true`; within 3 s `gtk-3.0/colors.css` exists and the stub log shows `gtk-theme Breeze`); `ready_does_not_wait_for_the_export` (stub `gsettings` sleeps 3 s; with `apps` already on in the choice file, the socket answers `get` within 1 s of start); `apps_on_outside_sway_writes_nothing` (stub `systemctl` prints `XDG_CURRENT_DESKTOP=KDE` → reply notes contain `not a sway session`, no `gtk-3.0`).
- [ ] **Step 2: Run** `cargo test` in `themed` — expected: the new tests fail to compile or fail.
- [ ] **Step 3: Implement.** In `Desktop::start` a third thread: `repair`, then for each message take the newest waiting one; `Some(palette)` → `update`, logging its notes once each per run of `themed`; `None` → `restore`. `put_into_effect` and `drive` pass `c.apps.then(|| Palette::from_scheme(scheme))`; `drive` reads the choice for it. `handle` fills `apps` and `apps_notes` in every state reply. Update every existing caller of the changed signatures.
- [ ] **Step 4: Run** `cargo test` five times in a row — expected: all pass each time. Clippy.
- [ ] **Step 5: Commit** `feat(themed): a switch for other apps, and the thread that exports`.

### Task 5: `org.gtk.Settings` on the bus

**Files:**
- Modify: `themed/src/desktop.rs`
- Test: `themed/tests/portal.rs`, `themed/tests/bus/mod.rs`

**Interfaces:**
- Consumes: Task 4's export thread; `update::is_sway`, `update::reload_module`.
- Produces: while the switch is on, the session is sway and the module file exists, `themed` owns `org.gtk.Settings` and serves, at `/org/gtk/Settings`, interface `org.gtk.Settings` with the read-only string property `Modules` = `colorreload-gtk-module`. The export thread tells the bus thread after each update or restore (one channel into the bus thread carries both the appearance and this on/off; the bus thread stays the only user of the connection). The name is requested without queueing and without replacing; a taken name is not an error and is tried again at the next update. Off, or not sway: the name is released.

- [ ] **Step 1: Write the failing tests** in `tests/portal.rs`, on the private bus the file already starts, with a fake `Tools`:
  - `gtk_settings_is_offered_while_apps_follow`: publish `Some(palette)` → within 2 s the bus lists `org.gtk.Settings`, and `org.freedesktop.DBus.Properties.Get("org.gtk.Settings", "Modules")` returns `colorreload-gtk-module`; `GetAll` returns exactly that one property.
  - `gtk_settings_is_given_up_when_apps_stop_following`: then publish `None` → the name has no owner within 2 s.
  - `a_taken_gtk_settings_name_is_left_and_tried_again`: another connection owns the name first → publishing leaves that owner, the portal name still answers `Read`; after that connection drops the name, the next publish takes it.
  - `gtk_settings_is_not_offered_outside_sway`, and `…without_the_module`.
  - `the_portal_backend_is_unchanged`: the existing reply and refusal tests still pass with the new channel type (no new assertions).
- [ ] **Step 2: Run** `cargo test --test portal` — expected: the new tests fail.
- [ ] **Step 3: Implement** in `serve` and the export thread.
- [ ] **Step 4: Run** `cargo test` five times — expected: pass. Clippy.
- [ ] **Step 5: Commit** `feat(themed): offer org.gtk.Settings so GTK 3 apps reload live`.

### Task 6: The switch in the picker

**Files:**
- Modify: `theme-panel/src/model.rs`, `theme-panel/src/ui.rs`

**Interfaces:**
- Consumes: `themed::proto::{Request::Choose{.., apps}, State.apps, State.apps_notes}`.
- Produces: below the Light / Dark / Auto control, one row: a check box drawn with the existing `check_mark` and the label `Other apps follow`; under it, when on, each note on its own line in the palette's `dim`. The row is hidden while the last state's `apps` is `None`. Click, or the key `O` (press only, no modifier, not on repeat), toggles it; Tab reaches it. Escape does not change it. The picker never sends the `apps` key unless the last state's `apps` was `Some`; a toggle sends `Choose` with only `apps`.

- [ ] **Step 1: Write the failing tests** (model and link tests, as the existing ones)
  - `the_switch_is_hidden_until_themed_shows_it`: state with `apps: None` → the model reports no switch and `O` sends nothing.
  - `o_toggles_and_sends_only_apps`: state `apps: Some(false)` → `O` sends `Choose { light: None, dark: None, mode: None, apps: Some(true) }`; the reply `Some(true)` with two notes is shown as on with two lines.
  - `a_pick_never_carries_apps`: a pick or mode change sends `apps: None`.
  - `escape_leaves_the_switch`: toggle on, press Escape → the request sent restores picks and mode and has `apps: None`.
  - `a_held_o_toggles_once`, `o_with_a_modifier_is_another_key`.
  - `offline_hides_the_switch`.
- [ ] **Step 2: Run** `cargo test` in `theme-panel` — expected: fail.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` five times, clippy; then capture the picker off screen (headless sway, private bus, scratch folders, a `themed` from this branch with stub tools on `PATH`) in three states: switch off, on with no notes, on with two notes. Check the docked state too.
- [ ] **Step 5: Commit** `feat(theme-panel): a switch for other apps`.

### Task 7: The whole chain off screen, and kded6

**Files:**
- Modify: only what the findings require (see Step 4); otherwise none.

**Interfaces:**
- Consumes: everything above, built in release mode.
- Produces: a report of what was seen; the answer to the spec's two `kded6` questions.

- [ ] **Step 1: Build the private stack** as the trial's "How it was run" describes: headless sway with its own directory, private bus, scratch folders, `GSETTINGS_BACKEND=keyfile` (prove `gtk-theme` is not `'Materia'` first), the real `gsettings` and `plasma-apply-colorscheme` against that scratch state, a stub `systemctl` printing `XDG_CURRENT_DESKTOP=sway`, the real xdg-desktop-portal with its gtk backend and with this branch's `themed` listed first for Settings (the portal research file shows how), and `themed` from this branch. Test windows: the trial's GTK 3 and libadwaita PyGObject windows, a Qt 6 window run with `QT_QPA_PLATFORMTHEME=kde` (any Qt 6 widgets program on the machine, or a few lines of QML run with the `qml6` tool), and Firefox with a scratch profile and `--no-remote --new-instance`.
- [ ] **Step 2: Run and sample pixels** (window, view, header, selection, text in each window) for: switch turned on in a dark scheme; a change to another dark scheme; a change to a light scheme (mode Light); back to dark; the switch turned off. Expected each time: GTK 3, libadwaita and Qt windows show `surfaces(p)` exactly on window and text within 2 s with no restart; Firefox's tab bar, sidebar and text follow; after off, the windows show what they showed before on; `high-contrast` reads `false` and `apps-flip` does not exist after every step. Record what does not match.
- [ ] **Step 3: kded6.** With a scratch configuration holding `gtk-theme-name=Materia` in both `settings.ini` files and the switch on, start the real `kded6` on the private bus with the scratch folders and `QT_QPA_PLATFORM=offscreen` (never signal the user's own `kded6`; stop yours by pid). Record: does it change `gtk-theme`, `icon-theme`, `color-scheme`, `font-name`; what it writes to the two `colors.css`; whether `themed` loses or keeps `org.gtk.Settings`; what the next rustop change restores.
- [ ] **Step 4: Act on the findings.** If `kded6` sets `gtk-theme` back from `settings.ini`: the update also writes `gtk-theme-name=Breeze` into `CONFIG/gtk-3.0/settings.ini` and `CONFIG/gtk-4.0/settings.ini` (only that key, the rest of each file kept), `Originals` gains the two old values, restore puts them back, with tests beside Task 2's and Task 3's. Any other mismatch from Step 2 that is a defect in this branch is fixed with a test; anything that is a limit of the toolkit is written into the report for the docs.
- [ ] **Step 5: Whole repository**, with the scratch folders exported and `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent`: `make -k build` and `make -k test`, both exit 0. Then confirm from a clean shell that the real `gtk-theme` is `'Materia'`, `color-scheme` and `high-contrast` are unchanged, the real `~/.config/gtk-*/colors.css` times are unchanged, and nothing of yours runs.
- [ ] **Step 6: Commit** any change from Step 4 as `fix(themed): …`.

### Task 8: Documentation

**Files:**
- Modify: `README.md`, `themed/API.md`, `themed/README.md`, `theme-panel/README.md`, `theme-panel/docs/screenshots/theme-panel.png`

- [ ] **Step 1: Write**, each statement checked against the code and Task 7's report:
  - `README.md`, Themes section: what "Other apps follow" does and for which apps; what it changes on the machine (GTK theme to Breeze, the Breeze icon variant, KDE's colour scheme, the three colour files, two import lines) and that turning it off restores them; that it acts only under sway and what a Plasma login then shows; Firefox's limits; what is left out; the packages each part needs on Arch (`breeze-gtk`, `kde-gtk-config` for live reload, `plasma-workspace` and `plasma-integration` for Qt with `QT_QPA_PLATFORMTHEME=kde`); that sway must pass `XDG_CURRENT_DESKTOP` to the systemd user session, as the portal steps already need; the `kded6` behaviour found.
  - `themed/API.md`: the `apps` key of `choose`, the `apps` and `apps_notes` reply keys with every note text, the `choice` file's new key, the files and settings written, the order of an update, the save files and the flip marker in the state folder, the `org.gtk.Settings` name.
  - `themed/README.md` and `theme-panel/README.md`: the switch, the key `O`, the note line, the hidden switch against an older `themed`.
  - A new picker screenshot showing the switch, taken off screen with built-in schemes only.
- [ ] **Step 2: Check** every link and anchor in the changed files resolves, and `grep -rn 'catppuccin\|mocha' README.md themed theme-panel` is still empty.
- [ ] **Step 3: Commit** `docs: other apps follow the theme`.
