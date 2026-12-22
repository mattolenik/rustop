# wifi-panel Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Wi-Fi popup widget (`wifi-panel`) opened from the yambar network item: network list, connect (with inline password), live status, details card, Forget, radio toggle, rescan, nmtui link.

**Architecture:** Rust + eframe app in the `sway-widget` pattern. Pure modules parse `nmcli -t` / `iw` text and decide connect/cleanup rules; a worker thread runs every command (built as data, so tests can prove no password reaches argv); a monitor thread runs `nmcli monitor` and turns its lines into debounced refreshes. The UI only renders snapshots and sends requests.

**Tech Stack:** Rust 2024, `eframe = "0.37"` (default features), `libc`; system `nmcli` (NetworkManager 1.58), `iw`.

**Spec:** `docs/superpowers/specs/2026-12-01-wifi-panel-design.md` (approved). Also follow `~/.claude/skills/sway-widget/SKILL.md`; templates are in `~/.claude/skills/sway-widget/assets/`. Reference apps: `~/widgets/fantical` (popup, `spawn_worker` in `src/ui.rs`) and `~/widgets/activity-monitor`.

## Global Constraints

- Rust 2024, `eframe = "0.37"` default backend/features; only `libc` beyond that (any other crate needs a reason in the commit message).
- App id `me.olenik.wifi-panel`, window title `Wi-Fi`, binary `wifi-panel`, lock `$XDG_RUNTIME_DIR/wifi-panel.lock`; a second launch exits 0 silently.
- Catppuccin Mocha via `theme.rs`, MesloLGM Nerd Font; `style.visuals.text_cursor.blink = false`.
- Idle ≈ 0 % CPU: no `request_repaint_after`; repaint only on input or worker replies.
- Never block the UI thread; all `nmcli`/`iw` runs happen on the worker.
- **A password never appears in any process's argv.** Passwords travel only on a child's stdin.
- **A failed first connect deletes only the profile created for that attempt; a saved profile is never deleted or left worse** (failed password update restores the previous secret).
- Never panic on command output or user input; unknown lines are skipped.
- Signal icon thresholds: ≥75 `󰤨` (U+F0928), ≥50 `󰤥` (U+F0925), ≥25 `󰤢` (U+F0922), else `󰤟` (U+F091F); lock `󰌾` (U+F033E); rescan `󰑐` (U+F0450); settings `󰒓` (U+F0493).
- Install: `cargo install --path . --root ~/.local`; scripts with `install -m755` to `~/.local/bin`.
- Dotfiles: re-read before editing, change only needed lines, never stash/checkout/restore, **don't commit dotfiles**.

## Review Focus

1. SSIDs containing `:`, `\`, spaces or non-ASCII must list, connect and forget correctly (nmcli escapes `:`/`\` in `-t` output). → Task 2 fixture test `ssid_with_escapes`.
2. Passwords with spaces (leading/trailing), `#`, quotes or non-ASCII must reach NetworkManager unchanged through the editor's stdin; a newline can't be represented, so the UI rejects it. → Task 4 live test `psk_roundtrip_tricky` + UI rule in Task 7.
3. No Wi-Fi device, radio off, or NetworkManager not running: the popup shows a one-line state ("No Wi-Fi device", "Wi-Fi is off", "NetworkManager isn't running") instead of an empty list or a panic. → Task 2 `snapshot_without_device`, Task 6 `run_reports_spawn_failure`.
4. Closing the popup while a first connect is in flight must still clean up a failed attempt. → Task 5 `attempt_guard_cleans_up_on_drop`; Task 6 runs the connect under that guard and `App::on_exit` joins the worker (bounded by `nmcli --wait 30`).
5. Enterprise (802.1X) and WEP networks: clicking them shows "Use Network settings for this network" instead of a password field that can't work. → Task 5 `key_mgmt_for_security`.

---

## File Structure

