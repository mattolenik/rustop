# wifi-panel — Design

Date: 2026-12-01
Status: approved 2026-12-01

## Intent

A Wi-Fi popup for Matt's Linux desktop (sway on Wayland), opened by clicking the
network item on yambar. It replaces the rofi menu `~/.dotfiles/config/rofi/scripts/wifimenu.sh`.

**Why:** Matt wants his desktop tools to follow one pattern: light, purpose-made
widget programs like `~/widgets/activity-monitor` and `~/widgets/fantical` (Rust +
eframe, built per the `sway-widget` skill). This is that pattern applied to the
network menu. It is not about adding network features for their own sake. (Side
benefit: rofi 2.1.1's Wayland backend ignores mouse clicks, so the rofi menu is
keyboard-only today.)

Scope chosen by Matt: **"option 2"**, which is the rofi menu's Wi-Fi picker plus a
details card for the current connection and a Forget action for saved networks.

## Goals

- Open quickly from the yambar network item as a floating popup. Close with Escape or
  a second click.
- List visible Wi-Fi networks: one row per network name, signal icon, lock for
  secured ones, with the current network first and marked.
- Connect with a click. Saved networks connect directly. A new secured network asks
  for its password inline. Open networks just connect.
- Show progress and the result live ("Connecting…", "Connected", errors) in the popup.
- Details card for the current connection: band/channel, signal (% and dBm), link
  speed, security, IPv4 / gateway / DNS, IPv6. Actions: Disconnect, Forget.
- Forget any saved network.
- Wi-Fi radio on/off, Rescan, and a "Network settings" link that opens `nmtui` (as the
  rofi menu does today).

## Non-goals

- Ethernet, VPN, hidden networks, enterprise Wi-Fi (802.1X / PEAP / EAP), static IP or
  other connection editing. These stay in `nmtui` (via the settings link).
- Talking to NetworkManager over D-Bus (decided: approach 1 below).
- Notifications (mako). Status is shown in the popup only.
- A sway keybinding. It opens from the bar only, unless Matt asks for one later.
- Multiple Wi-Fi adapters. The first Wi-Fi device NetworkManager reports is used.

## Anti-goals (failures even if it "works")

- **The password on a command line.** The rofi script passes it as an `nmcli`
  argument, where any local process can read it from the process list. The widget
  must never put a password in argv.
- **Showing a state that isn't true:** "Connected" when it isn't, or a network marked
  current that isn't.
- **Leaving junk behind:** a failed first connect must not leave a half-made saved
  profile.
- **Freezing the window** while `nmcli` works. Connects take seconds and scans take
  about 3 s.
- **Slow to appear.**
- **Burning CPU while open and idle.**

## Constraints

- Everything in the `sway-widget` skill applies: Rust 2024, `eframe = "0.37"`
  default features, `libc` only beyond that, Catppuccin Mocha + MesloLGM Nerd Font,
  single instance via `flock`, app id `me.olenik.wifi-panel`, near-zero idle CPU,
  one worker thread for slow work, first frame immediately, install to
  `~/.local/bin`.
- Data comes from `nmcli` (NetworkManager 1.58) and, for link details only, `iw`. Both
  are installed. No new system packages.
