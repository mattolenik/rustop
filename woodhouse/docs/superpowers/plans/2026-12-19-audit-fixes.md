# Audit Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix all 20 findings of the 2026-12-19 audit, data-loss ones first, in four stages that each leave a shippable tree.

**Architecture:** No new modules. Each fix lands in the file that owns the behaviour; shared helpers that already exist are reused (`clip::read_capped`, `lock::acquire`, `clipboard::png_size`, `sway::ipc::Conn`). One dependency (rust-ini) is removed.

**Tech Stack:** Rust 2024, egui/egui_glow 0.38, smithay-client-toolkit 0.21, calloop, libc.

**Spec:** [docs/superpowers/specs/2026-12-19-audit-findings.md](../specs/2026-12-19-audit-findings.md) (finding numbers below are its numbers).

## Global Constraints

- Every stage ends with `cargo test -q` green and `cargo clippy --all-targets` warning-free.
- Never touch the live session: UI checks run on the headless sway (`~/widgets/statusbar/scripts/headless`); a test harness must refuse any `WAYLAND_DISPLAY`/`SWAYSOCK` that is not the headless one.
- Never run destructive system commands in tests; nothing may launch real apps or lock/suspend.
- Tests clean up every file they create (use `std::env::temp_dir()` + pid, remove at the end).
- Commits end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`; work on branch `audit-fixes`, no push without asking.
- Keep changes minimal: no new crates, no new config keys, no new modules.

## Review Focus

1. `woodhouse.ini` saved with CRLF line endings → parsed exactly like LF (Task 1 test).
2. A snippet whose text contains `=` (`eq = a=b`) → text `a=b` (Task 1 test).
3. A paste over 1 MiB → nothing is pasted, no thread or `wl-paste` left running (Task 6 test).
4. Queries `~/` and `/` still browse home and root after the `~/.` change (Task 4 test).
5. A binary path containing `'` → the daemon still starts, via the direct-spawn fallback (Task 5 test).

---

## Stage 0 — commit the dmenu removal

### Task 0: Commit what is already in the tree

- [ ] `git switch -c audit-fixes`, then `cargo test -q` → `223 passed`.
- [ ] Commit README.md, src/{ctl,daemon,main,results,ui}.rs and the spec/plan docs: `refactor: remove dmenu mode`.

## Stage 1 — data safety (findings 1, 2, 3, 4, 8, 11, 18, 19)

### Task 1: Own ini parser; a bad line costs only that line (1, 19)

**Files:** Modify `src/config.rs`, `Cargo.toml` (drop `rust-ini`).

**Interfaces:** Produces `pub fn parse(text: &str) -> Config` (same signature).

- [ ] **Step 1: Failing tests** in `config.rs`:

```rust
#[test]
fn bad_line_keeps_the_rest() {
    let c = parse("clipboard_days = 365\r\n[snippets]\r\nsig = Matt\r\neq = a=b\r\nbogus\r\n");
    assert_eq!(c.clipboard.days, 365);
    assert_eq!(c.snippets, [("sig".to_string(), "Matt".to_string()), ("eq".into(), "a=b".into())]);
}

#[test]
fn unreadable_file_never_prunes() {
    let d = std::env::temp_dir().join(format!("woodhouse-config-dir-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    assert_eq!(load(&d).clipboard, Limits { max_items: usize::MAX, days: u64::MAX }); // a dir: read fails
    let _ = std::fs::remove_dir_all(&d);
}
```

- [ ] **Step 2:** `cargo test -q config` → both FAIL (days 30; days 30).
- [ ] **Step 3: Implement.** Replace rust-ini in `parse` with a loop over `text.lines()`:
  - trim the line; skip if empty or it starts with `#` or `;`;
  - `[name]` sets the current section;
  - otherwise `split_once('=')`, trimming key and value. Values are kept as written, and only a snippet's `\n` is unescaped.
  - Only `=` separates; rust-ini's `:` is dropped, because the default file uses `=`.
  - Any other line: `eprintln!("woodhouse: woodhouse.ini:{n}: not key = value: {line}")` and skip it.
  - Keys before any section are settings; `[snippets]` keys are snippets in file order; other sections are ignored.
  - In `load`'s non-NotFound error arm, return `Config { clipboard: Limits { max_items: usize::MAX, days: u64::MAX }, ..Config::default() }` with a one-line why-comment: an unread limit must not delete history.
  - Remove `rust-ini` from Cargo.toml and fix the module doc comment.
