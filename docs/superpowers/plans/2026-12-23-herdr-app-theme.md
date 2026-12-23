# The Herdr desktop app follows the rustop theme: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** With "Other apps follow" on, `themed` keeps one theme file for the Herdr desktop app up to date with the scheme in effect.

**Architecture:** One more pure generator beside the three in `themed/src/export/`, and one more file written in `update`. Nothing else: no command, no setting, no new thread.

**Tech Stack:** Rust 2024, `themed` (`rustop_theme::Palette`, `serde_json` for the output), the export module as it stands on `main`.

**Spec:** [docs/superpowers/specs/2026-12-23-herdr-app-theme-design.md](../specs/2026-12-23-herdr-app-theme-design.md). Evidence: [the trial with the real app](../research/2026-12-23-herdr-app-theme-trial.md) ("What an exporter must write", "Traps", "How it was run").

## Global Constraints

- The file is `CONFIG/herdr-app/themes/rustop.json`, written only when the folder `CONFIG/herdr-app/themes` exists. `themed` never creates that folder or its parent.
- It is written with `files::write` (compare, then replace by rename) and never removed, not by `restore` either.
- Its top-level keys are exactly `background`, `foreground`, `selection`, `cursor`, `ansi`, `colors`. One unknown top-level key makes the app reject the file. Every colour is `#rrggbb`, lower case.
- Colours come only from `rustop_theme::Palette` roles. No colour literal.
- A change of this file alone never runs the GTK reload or the Firefox nudge, and is not an error when the folder is missing: no note, no log line.
- Like the rest of an update it happens only in a sway session.
- No command is sent to the Herdr app and no other file of it is written.
- **The live desktop.** The user's real Herdr app and its `herdr-core` server (which holds their live terminals and coding agents) are running on this machine, as are a real `themed`, portal and sway; the shell has the live session's environment. Unit tests use the in-crate fake and temp folders only. Never run `herdr-app`, `herdr-core`, `hc`, `herdr`, `themed` or `theme-panel` with the inherited environment; anything that draws runs on `statusbar/scripts/headless` with its own directories; D-Bus only on a private bus; never write under the real `~/.config`, `~/.local` or `~/.cache`; stop only your own processes, by pid, and never a `herdr-core` whose command line or environment lacks your scratch path.
- Commits on the work branch, files staged by name, never pushed.

## Review Focus

1. A machine without the Herdr app: nothing is created, nothing is noted. → Task 1.
2. The app's strict parser: a 17th `ansi` entry, an upper-case hex, an extra key or a 3-digit colour would silently drop the user's window to the built-in theme. → Task 1 (exact-shape test).
3. A scheme whose `faint` is almost the background: bright black (ANSI 8) must still be visible on the terminal background, since shells print comments and suggestions in it. → Task 1.
4. The first update after an upgrade, when only this file is new: no reload, no nudge, no wait. → Task 1.
5. The real app with a real scheme change through `themed`. → Task 2.

---

### Task 1: The generator and the write

**Files:**
- Create: `themed/src/export/herdr.rs`
- Modify: `themed/src/export/mod.rs` (`pub mod herdr;`), `themed/src/export/update.rs`

**Interfaces:**
- Consumes: `rustop_theme::{Palette, contrast, FLOOR}`; `export::on_fill`; `files::write`; `Paths.config`.
- Produces:
  - `herdr::FILE: &str = "herdr-app/themes/rustop.json"` (relative to `Paths.config`).
  - `herdr::json(p: &Palette) -> String`: the theme file's text, pretty-printed, deterministic (later compared byte for byte with the file on disk), ending in a newline.
  - In `update`, after the libadwaita file and before the GTK settings: when `p.config.join("herdr-app/themes")` is a directory, `files::write(&p.config.join(herdr::FILE), &herdr::json(palette))`; a write error becomes a note naming the path; the result is not added to `changed`.