- `nmcli -t` output escapes `:` and `\` with a backslash. BSSIDs contain escaped
  colons, e.g. `02\:00\:00\:00\:10\:21`.
- One network name can appear several times, for example "Lakeside" is broadcast on
  2.4 GHz (signal 70) and 5 GHz (signal 45, currently in use).
- Single 5120×1440 output; yambar's exclusive zone is 48 px.
- `nmcli general permissions` (checked): Matt's user may modify system connections,
  toggle Wi-Fi, control the network and scan with no polkit prompt, so adding
  profiles and connecting needs no authentication agent. No secret agent (nm-applet)
  runs, so nothing else will ever prompt for a password; the widget must.
- Test fixtures come from real recorded `nmcli`/`iw` output, not from the examples
  in this document.

## Approaches considered

How the widget stays current (Matt picked **1**):

1. **nmcli commands, plus `nmcli monitor` running while the popup is open.** A worker
   runs nmcli for reads and actions. A long-running `nmcli monitor` child prints a
   line whenever state changes, so the UI updates on its own, without polling.
   Trade-off: one child process to manage while open.
2. nmcli commands only, refreshed on open, refocus and after actions. Simpler, but
   connection progress and outside changes only show when you return.
3. NetworkManager's D-Bus API directly (`zbus`). Fastest and typed, but a large
   dependency tree, against the minimal-dependency rule, and nmcli already does it.

## The design

### Window and launch

- Floating popup, sway rule
  `for_window [app_id="me.olenik.wifi-panel"] floating enable, sticky enable, resize set 380 H, move position X 0`.
  X right-aligns the popup under the bar's network item. The item sits left of the CPU
  readout, and its width varies with the SSID, so the builder measures it once from a
  screenshot. Mark it with a `shortcut:` comment naming the single-output limit.
  H fits about 8 network rows plus header and footer.
- `scripts/wifi-panel-toggle` from the skill's `toggle-popup.sh`: open → kill, else launch.
- yambar: the network module's `on-click` in both `config/yambar/sway.yml` and
  `config/yambar/config.yml` changes from `wifimenu.sh` to
  `/home/matt/.local/bin/wifi-panel-toggle`.
- Closes on Escape (at the top level) and on a second bar click. It does **not** close
  on focus loss (sway focus follows the mouse).

### Layout (~380 px wide)

```
┌───────────────────────────────────────┐
│ Wi-Fi                      󰑐   [ on ] │  header: rescan, radio switch
├───────────────────────────────────────┤
│ 󰤨  Lakeside                   󰌾   ✓   │  current: accent colour, first
│ 󰤥  AB-1234                    󰌾       │
│ 󰤢  CenturyLink2997            󰌾       │
│    ┌ Password ───────────────────┐    │  inline, under the row being joined
│    └─────────────────────────────┘    │
│ 󰤟  coffee-guest                        │  open network: no lock
├───────────────────────────────────────┤
│ Connecting to AB-1234…                 │  status line (errors in red)
│ 󰒓 Network settings                     │  footer: opens nmtui
└───────────────────────────────────────┘
```

- Rows: signal icon (4 steps: ≥75, ≥50, ≥25, else, the same thresholds as the bar),
  SSID, lock if secured, a dim marker for saved networks, ✓ for current. Current first,
  then the rest by signal. Hidden SSIDs (empty name) are skipped.
- **One row per SSID.** The current network's row shows the access point actually in
  use (IN-USE `*`), not the strongest one. Other rows show their strongest access
  point. Security comes from the same access point as the shown signal.
- Radio off: the list is replaced by a single line "Wi-Fi is off" and the switch shows off.
- Scrolls if there are more rows than fit.

### Interactions (my calls, except where noted)

- **Click the current network → details card.** Click another network → connect.
- **Right-click a saved network → its details card**, with Forget. Out-of-range saved
  networks aren't listed (see "Left to the builder"). Right-clicking a network that
  isn't saved does nothing.
- Connect:
  - saved → `nmcli connection up id <name>`. If two saved profiles have the same
    SSID, use the most recently used one (`connection.timestamp`) *(my call)*.
    **If it fails because the stored password is wrong** ("secrets were required" or
    an authentication failure), open the inline password field on that row
    *(decided by Matt)*. The new password updates that profile's secret in place
    (no recreate; other settings untouched; same no-argv mechanism). If the new
    password also fails, put the previous secret back and show the error. A saved
    profile is never deleted or left worse than before. This rule is a pure function
    with its own tests;
  - open, not saved → connect directly;
  - secured, not saved → expand the inline password field under that row, focused.
    Enter connects, Escape closes the field. A wrong password shows the error under
    the field and keeps it open with the text selected, so you can retype.
- **Escape goes back one level:** password text → clear it; password field → close it;
  details card → list; list → close the window.
- Disconnect: `nmcli device disconnect <dev>` (NetworkManager won't auto-reconnect
  until you pick a network again, which is the point of a manual disconnect).
- Forget: `nmcli connection delete id <name>`. It asks inline first
  ("Forget Lakeside? [Forget] [Cancel]") because the saved password is lost.
- Radio switch: `nmcli radio wifi on|off`.
- Rescan: `nmcli device wifi rescan`, then re-list. The icon spins while it runs.
- Network settings: launch `ghostty --class=me.olenik.nmtui -e nmtui` detached. The
  sway float rule for it already exists. The popup stays open.

### Details card

Opened as described above; Escape or a back arrow returns to the list.

```
 ← Lakeside                         ✓ Connected
   Band        5 GHz · channel 44
   Signal      45 %  (−74 dBm)
   Link        RX 130 Mbit/s · TX 97.6 Mbit/s
   Security    WPA3
   IPv4        192.168.4.205/16
   Gateway     192.168.0.1
   DNS         192.168.0.1
   IPv6        fd47:…:32e1/64
   [ Disconnect ]  [ Forget ]