- [ ] **Step 4:** `cargo test -q config` → all pass (the old `bogus` test still expects defaults: `-1` is bad, `bogus` is skipped). `cargo tree -i ordered-multimap` → not found.
- [ ] **Step 5:** Commit `fix: a bad woodhouse.ini line no longer resets every setting`.

### Task 2: Clipboard load applies both limits; deletion is tested (4, 11, 18)

**Files:** Modify `src/clipboard.rs` (`load`, the `Store::empty` doc comment).

- [ ] **Step 1: Failing tests** (use the file's existing helpers for writing entries; build the dir under temp_dir with pid):
  - `load_applies_count_limit_and_keeps_pins`: record 3 texts (2 unpinned + 1 pinned) with a 200 limit, then `Store::load(dir, Limits { max_items: 0, days: 30 }, now)`:
    - `ordered()` holds only the pinned entry;
    - the unpinned files are gone from disk and the pinned file stays.
  - `load_without_lock_deletes_nothing`: while a first store holds the lock, load a second store on the same dir with `max_items: 0`. Every file is still on disk.
  - `future_mtime_is_clamped`: write one entry, `File::set_modified(now + 1 day)`, load at `now`, assert `entry.at == now`.
- [ ] **Step 2:** `cargo test -q clipboard` → the 1st and 3rd FAIL. The 2nd may pass already; it guards the change.
- [ ] **Step 3: Implement.**
  - In the read loop, `at = mtime.min(now_ms)`, and delete the per-file age check.
  - After the sort, `let ops = s.prune(now_ms); if s.recording { let _ = write_ops(dir, ops); }`. Use the field, not `recording()`.
  - Fix `Store::empty`'s doc comment ("tests").
  - Ruling to note in the commit body: a clock months ahead at boot still ages entries out, because it can't be told apart from a long absence.
- [ ] **Step 4:** `cargo test -q clipboard` → all pass, including `huge_days_do_not_overflow` and `a_second_store_on_the_dir_does_not_record`.
- [ ] **Step 5:** Commit `fix: clipboard limits apply at startup; pins and other daemons' files are safe`.

### Task 3: One history writer per state dir (2)

**Files:** Modify `src/main.rs:55-66`; README (Configuration/notes: one line).

- [ ] **Step 1:** In the `daemon` arm, add `let history_lock = lock::acquire(&state.join("history.lock")).ok().flatten();` and keep it alive for the run. Pass `history_lock.is_some().then(|| state.clone())` as `save_dir`. When there is no lock, print `woodhouse: another woodhouse saves history in {state}; not saving`.
- [ ] **Step 2:** `lock.rs` already tests that a second `acquire` returns `None`; no new unit test. Headless check: start two daemons on two headless sways with the same `XDG_STATE_HOME`, launch from each, then check `history.tsv` holds the first daemon's key.
- [ ] **Step 3:** README: "With two sway sessions, the first daemon saves launch history; the other ranks with it but doesn't add to it."
- [ ] **Step 4:** Commit `fix: only one daemon writes launch history`.

### Task 4: File search — selection resets on a new query; `~/.` browses (3, 8)

**Files:** Modify `src/daemon.rs` (the `Msg::Files` arm ~:267), `src/files.rs` (`request`).

- [ ] **Step 1: Failing tests.**

```rust
// daemon.rs
#[test]
fn new_query_reply_selects_its_top_hit() {
    let (mut d, s1) = browsing("/usr/s");
    d.on_msg(Msg::Files { seq: s1, query: "/usr/s".into(), hits: vec![hit("/usr/sbin", true), hit("/usr/share", true)] });
    type_query(&mut d, "/usr/sh"); // row 0 is now the stale /usr/sbin
    let (s2, ..) = d.take_file_request().unwrap();
    d.on_msg(Msg::Files { seq: s2, query: "/usr/sh".into(), hits: vec![hit("/usr/share", true), hit("/usr/sbin", true)] });
    assert_eq!(d.launcher.sel, 0);
}
// files.rs, added to request_parses
assert_eq!(request("~/.", &home()), b("/home/u", "."));
assert_eq!(request("/etc/.", &home()), b("/etc", "."));
assert_eq!(request("~/", &home()), b("/home/u", ""));
assert_eq!(request("/sh", &home()), b("/", "sh"));
```

- [ ] **Step 2:** `cargo test -q` → `new_query_reply_selects_its_top_hit` and `request_parses` FAIL (sel 1; `Browse("/home","u")`).
- [ ] **Step 3: Implement.**
  - In the `Files` arm, when `query != self.files_for`, set `self.launcher.sel = 0` and pass `None` to `rebuild_if_open`.
  - In `request`, replace the `file_name`/`parent` tail with: `let (head, seg) = q.rsplit_once('/')?;` then `request(&format!("{head}/"), home)` and swap its empty segment for `seg`.
- [ ] **Step 4:** `cargo test -q` → green.
- [ ] **Step 5:** Commit `fix: file replies for a new query select their top hit; ~/. lists dotfiles`.

## Stage 2 — daemon robustness (findings 5, 6, 9, 10, 17)

### Task 5: Daemon started by sway; bounded control lines (5, 17)

**Files:** Modify `src/ctl.rs`, `src/sway/ipc.rs` (only `RUN_COMMAND` use).

**Interfaces:** Produces `fn sway_exec(exe: &Path) -> Option<String>` in ctl.rs.

- [ ] **Step 1: Failing tests** in ctl.rs:
  - `sway_exec_quotes_or_refuses`:
    - `sway_exec(Path::new("/home/u/.local/bin/woodhouse")) == Some("exec '/home/u/.local/bin/woodhouse' daemon".into())`;
    - `sway_exec(Path::new("/tmp/it's/woodhouse")) == None`.
  - `endless_line_is_cut_off`: `listen` on a test socket, connect, and `c.write_all(&[b'x'; 1 << 20])` must return `Err` within 3 s. Do the write on a thread and join with a deadline.
- [ ] **Step 2:** `cargo test -q ctl` → FAIL (no fn; the write blocks).
- [ ] **Step 3: Implement.**
  - `start_daemon`: `if let (Some(cmd), Some(sock)) = (sway_exec(&exe), sway::ipc::socket_path())`, and `Conn::connect(&sock)` plus `request(RUN_COMMAND, &cmd)` succeed, return.
  - Otherwise spawn as now, plus `.process_group(0).current_dir("/")` (via `std::os::unix::process::CommandExt`).
  - In `listen`, read `BufReader::new((&conn).take(MAX_CMD_BYTES))` with `const MAX_CMD_BYTES: u64 = 256`, and call `conn.set_read_timeout(Some(Duration::from_secs(5)))`.
- [ ] **Step 4:** `cargo test -q ctl` → green.
- [ ] **Step 5: Headless check.**
  - On a headless sway with no daemon running, start `woodhouse apps` from a `setsid` shell.
  - Check the daemon's parent is sway: `ps -o ppid= -p $(pgrep -f 'woodhouse daemon')` equals sway's pid.
- [ ] **Step 6:** Commit `fix: clients ask sway to start the daemon; control lines are bounded`.

### Task 6: Capped, timed paste (6)

**Files:** Modify `src/wl/keyboard.rs` (`paste_text`), `src/wl/mod.rs` (`paste`), `src/wl/clip.rs` (`read_capped` → `pub(super)`).

- [ ] **Step 1: Failing test** in keyboard.rs: `paste_text(&b"a\n".repeat(5000)).chars().count() == MAX_PASTE_CHARS` with `pub const MAX_PASTE_CHARS: usize = 1024;`.
- [ ] **Step 2:** `cargo test -q paste` → FAIL (5000).
- [ ] **Step 3: Implement.**
  - `paste_text`: drop `\n`/`\r`, then `.take(MAX_PASTE_CHARS)`.
  - `paste()`: spawn `wl-paste -n --type text` with `stdout(piped())` and read it via `read_capped(stdout.into(), crate::clipboard::MAX_TEXT)`. When that returns None, `child.kill()`. Always `child.wait()`.
- [ ] **Step 4:** `cargo test -q` → green.
- [ ] **Step 5: Headless check.**
  - `head -c 3000000 /dev/zero | tr '\0' a | wl-copy`, open the launcher, Ctrl+V.
  - The query stays empty and the UI responds. `pgrep wl-paste` finds nothing after 3 s.
- [ ] **Step 6:** Commit `fix: Ctrl+V is capped and times out`.

### Task 7: Merge queued sway events (9, part of 20)

**Files:** Modify `src/sway/ipc.rs`, `src/sway/worker.rs`.

**Interfaces:** Produces `pub fn pending(&self) -> io::Result<bool>` on `Conn`. Makes `read_msg` `pub`. Deletes `read_event`.

- [ ] **Step 1: Failing test** in ipc.rs: `pending_sees_queued_frames`:
  - `let (a, mut b) = UnixStream::pair()`, then `let c = Conn(a)`;
  - `assert!(!c.pending()?)`;
  - `b.write_all(&encode(0x80000003, b"{}"))`;
  - `assert!(c.pending()?)`.
- [ ] **Step 2:** `cargo test -q pending` → FAIL (no method).
- [ ] **Step 3: Implement.**
  - `pending`: `libc::poll` with `POLLIN` and timeout 0 on the stream's fd.
  - worker `session`: after `ev.read_msg()?`, run `while ev.pending()? { ev.read_msg()?; }`.
- [ ] **Step 4:** `cargo test -q` → green.
- [ ] **Step 5:** Commit `perf: one sway snapshot per burst of events`.

### Task 8: Only ranked usage is stored; stale usage expires (10)

**Files:** Modify `src/daemon.rs` (~:473-515, `cmd_key`), `src/history.rs` (`load_at`).

- [ ] **Step 1: Failing tests.**
  - history.rs `decayed_usage_is_dropped_on_load`:
    - write `history.tsv` = `"1\t{now - 400 days}\tapp:old\n2\t{now}\tapp:x\n"`;
    - `load_at(dir, now).save(dir2)`;
    - `dir2/history.tsv` contains `app:x` and not `app:old`.
  - daemon.rs: change the last line of `activation_bumps_usage` to `assert_eq!(d.history.frecency("cmd:ls", now_secs()), 0.0);`.
- [ ] **Step 2:** `cargo test -q usage` → both FAIL.
- [ ] **Step 3: Implement.**
  - Pass `None` as the key for `Row::Command`, `Row::Run`, `Row::Snippet` and `Row::System`, and in `run_typed`. Delete `cmd_key`.
  - In `load_at`, keep a count only if its decayed score (the same formula as `frecency`) is ≥ `0.01` (`const MIN_SCORE: f64 = 0.01`).
  - Check first: `grep -n '"cmd:\|"sys:\|"snip:' src/results.rs src/emoji.rs` finds nothing.
- [ ] **Step 4:** `cargo test -q` → green.
- [ ] **Step 5:** Commit `fix: history keeps only usage that ranks, and lets it expire`.

## Stage 3 — Wayland and GPU (findings 7, 12, 13, 14, 15, 16)

### Task 9: Alt+Tab hole on the overlay's own output (7)

**Files:** Modify `src/wl/mod.rs` (`App`, `map`), `src/ui.rs` (`switcher`), call site `wl/mod.rs:271`.

**Interfaces:** `ui::switcher(ctx, d, icons, thumbs, output: Option<&str>)`; `App.mapped_output: Option<String>`.

- [ ] **Step 1: Implement.**
  - In `map`, set `self.mapped_output = o.as_ref().and_then(|o| self.output_state.info(o)).and_then(|i| i.name)`.
  - Pass `app.mapped_output.as_deref()` to `switcher`.
  - Filter the hole with `Some(o.as_str()) == output` instead of `snap.focused_output`.
- [ ] **Step 2: Headless check.**
  - Use two outputs: `swaymsg create_output`, then focus a window on HEADLESS-1 and warp the cursor to HEADLESS-2 (`swaymsg seat - cursor set`).
  - Press Alt+Tab. HEADLESS-2's screenshot has no accent outline, and with the pointer on HEADLESS-1 the outline frames the window.
- [ ] **Step 3:** `cargo test -q && cargo clippy --all-targets`, then commit `fix: switcher highlight uses the output it is shown on`.

### Task 10: Capture pool keeps buffers while shown (12)

**Files:** Modify `src/wl/capture.rs` (`Pool::reuse`), `src/wl/gl.rs` (cache `same_gpu`).

**Interfaces:** Produces `fn evict_count(idle: &[usize], incoming: usize, cap: usize) -> usize`: how many of the oldest idle buffers to free so that idle plus incoming fits in `cap`.

- [ ] **Step 1: Failing test:**
  - `evict_count(&[10, 10, 10], 10, 40) == 0`;
  - `evict_count(&[10, 10, 10], 25, 40) == 2`;
  - `evict_count(&[], 50, 40) == 0`.
- [ ] **Step 2:** `cargo test -q evict` → FAIL (no fn).
- [ ] **Step 3: Implement.**
  - `reuse` frees only `evict_count(..)` of the oldest (front of `free`, push new ones to the back), with `const MAX_IDLE_BYTES: usize = 128 << 20`. `Buf` sizes come from `w * h * 4`.
  - `clear()` on hide still frees everything.
  - In gl.rs, memoize `same_gpu`'s result per `dev` in a `HashMap<u64, bool>` on `Gl`.
- [ ] **Step 4: Headless check.**
  - Open the switcher on 4 windows of different sizes and let it run for 5 s.
  - Add `eprintln!` counts temporarily; never commit them. Allocations stop after the first round.
- [ ] **Step 5:** Commit `perf: live captures reuse buffers across window sizes`.

### Task 11: Upload only visible thumbnails (14)

**Files:** Modify `src/wl/thumbs.rs` (`show_thumbs`, new `ensure_textures`), its caller before paint in `wl/mod.rs`.

- [ ] **Step 1: Implement.**
  - Delete the upload loop in `show_thumbs`.
  - Add `fn ensure_textures(&mut self)`. It uploads `cache[con]` for each con in `visible_thumbs()` (the selected one included) that has no texture yet.
  - Call it once per frame before the egui run.
- [ ] **Step 2: Headless check.** The launcher preview and the switcher tiles still show cached thumbnails on the first frame; compare against the screenshots in `docs/screenshots/`.
- [ ] **Step 3:** `cargo test -q`, then commit `perf: thumbnails upload on demand`.

### Task 12: One image decode worker (13)

**Files:** Modify `src/icons.rs` (new `spawn_decoder`), `src/wl/mod.rs:290-297`, `src/main.rs` or `wl::run` wiring (where `icon_req` is made).

**Interfaces:** Produces `pub fn spawn_decoder(rx: mpsc::Receiver<(u64, PathBuf)>, tx: Sender<Msg>)` and `fn newest<T>(first: T, rx: &mpsc::Receiver<T>) -> T`.

- [ ] **Step 1: Failing test:**
  - send 1, 2, 3 on a channel, then `newest(0, &rx) == 3`;
  - on an empty channel, `newest(7, &rx) == 7`.
- [ ] **Step 2:** `cargo test -q newest` → FAIL.
- [ ] **Step 3: Implement.**
  - `newest` is `rx.try_iter().last().unwrap_or(first)`.
  - The decoder loop does `recv()`, then `newest`, then read + `decode_fit(.., 420, 260)`, then `Msg::ClipImage`.
  - `wl/mod.rs` sends the request instead of spawning a thread.
- [ ] **Step 4:** `cargo test -q`, then commit `perf: clipboard image previews decode on one worker`.

### Task 13: Icon size caps; app_ids are not paths (15)

**Files:** Modify `src/icons.rs` (`load`), `src/ui.rs` (`win_icon`).

**Interfaces:** Produces `fn icon_ok(len: u64, head: &[u8]) -> bool` (≤ 4 MiB; a PNG head must be ≤ 4096×4096 via `clipboard::png_size`; non-PNG heads pass).

- [ ] **Step 1: Failing test:**
  - `icon_ok(5 << 20, b"") == false`;
  - a 24-byte PNG head claiming 100000×100000 → `false`;
  - one claiming 256×256 → `true`.
- [ ] **Step 2:** `cargo test -q icon_ok` → FAIL.
- [ ] **Step 3: Implement.**
  - `load` checks `metadata.len()` and the first 24 bytes before `fs::read`.
  - `win_icon` falls back to `w.app_id` only when it doesn't start with `/`, else to `""`.
- [ ] **Step 4:** `cargo test -q`, then commit `fix: icons are size-capped; window app_ids are never read as files`.

### Task 14: Clipboard send with a timeout (16)

**Files:** Modify `src/wl/clip.rs` (`SourceData` `Send` arm).

**Interfaces:** Produces `fn write_timed(fd: OwnedFd, data: &[u8], timeout_ms: i32) -> io::Result<()>`.

- [ ] **Step 1: Failing test** `stalled_reader_times_out`:
  - make `UnixStream::pair()` and never read `b`;
  - call `write_timed(a.into(), &vec![0; 16 << 20], 200)`;
  - it returns `Err` in under 2 s.
- [ ] **Step 2:** `cargo test -q stalled` → FAIL (no fn).
- [ ] **Step 3: Implement.**
  - Set `O_NONBLOCK` and loop: `poll(POLLOUT, timeout_ms)`, then `write`; `WouldBlock` polls again.
  - The `Send` thread calls it with `READ_TIMEOUT_MS`.
- [ ] **Step 4:** `cargo test -q`, then commit `fix: a stalled paste target no longer pins a thread`.

## Stage 4 — lean and test hygiene (finding 20, left-out minors)

### Task 15: Delete dead code; tests clean up; pin `fit`'s rule

**Files:** `src/daemon.rs`, `src/wl/mod.rs`, `src/windows.rs`, `src/wl/clip.rs`, `src/watch.rs`, `src/lock.rs`, `src/thumbs.rs`.

- [ ] **Step 1: Test first** in thumbs.rs, `fit_is_at_most_a_quarter`. For `w, h` in `(1..4000).step_by(97)`, assert `fit(w, h).0 <= (w / 4).max(1)` and `fit(w, h).1 <= (h / 4).max(1)`. It should pass now; it guards gl.rs's shrink.
- [ ] **Step 2: Delete:**
  - `Effect::Show(View)` → `Effect::Show`, updating the tests' `vec![Effect::Show(..)]`;
  - `Win.size` and its fixture fields and assert;
  - `offer_mimes`: `copy` maps `ClipData` to its `Kind` and calls `kind_mimes`, and the `offer_mimes_by_kind` test moves to `kind_mimes`;
  - the `--` comment at daemon.rs:476.
- [ ] **Step 3: Clean up after tests.**
  - watch.rs tests: `remove_dir_all` at the end of each test.
  - lock.rs test: `remove_file`.
  - Then check: `cargo test -q` → green, and the pid-suffixed `woodhouse-*` and `widget-lock-*` entries in `/tmp` are gone after the run.
- [ ] **Step 4:** `cargo clippy --all-targets` clean, then commit `refactor: drop dead code; tests clean up after themselves`.

## Finish

- [ ] Whole-branch review by a fresh reviewer against the spec, then one fix pass.
- [ ] `cargo install --path . --root ~/.local`; tell Matt to `pkill -f 'woodhouse daemon'` (do not kill his daemons).
- [ ] Ask before merging or pushing.