```
wifi-panel/
  Cargo.toml                 template
  src/main.rs                template: lock + window options (380×H)
  src/lock.rs                template verbatim
  src/theme.rs               template; keep BASE MANTLE SURFACE0 SURFACE1 OVERLAY0 TEXT BLUE YELLOW RED GREEN only if used
  src/terse.rs               nmcli -t line splitting/unescaping
  src/nm.rs                  parse nmcli outputs → Ap, SavedProfile, DeviceInfo, radio, wifi device
  src/iw.rs                  parse `iw dev <d> link` → LinkInfo
  src/model.rs               Network, dedupe/sort, icon/band helpers, Snapshot
  src/cmd.rs                 NmCmd builders + runner
  src/connect.rs             connect plan, error classification, Attempt guard + cleanup rules
  src/worker.rs              Req/Reply, worker thread, monitor thread, debounce
  src/ui.rs                  App: list, header, status, password field, details, forget confirm, Escape
  src/testdata/*.txt         recorded real outputs (fixtures)
  scripts/wifi-panel-toggle  from assets/toggle-popup.sh
```

---

### Task 1: Scaffold and an empty window

**Files:** Create `Cargo.toml`, `src/main.rs`, `src/lock.rs`, `src/theme.rs`, `src/ui.rs`, `scripts/wifi-panel-toggle` (repo, `.gitignore` and spec already exist).

**Interfaces:**
- Produces: `ui::App::new(cc: &eframe::CreationContext) -> App` implementing `eframe::App`; `theme::apply(&egui::Context)`.

- [ ] **Step 1:** Copy the templates, replacing `__NAME__` → `wifi-panel`, `__TITLE__` → `Wi-Fi`. Initial size `[380.0, 420.0]` (Task 8 sets the final height). `App` draws a header "Wi-Fi" and "Loading…" and calls `theme::apply` once.
- [ ] **Step 2:** Run `cargo build` and `cargo clippy --all-targets`. Expected: no warnings. Delete any unused palette constants.
- [ ] **Step 3:** Launch `timeout 5 cargo run --release`. Expected: exits by timeout with no panic output. A second concurrent launch exits immediately with status 0.
- [ ] **Step 4:** Commit `feat: scaffold wifi-panel window`.

### Task 2: nmcli parsing

**Files:** Create `src/terse.rs`, `src/nm.rs`, `src/testdata/` fixtures.

**Interfaces:**
- Produces:
  - `terse::split(line: &str) -> Vec<String>`: split on unescaped `:`, unescape `\:` and `\\`.
  - `nm::Ap { ssid: String, bssid: String, freq_mhz: u32, chan: u32, signal: u8, security: String, in_use: bool }`
  - `nm::parse_wifi_list(out: &str) -> Vec<Ap>`, for fields `IN-USE,SSID,BSSID,FREQ,CHAN,SIGNAL,SECURITY` (FREQ like `5220 MHz`; empty SSIDs dropped; bad numbers → line skipped).
  - `nm::SavedProfile { name: String, uuid: String, timestamp: u64, ssid: String }`
  - `nm::parse_connections(out: &str) -> Vec<(String /*name*/, String /*uuid*/, u64 /*timestamp*/)>`, for `NAME,UUID,TYPE,TIMESTAMP`, keeping only TYPE `802-11-wireless`.
  - `nm::wifi_device(out: &str) -> Option<String>`, from `DEVICE,TYPE`: the first with TYPE `wifi`.
  - `nm::parse_radio(out: &str) -> Option<bool>`, from `nmcli -t -f WIFI radio` (`enabled`/`disabled`).
  - `nm::DeviceInfo { ipv4: Option<String>, gateway: Option<String>, dns: Vec<String>, ipv6: Vec<String> }`
  - `nm::parse_device_show(out: &str) -> DeviceInfo`, from `nmcli -t device show <dev>`: IP4.ADDRESS[1], IP4.GATEWAY, IP4.DNS[n], IP6.ADDRESS[n] with `fe80::` dropped.