```

- From nmcli: band/channel (`FREQ`, `CHAN` of the in-use access point), signal %,
  security, and `nmcli -t device show <dev>` for IP4.ADDRESS, IP4.GATEWAY, IP4.DNS and
  IP6.ADDRESS (global addresses first; link-local `fe80::` hidden).
- From `iw dev <dev> link`: signal in dBm, and rx/tx bitrate (number + unit only).
- For a saved network that isn't current: name, security if visible, and Connect +
  Forget only.

### Data and threads

- **Worker thread** (the fantical `spawn_worker` pattern) owns all `nmcli`/`iw` runs.
  The UI sends requests (Refresh, Rescan, Connect, Disconnect, Forget, Radio); refresh
  requests coalesce. Each reply carries a full `Snapshot { radio, device, networks,
  saved, current, details }` or an action result, then `request_repaint()`.
- **Monitor thread:** spawns `nmcli monitor` when the window opens and kills it on
  exit. Each line sends a Refresh to the worker, debounced about 300 ms so a burst of
  lines becomes one refresh. If the child dies, there's no restart loop. The popup
  falls back to refreshing after its own actions and on refocus.
- **Open:** first frame immediately with an empty list and "Loading…". The worker's
  first refresh uses the cached scan (`--rescan no`) for speed, then triggers one
  rescan and refreshes again when it finishes.
- **Refocus:** refresh, rate-limited to once per 10 s (monitor covers most changes;
  this catches signal drift).
- **Connect progress:** the status line comes from the action result and the monitor
  lines (e.g. "Connecting to X…", "Connected to X", nmcli's error text).
- **Failed first connect:** delete the profile created for that attempt, and only that
  one, identified by the UUID nmcli reports (or found by name *and* created during
  this attempt). Never delete a profile that existed before.
- **Password never in argv.** Required behaviour; the builder picks and verifies the
  mechanism. Candidates: create the profile without a secret (`nmcli connection add
  type wifi … ssid <ssid> wifi-sec.key-mgmt <sae|wpa-psk>`), then
  `nmcli connection up id <name> passwd-file /dev/stdin` with
  `802-11-wireless-security.psk:<password>` written to its stdin. Or
  `nmcli --ask device wifi connect <ssid>` with the password on stdin, if nmcli
  accepts a non-terminal stdin. Verify with `ps`/`/proc/<pid>/cmdline` in a test.
  WPA3 (SAE) vs WPA2 (PSK) key management follows the network's SECURITY field.

### Parsing (pure modules, tested)

- `nmcli -t` line splitter with backslash unescaping; fixtures from real output,
  including escaped BSSIDs and SSIDs containing `:` and `\`.
- Wi-Fi list → de-duplicated networks (rules above).
- Saved profiles: `nmcli -t -f NAME,UUID,TYPE connection show`, then each Wi-Fi
  profile's SSID (`802-11-wireless.ssid`). Profile name and SSID can differ.
- `device show` → IP details; `iw … link` → dBm and bitrates.
- Signal % → icon, frequency → band label.
- No panics on odd output: unknown lines are skipped, numbers parsed with fallbacks.

### Desktop wiring and cleanup (my call)

- Install the binary and `wifi-panel-toggle` to `~/.local/bin`; add the sway rule;
  switch both yambar `on-click`s.
- Remove `wifimenu.sh` from the dotfiles (git keeps it) and its three rows in
  `docs/linux-desktop/README.md`; reword the sway comment above the nmtui rule, which
  says it's opened from "the rofi Wi-Fi menu". Document the widget there: bar item click, window rule.
- Don't commit dotfiles unless Matt asks.

### Testing

- Unit tests for every parser and the de-duplication and sort rules, plus the
  "which profile to delete after a failed connect" rule, as a pure function.
- An `#[ignore]` test, run by hand, that compares the parsed list with
  `nmcli device wifi list` on the live system.
- An argv check for the chosen password mechanism, using a dummy SSID and no real join.
- `cargo clippy --all-targets` clean, release build, brief launch with time to first
  frame, idle CPU check with `top`.
- Hand-off checklist for Matt (visual, click-through, a real join of a new network),
  since the builder can't see the screen or safely join other networks.

## Left to the builder

- Exact popup height and X coordinate (measure the bar).
- Exact password mechanism (above), proven by the argv test.
- Whether right-clicking saved networks that are out of range is reachable. Out-of-range
  saved networks aren't in the list, so Forget for them stays in nmtui unless a
  "Saved networks" section is cheap. Default: no section.
- Wording of status and error lines.
- Key management for mixed "WPA2 WPA3" networks (prefer letting nmcli choose).
- Whether the list keeps refreshing during a connect attempt.