- [ ] **Step 1: Write the failing tests**
  - `herdr::has_exactly_the_keys_the_app_accepts`: for every built-in scheme (`export::tests::builtins()`), the output parses with `serde_json`; the top-level keys are exactly `ansi`, `background`, `colors`, `cursor`, `foreground`, `selection`; `ansi` is an array of 16 strings; `colors` is an object whose keys are exactly `accent`, `accent_foreground`, `blocked`, `border`, `canvas`, `chrome`, `dim`, `done`, `foreground`, `idle`, `input`, `muted`, `popover`, `raised`, `ring`, `selected`, `solid`, `solid_foreground`, `surface`, `unknown`, `working`; every colour value matches `^#[0-9a-f]{6}$`.
  - `herdr::takes_the_palette_s_roles`: for one dark and one light built-in scheme: `background` = `bg`; `foreground` = `cursor` = `text`; `selection` = `raised`; `ansi[0]` = `bg`, `ansi[1]` = `red`, `[2]` `green`, `[3]` `yellow`, `[4]` `blue`, `[5]` `purple`, `[6]` `cyan`, `[7]` `text`; `ansi[9..=14]` equal `ansi[1..=6]`; `ansi[15]` = `strong`; `colors.accent` = `accent`; `colors.chrome` = `surface`; `colors.surface` = `colors.canvas` = `bg`.
  - `herdr::text_is_readable`: for every built-in scheme, `contrast >= FLOOR` for: `foreground` on `background`; `colors.foreground` on `colors.chrome`; `colors.muted` and `colors.dim` on `colors.surface` and on `colors.chrome`; `colors.accent_foreground` on `colors.accent`; `colors.solid_foreground` on `colors.solid`; each of `ansi[1..=6]` on `background`.
  - `herdr::bright_black_can_be_seen` (Review Focus 3): for every built-in scheme, `contrast(ansi[8], background) >= 2.0` and `ansi[8]` differs from `ansi[0]`. (2.0, not the 3.0 floor: it is the terminal's dim colour and must stay dimmer than text. If 2.0 cannot hold in every scheme with a palette role, use the dimmest role that does and say which.)
  - `herdr::is_deterministic_and_ends_with_a_newline`.
  - In `update.rs`, with the fake and temp folders:
    - `herdr_gets_its_theme_where_the_app_is_installed`: `CONFIG/herdr-app/themes` exists → after an update the file exists and equals `herdr::json(palette)`; a second update with the same palette leaves its modification time alone.
    - `no_herdr_folder_means_no_herdr_file` (Review Focus 1): without `CONFIG/herdr-app`, and with `CONFIG/herdr-app` but no `themes` inside: after an update neither folder nor file was created, and the notes hold nothing about Herdr.
    - `a_new_herdr_file_alone_reloads_nothing` (Review Focus 4): run one update; then create `CONFIG/herdr-app/themes`; run a second update with the same palette → the file is written, and the recorded log shows no `set`, no sleep, no reread call and no `plasma-apply-colorscheme`.
    - `restore_leaves_the_herdr_file`: after an update and a `restore`, the file is still there with its content.
    - `not_sway_writes_no_herdr_file`.
    - `an_unwritable_herdr_file_is_a_note_and_nothing_else`: a directory at the file's path → one note naming the path; the GTK steps run as usual.
- [ ] **Step 2: Run** `cd themed && cargo test --lib export` — expected: fails to compile (`herdr` missing).
- [ ] **Step 3: Implement.** `colors` values: `foreground`, `solid` = `text`; `surface`, `canvas` = `bg`; `chrome`, `popover` = `surface`; `raised`, `selected`, `border` = `raised`; `input` = `faint`; `accent`, `ring`, `done` = `accent`; `working` = `warn`; `blocked` = `error`; `accent_foreground` = `on_fill(p, accent)`; `solid_foreground` = `on_fill(p, text)`'s counterpart, that is whichever of `bg` and `strong` reads better on `text`; `muted` = `p.on(surface, subtle)`; `dim`, `idle`, `unknown` = `p.on(surface, dim)`. No `hover` key. `ansi[8]` = `faint`, or the dimmest role that passes `bright_black_can_be_seen`. Build the text with `serde_json` (`to_string_pretty` over a map with a fixed key order) or by hand; either way the order of keys is fixed.
- [ ] **Step 4: Run** `cargo test` in `themed/` five times in a row — expected: all pass each time. `cargo clippy --all-targets -- -D warnings`; `rustfmt --check --edition 2024` on the files touched; `cargo test` once in `theme-panel/`.
- [ ] **Step 5: Commit** `feat(themed): a theme file for the Herdr desktop app`.

### Task 2: The real app, and the documents

**Files:**
- Modify: `README.md`, `themed/API.md`

- [ ] **Step 1: See it with the real app, off screen.** Rebuild the trial's isolated setup exactly as its report's "How it was run" and "Isolation proof" describe (own `HOME`, `XDG_*`, `HERDR_APP_HOME`, a private runtime directory that is not `/run/user/$UID`, a copy of `herdr-core`, `"telemetry": false` in the scratch `settings.json`, the headless sway, a private bus), and prove the isolation before starting the app: through the wrapper `herdr-app status` reports no window. Then start `themed` from this branch with the same scratch folders (its `XDG_CONFIG_HOME` must be the folder whose `herdr-app` the test app uses as its home), stub `systemctl` (prints `XDG_CURRENT_DESKTOP=sway`), stub `gsettings` and stub `plasma-apply-colorscheme` first on its `PATH` (as `themed/tests/daemon.rs` builds them), and turn the switch on with `{"choose":{"apps":true}}`. In the app: `herdr-app do app.theme '{"name":"rustop"}'` once (through the wrapper). Then, with `{"set":"<scheme id>"}` requests to `themed`: a dark scheme, another dark scheme, a light scheme, back. After each, `herdr-app shot` and sample: terminal background and text against the scheme's `bg` and `text`, the sidebar against `surface`, the accent. Expected: each change shows within 1 s with no other action; `herdr-app status` shows no error; the theme file is byte-identical to `herdr::json` of that scheme. Then turn the switch off: the file stays and the window keeps its colours. Look at two shots yourself (a dark and the light one) for unreadable text in the sidebar, the tab bar and a terminal printing the 16 colours and a dim (`\e[2m`) and a bright-black line.
- [ ] **Step 2: Fix what the run shows** to be a defect of Task 1 (a role that reads badly in the real window), with the test adjusted first; anything that is the app's own limit goes into the documents.
- [ ] **Step 3: Documents**, each statement checked against the code: in `README.md`, the parts table under "Other apps follow" gains a row for the Herdr desktop app (needs: the app installed, that is the folder `~/.config/herdr-app/themes`; note when missing: none), and the text around it gains: pick **rustop** once in Herdr's theme menu; the terminal panes follow too; turning the switch off leaves the last colours in Herdr; the terminal app `herdr` is not covered. In `themed/API.md`, the list of files an update writes gains `~/.config/herdr-app/themes/rustop.json` with its rule (only where the folder exists; replaced by rename; never removed; not part of what triggers the reload).
- [ ] **Step 4: Whole repository,** with scratch `XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME` exported and `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent`: `make -k build` and `make -k test`, both exit 0 (last recorded: 1158 passed, 0 failed, 68 ignored). Check the links in the changed documents. Then stop everything you started by pid and confirm: the user's `herdr-app` and three `herdr-core` processes have the start times they had before; the real `~/.config/herdr-app/themes` holds only `atom-one-dark.json` and `win98.json`; nothing of yours runs.
- [ ] **Step 5: Commit** `docs: the Herdr desktop app follows the theme` (and any fix from Step 2 as `fix(themed): …`).