- [ ] **Step 1: Record fixtures** from the live system into `src/testdata/`: `wifi_list.txt` (`nmcli -t -f IN-USE,SSID,BSSID,FREQ,CHAN,SIGNAL,SECURITY device wifi list --rescan no`), `connections.txt`, `devices.txt`, `device_show.txt`, `radio.txt`. Add a hand-made `wifi_list_escapes.txt` with SSIDs `a\:b`, `back\\slash`, `café net` (spaces, non-ASCII) and an empty SSID.
- [ ] **Step 2: Write failing tests** in `nm.rs` and `terse.rs` (`include_str!` the fixtures):
  - `split_unescapes`: `split(r"*:x\:y:72\:CF:5")` == `["*", "x:y", "72:CF", "5"]`; `split(r"a\\:b")` == `["a\\", "b"]`.
  - `parses_live_list`: non-empty; exactly one `in_use`; every `freq_mhz > 2000`.
  - `ssid_with_escapes`: the escapes fixture yields SSIDs `a:b`, `back\slash`, `café net`, and no empty SSID.
  - `connections_keep_wifi_only`: no loopback/ethernet entries; the live `Lakeside` profile is present.
  - `device_show_fields`: ipv4 `Some`, gateway `Some`, no `fe80::` in ipv6.
  - `snapshot_without_device`: `wifi_device("lo:loopback\nenp4s0:ethernet\n")` == `None`.
  - `radio_states`: `parse_radio("enabled\n") == Some(true)`, `"disabled"` → `Some(false)`, `""` → `None`.
- [ ] **Step 3:** Run `cargo test`. Expected: FAIL (unresolved functions).
- [ ] **Step 4:** Implement the functions above.
- [ ] **Step 5:** Run `cargo test`. Expected: PASS. `cargo clippy --all-targets` clean.
- [ ] **Step 6:** Commit `feat: parse nmcli terse output`.

### Task 3: iw link parsing and the network model

**Files:** Create `src/iw.rs`, `src/model.rs`, `src/testdata/iw_link.txt` (live `iw dev wlan0 link`), `src/testdata/iw_not_connected.txt` (`Not connected.`).

**Interfaces:**
- Consumes: `nm::Ap`, `nm::SavedProfile`, `nm::DeviceInfo` (Task 2).
- Produces:
  - `iw::LinkInfo { dbm: Option<i32>, rx: Option<String>, tx: Option<String> }`; `iw::parse_link(out: &str) -> LinkInfo`. rx/tx keep the number and unit only (`"130.0 MBit/s"`).
  - `model::Network { ssid: String, signal: u8, security: String, freq_mhz: u32, chan: u32, current: bool, saved: Option<SavedProfile> }` with `fn secured(&self) -> bool` (security not empty and not `--`).
  - `model::networks(aps: &[Ap], saved: &[SavedProfile]) -> Vec<Network>`: one row per SSID; the current row uses the `in_use` AP; others use their strongest; security/freq/chan come from the chosen AP; current first, then signal descending, ties by SSID.
  - `model::pick_saved(saved: &[SavedProfile], ssid: &str) -> Option<SavedProfile>`: the highest `timestamp` among profiles with that SSID.
  - `model::signal_icon(signal: u8) -> &'static str` (thresholds in Global Constraints); `model::band(freq_mhz: u32) -> &'static str` (`2.4 GHz` < 3000, `5 GHz` < 5925, else `6 GHz`).
  - `model::Snapshot { device: Option<String>, radio: Option<bool>, networks: Vec<Network>, details: Option<Details> }`, `model::Details { info: DeviceInfo, link: LinkInfo }`.

- [ ] **Step 1: Write failing tests:**
  - `link_fields`: the live fixture has `dbm == Some(negative)` and `rx`/`tx` ending in `/s`; `iw_not_connected` → all `None`.
  - `current_uses_in_use_ap`: APs `Lakeside` (2452 MHz, 70, not in use) and `Lakeside` (5220 MHz, 45, in use) → one row, `signal == 45`, `freq_mhz == 5220`, `current`.
  - `others_use_strongest`: two non-current APs of one SSID (30 and 60) → `signal == 60`.
  - `sort_order`: current first, even when weakest; then by signal descending.
  - `pick_saved_latest`: two profiles for one SSID, timestamps 10 and 20 → the 20 one.
  - `icons_and_bands`: `signal_icon(75)`, `(74)`, `(25)`, `(0)` give the four icons; `band(2452) == "2.4 GHz"`, `band(5220) == "5 GHz"`, `band(5955) == "6 GHz"`.
- [ ] **Step 2:** Run `cargo test`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test` and clippy. Expected: PASS, clean.
- [ ] **Step 5:** Commit `feat: iw link parsing and network model`.

### Task 4: Commands as data, runner, and the stdin password mechanism

**Files:** Create `src/cmd.rs`.

**Interfaces:**
- Produces:
  - `cmd::NmCmd { program: &'static str, args: Vec<String>, stdin: Option<String> }`
  - Builders (all `program = "nmcli"` unless noted; `uuid`-based wherever a profile exists):
    - reads: `wifi_list(rescan: bool)` (`-t -f IN-USE,SSID,BSSID,FREQ,CHAN,SIGNAL,SECURITY device wifi list --rescan yes|no`), `connections()`, `devices()`, `radio()`, `device_show(dev)`, `profile_ssid(uuid)` (`-t -g 802-11-wireless.ssid connection show uuid <u>`), `get_psk(uuid)` (`-s -g 802-11-wireless-security.psk connection show uuid <u>`), `iw_link(dev)` (`program = "iw"`).
    - actions: `up(uuid)` (`--wait 30 connection up uuid <u>`), `connect_open(dev, ssid)` (`--wait 30 device wifi connect <ssid> ifname <dev>`), `add_profile(dev, ssid, key_mgmt)` (`connection add type wifi ifname <dev> con-name <ssid> ssid <ssid> wifi-sec.key-mgmt <km> connection.autoconnect no`; the new UUID comes from its success line via `parse_added_uuid`), `set_autoconnect(uuid, on)` (`connection modify uuid <u> connection.autoconnect yes|no`), `set_psk(uuid, pw)` (`connection edit uuid <u>`, stdin `set 802-11-wireless-security.psk <pw>\nsave persistent\nquit\n`), `delete(uuid)`, `disconnect(dev)`, `set_radio(on)`, `rescan(dev)`.
  - `cmd::run(c: &NmCmd) -> Result<String, String>`: stdout on success; on non-zero exit or spawn failure, a one-line error (nmcli's stderr, trimmed, `Error: ` prefix removed; spawn failure → "NetworkManager isn't running" if `nmcli` exits with "could not be found"/connection-refused text, else the io error).
  - `cmd::parse_added_uuid(out: &str) -> Option<String>`.

- [ ] **Step 1: Write failing tests:**
  - `password_never_in_args`: for `set_psk("u", "s3cret pw")`, `args` contains no string containing `s3cret`, and `stdin` contains `s3cret pw`. Also assert this for every builder that takes text, with the password `s3cret`.
  - `added_uuid`: `parse_added_uuid("Connection 'x' (0f8b5c32-1111-2222-3333-444455556666) successfully added.\n")` == that UUID.
  - `run_reports_spawn_failure`: `run(&NmCmd { program: "/nonexistent/nmcli", args: vec![], stdin: None })` is `Err` and doesn't panic.
  - `#[ignore] psk_roundtrip_tricky` (live, run by hand): `add_profile` with ssid `wifi-panel-test-<pid>`, key_mgmt `wpa-psk`. Then for each of `"  lead and trail  "`, `"has # hash"`, `"q\"uote's"`, `"pässwörd"`: `set_psk`, `get_psk` equals it exactly. Always `delete` at the end, even on failure (guard).
- [ ] **Step 2:** Run `cargo test`. Expected: FAIL.
- [ ] **Step 3:** Implement builders and `run` (`std::process::Command`, stdin piped and written then closed when `Some`).
- [ ] **Step 4:** Run `cargo test` (PASS) and `cargo test -- --ignored psk_roundtrip_tricky` (PASS). **If the round trip fails for any value, stop and report the exact output; don't switch mechanisms on your own** (the spec requires passwords via stdin only).
- [ ] **Step 5:** Commit `feat: nmcli commands with passwords on stdin only`.

### Task 5: Connect rules and the attempt guard

**Files:** Create `src/connect.rs`.

**Interfaces:**
- Consumes: `model::Network`, `cmd::*`.
- Produces:
  - `connect::KeyMgmt { Open, Psk, Sae, Unsupported }`; `connect::key_mgmt_for_security(sec: &str) -> KeyMgmt`.
  - `connect::Plan { Up { uuid }, ConnectOpen, AskPassword { new_profile: bool }, Unsupported }`; `connect::plan(net: &Network) -> Plan` (saved → `Up`; open → `ConnectOpen`; PSK/SAE → `AskPassword { new_profile: true }`; else `Unsupported`).
  - `connect::is_secret_failure(err: &str) -> bool`.
  - `connect::Attempt` (guard): `Attempt::new_profile(uuid) / Attempt::update(uuid, old_psk: Option<String>)`; `fn succeed(self)` disarms; `Drop` without `succeed` runs `cleanup(&self)`: delete the new profile, or restore `old_psk` via `set_psk` (if `None`, nothing). Cleanup goes through an injectable `fn(&NmCmd) -> Result<String,String>` so tests can record calls.

- [ ] **Step 1: Write failing tests:**
  - `key_mgmt_for_security`: `"WPA3"` → `Sae`; `"WPA2 WPA3"`, `"WPA2"`, `"WPA1 WPA2"` → `Psk`; `""`, `"--"` → `Open`; `"WEP"`, `"WPA2 802.1X"` → `Unsupported`.
  - `plan_cases`: saved → `Up` with the picked UUID; open unsaved → `ConnectOpen`; WPA3 unsaved → `AskPassword { new_profile: true }`; 802.1X → `Unsupported`.
  - `secret_failure_detection`: true for nmcli texts containing `Secrets were required` and `802-11-wireless-security.psk`, and for a `(7) Secrets were required, but not provided` line; false for `No network with SSID`.
  - `attempt_guard_cleans_up_on_drop`: a dropped `new_profile("u1")` records exactly one `delete("u1")` call; a dropped `update("u2", Some("old"))` records one `set_psk("u2","old")` and **no** delete; `update("u3", None)` records nothing; any guard after `succeed()` records nothing.
- [ ] **Step 2:** Run `cargo test`. Expected: FAIL.
- [ ] **Step 3:** Implement. The connect sequences, run by the worker in Task 6:
  - new secured: `add_profile` (key_mgmt from security; created with autoconnect off) → guard `new_profile` → `set_psk` → `up` → `set_autoconnect(uuid, true)` → `succeed`.
  - saved fails with `is_secret_failure` → UI asks for a password (`AskPassword { new_profile: false }`) → `get_psk` (old) → guard `update` → `set_psk` → `up` → `succeed`.
- [ ] **Step 4:** Run `cargo test` and clippy. Expected: PASS, clean.
- [ ] **Step 5:** Commit `feat: connect rules and cleanup guard`.

### Task 6: Worker, monitor and snapshots

**Files:** Create `src/worker.rs`.

**Interfaces:**
- Consumes: `cmd`, `nm`, `iw`, `model`, `connect`.
- Produces:
  - `worker::Req { Refresh, Rescan, Connect { ssid: String }, Password { ssid: String, password: String }, Disconnect, Forget { uuid: String }, Radio(bool) }`
  - `worker::Reply { Snapshot(model::Snapshot), Busy(String) /*status text*/, Done(Result<String, String>), NeedPassword { ssid: String, retry_saved: bool, error: Option<String> }, Unsupported { ssid: String } }`
  - `worker::spawn(ctx: egui::Context) -> Handle` where `Handle { tx: Sender<Req>, rx: Receiver<Reply>, join: JoinHandle<()>, monitor: Option<std::process::Child> }`; `Handle::shutdown(self)` kills the monitor child, drops `tx`, joins the worker.
  - `worker::snapshot() -> model::Snapshot` (runs devices → radio → wifi list (`--rescan no`) → connections → per-profile SSID → device_show + iw_link for the current network).
  - `worker::Debounce` (pure, trailing edge, 300 ms): `fn hit(&mut self, now: Instant)` records a pending refresh at `now`; `fn take_due(&mut self, now: Instant) -> bool` is true once when a refresh is pending and `now - last_hit >= 300 ms`, and clears it.

- [ ] **Step 1: Write failing tests:**
  - `debounce_coalesces`: hits at t=0, 50, 100, 250 ms → `take_due(540 ms)` false, `take_due(550 ms)` true, `take_due(600 ms)` false; no hits → `take_due` always false.
  - `#[ignore] live_snapshot_matches_nmcli`: `snapshot()` lists the same SSID set as `nmcli -t -f SSID device wifi list --rescan no` (non-empty, deduped); `details` is `Some` with `dbm` `Some` when connected.
- [ ] **Step 2:** Run `cargo test`. Expected: FAIL.
- [ ] **Step 3:** Implement:
  - Worker loop like fantical's `spawn_worker`: drain queued requests; several `Refresh`es coalesce into one; actions run in order, each followed by a refresh. Send `Busy("Connecting to X…")` before connect, `Busy("Scanning…")` before rescan, then `Done`/`NeedPassword`/`Unsupported`, then `Snapshot`. `ctx.request_repaint()` after each send.
  - Open behaviour: the first request is `Refresh` (cached list), then the worker queues one `Rescan` itself.
  - Monitor thread: `nmcli monitor` with piped stdout, null stdin/stderr; each line → debounce → `Refresh`. On EOF the thread ends (no restart).
  - Failure paths never panic: any `run` error becomes `Done(Err(text))`.
- [ ] **Step 4:** Run `cargo test` (PASS) and `cargo test -- --ignored live_snapshot_matches_nmcli` (PASS).
- [ ] **Step 5:** Commit `feat: worker, nmcli monitor and snapshots`.

### Task 7: UI

**Files:** Modify `src/ui.rs`.

**Interfaces:**
- Consumes: `worker::{spawn, Handle, Req, Reply}`, `model::{Snapshot, Network, signal_icon, band}`.
- Produces: `ui::View { List, Details { ssid: String }, ConfirmForget { ssid: String, uuid: String } }`; `ui::escape(view: &View, field_text: &str, field_open: bool) -> EscapeAction { ClearField, CloseField, Back, Close }` (pure); `ui::should_refocus_refresh(last: Option<Instant>, now: Instant) -> bool` (≥ 10 s or never); `ui::password_ok(pw: &str) -> bool` (non-empty, no `\n`/`\r`).

- [ ] **Step 1: Write failing tests:**
  - `escape_levels`: field with text → `ClearField`; empty open field → `CloseField`; `Details` → `Back`; `ConfirmForget` → `Back`; `List` with no field → `Close`.
  - `refocus_rate_limit`: `None` → true; 9 s ago → false; 10 s ago → true.
  - `password_rules`: `""` false, `"a\nb"` false, `"  x  "` true.
- [ ] **Step 2:** Run `cargo test`. Expected: FAIL.
- [ ] **Step 3:** Implement the layout and interactions in the spec ("Layout", "Interactions", "Details card"):
  - Header: title, rescan button (spinner while `Busy("Scanning…")`), radio switch.
  - Rows as specified; current in `BLUE` with ✓; saved marker dim. Left click: current → `Details`; other → `Req::Connect`. Right click on saved → `Details`.
  - Inline password field under the row on `NeedPassword`, focused; Enter sends `Req::Password` if `password_ok`; error text under the field in `RED`, text kept and selected.
  - Details card fields and Disconnect / Forget (Forget → `ConfirmForget` inline; confirm sends `Req::Forget`).
  - State lines: no device / radio off / NetworkManager not running / "Use Network settings for this network" (on `Unsupported`).
  - Status line from `Busy`/`Done`; footer "󰒓 Network settings" → spawn `ghostty --class=me.olenik.nmtui -e nmtui` detached (null stdio).
  - Escape via `escape(...)`; `Close` → `ctx.send_viewport_cmd(ViewportCommand::Close)`. Refocus (`ctx.input(|i| i.focused)` false→true) → `Req::Refresh` when `should_refocus_refresh`.
  - `on_exit` → `Handle::shutdown`.
- [ ] **Step 4:** Run `cargo test`, `cargo clippy --all-targets`, `cargo build --release`. Expected: PASS, clean.
- [ ] **Step 5:** Launch `timeout 8 target/release/wifi-panel` and log time to first frame (stderr timestamp from `main` to the first `update`). Expected: no panic, first frame < 150 ms. Then check idle CPU while open: `top -b -n 3 -d 2 -p $(pgrep -x wifi-panel)` → about 0 %.
- [ ] **Step 6:** Commit `feat: wifi-panel UI`.

### Task 8: Install and desktop wiring

**Files:** Modify `~/.dotfiles/config/sway/config`, `~/.dotfiles/config/yambar/sway.yml`, `~/.dotfiles/config/yambar/config.yml`, `~/.dotfiles/docs/linux-desktop/README.md`; delete `~/.dotfiles/config/rofi/scripts/wifimenu.sh` and the `~/.config/rofi/scripts/wifimenu.sh` symlink; finalize `src/main.rs` height.

- [ ] **Step 1:** Measure: `grim -g "3200,0 1920x48"` of the bar; find the network item's right edge x. Popup X = that edge − 380 (keep ≥ 0 and ≤ 5120 − 380 − 10). H = header + 8 rows + status + footer (from the UI's row height). Set `with_inner_size([380.0, H])`.
- [ ] **Step 2:** Install: `cargo install --path . --root ~/.local` and `install -m755 scripts/wifi-panel-toggle ~/.local/bin/`.
- [ ] **Step 3:** Dotfiles (re-read each file first):
  - sway: next to the other popup rules, `# shortcut: fixed position for the single 5120x1440 output` then `for_window [app_id="me.olenik.wifi-panel"] floating enable, sticky enable, resize set 380 H, move position X 0`. Reword the nmtui rule's comment to "opened from wifi-panel's Network settings".
  - yambar (both files): the network map's `on-click` → `/home/matt/.local/bin/wifi-panel-toggle`.
  - Remove `wifimenu.sh` (repo file and live symlink). README: replace its three rows (file table, rofi table "Wi-Fi menu", bar table "Click: rofi Wi-Fi menu") with the widget: bar click → wifi-panel popup, window rule row, short behaviour summary.
- [ ] **Step 4:** Validate: `sway -C -c ~/.dotfiles/config/sway/config`; `yambar -C -c` on both files. Expected: silent success.
- [ ] **Step 5:** Apply: `swaymsg reload`; `pkill -x yambar`; wait until `pgrep -x yambar` is empty; `swaymsg exec 'yambar -c ~/.config/yambar/sway.yml'`; confirm `pgrep -x yambar`.
- [ ] **Step 6:** Brief launch through the toggle (`wifi-panel-toggle`, wait 2 s, `wifi-panel-toggle` again). Expected: opens then closes; `pgrep -x wifi-panel` empty afterwards.
- [ ] **Step 7:** Commit in the widget repo: `feat: install script and sway/yambar wiring notes` (README of the widget repo: what it is, build/install). Dotfiles stay uncommitted.
- [ ] **Step 8:** Hand-off checklist for Matt (not claimed as done): popup position under the network item; list looks right and scrolls; current network in blue with ✓; details card values against `nmcli`/`iw`; Disconnect then reconnect Lakeside; radio off/on; rescan spinner; Escape levels; Forget confirm (on a throwaway network); a real join of a new secured network including a wrong password first; a saved network with a changed password, if one can be arranged.
