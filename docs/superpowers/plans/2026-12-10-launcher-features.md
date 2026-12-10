# Launcher features, round 2: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add system commands, Wayland clipboard copy and clipboard history, an emoji picker,
file browsing and search, frecency plus adaptive ranking, snippets and a dmenu mode to Woodhouse.

**Architecture:** Every feature is a new `Row` kind produced by `results::build` (pure, from the
query and `Inputs`) and acted on in `Daemon::activate`, which returns `Effect`s that `wl/mod.rs`
executes. Prefix modes (`;` `:` `/` `~` `'`) are decided by the query alone, like `=` is now.
Slow work (Wayland clipboard reads, directory reads, plocate, image decode) runs on worker
threads that answer with a `Msg`. The clipboard is read and written through
`ext-data-control-v1` in a new `wl/clip.rs`.

**Tech Stack:** Rust 2024, egui 0.38, smithay-client-toolkit 0.21, wayland-protocols 0.32
(`ext::data_control::v1`), rust-ini, new dependency `emojis` 0.9 (emoji table with names and
shortcodes, no network). PNG decode through `resvg::tiny_skia::Pixmap::decode_png` (already there).

**Spec:** [docs/superpowers/specs/2026-12-10-launcher-features-design.md](../specs/2026-12-10-launcher-features-design.md)

## Global Constraints

- Never block the event-loop thread on disk, subprocesses, pipes or sway IPC.
- Never panic on clipboard contents, file names (non-UTF-8 is skipped), config or stdin.
- Idle while hidden stays 0.0 % CPU; every cache has a cap (clipboard images: 32 MiB total in memory).
- Clipboard files 0600 in a 0700 dir; offers with `x-kde-passwordManagerHint` are never read.
- Copy limits: text 1 MiB, PNG 16 MiB; larger offers are skipped, not truncated.
- System argv exactly: Lock `swaylock -f -c 000000`; Log out `swaymsg exit`; Suspend `systemctl suspend`; Reboot `systemctl reboot`; Power off `systemctl poweroff`; Reload sway `swaymsg reload`.
- Prefixes: `;` clipboard, `:` emoji, `/` and `~` paths, `'` find, `=` calc (exists).
- Config keys (top level): `clipboard_max_items = 200`, `clipboard_days = 30`; section `[snippets]`.
- Tests on the headless sway only (`~/widgets/statusbar/scripts/headless`); never drive the live session.
- `cargo clippy --all-targets` clean and `cargo test` green after every task; one commit per task.

## Review Focus

1. A huge or binary clipboard offer (a 200 MB image, a 5 MB log) must be skipped without stalling the UI — test `choose_mime` and the size cap in Task 3/4.
2. Typing quickly through a path (`~/D`, `~/Do`, `~/Doc`) must show hits for the latest query, never a stale one — test the query check in Task 7.
3. "re" must never reboot on one Enter — test arming in Task 1.
4. Old `history.tsv` files (two columns) must load, keeping their counts — test in Task 8.
5. A dmenu client that disconnects, or a second dmenu while one is open, must not hang either client — test in Task 10.

---

### Task 1: System commands with confirmation

**Files:** Create `src/system.rs`; modify `src/results.rs`, `src/launcher.rs`, `src/daemon.rs`, `src/ui.rs`, `src/main.rs` (mod).

**Interfaces:**
- Produces: `pub struct Action { pub name: &'static str, pub aliases: &'static [&'static str], pub argv: &'static [&'static str], pub confirm: Option<&'static str> }`, `pub const ACTIONS: [Action; 6]` (Lock, Log out, Suspend, Reboot, Power off, Reload sway; `confirm` = `Some("log out" | "reboot" | "power off")` for the three destructive ones).
- `Row::System { idx: usize, hl: Vec<usize> }`; `Launcher.armed: Option<usize>` (row index), cleared by `edited()`, Up and Down.

- [ ] Tests in `results.rs`: `system_rows_after_windows` (query `"lock"` → `Row::System{idx:0,..}` after app and window rows, before commands); `system_alias_matches` (`"shutdown"` → Power off); `no_system_rows_for_one_char` (`"l"` gives none).
- [ ] Tests in `daemon.rs`: `destructive_needs_second_enter` (Enter on Power off → no effects and `armed == Some(row)`; second Enter → `Effect::Argv(["systemctl","poweroff"])` then `Hide`); `moving_disarms` (Enter, Down, Up, Enter → still no effect); `lock_runs_at_once`.
- [ ] Implement: match by `matcher::score` on name and aliases (alias score /2), only for queries of ≥2 chars; daemon arms instead of running when `confirm` is set and not armed on that row. Row tag `"Enter again to {confirm}"` when armed, else `"system"`; glyph nf-fa-power_off `\u{f011}`.
- [ ] `cargo test` green, clippy clean, commit `feat: system commands (lock, suspend, reboot…) with a second Enter for destructive ones`.

### Task 2: Copy through ext-data-control

**Files:** Create `src/clipboard.rs` (data types only in this task), `src/wl/clip.rs`; modify `src/daemon.rs`, `src/wl/mod.rs`.

**Interfaces:**
- Produces: `pub enum ClipData { Text(String), Png(std::sync::Arc<[u8]>) }` (Debug, Clone, PartialEq) in `clipboard.rs`; `Effect::Copy(ClipData)`.
- `wl::clip::Clip::bind(globals, qh) -> Clip`; `Clip::attach(&mut self, seat, qh)`; `Clip::copy(&mut self, data: ClipData, qh)`; `pub fn offer_mimes(d: &ClipData) -> &'static [&'static str]` = text: `["text/plain;charset=utf-8","text/plain","UTF8_STRING","TEXT","STRING"]`, png: `["image/png"]`.
- `Send` events write the bytes on a spawned thread; `Cancelled` drops the source. No data-control global → log once, fall back to `wl-copy` spawned with the text on stdin (no argv size limit).

- [ ] Test in `daemon.rs`: `calc_enter_copies` now expects `Effect::Copy(ClipData::Text("11".into()))`.
- [ ] Test in `wl/clip.rs`: `offer_mimes_by_kind`.
- [ ] Implement; Calc rows use `Effect::Copy`.
- [ ] Headless check: launcher `=6*7`, Enter, then `wl-paste` in the headless env prints `42`.
- [ ] Commit `feat: copy through ext-data-control instead of wl-copy`.

### Task 3: Clipboard store

**Files:** `src/clipboard.rs`, `src/config.rs`.

**Interfaces:**
- `pub struct Entry { pub id: u64, pub data: ClipData, pub pinned: bool }` — `id` is the record time in unix ms, bumped to stay unique and increasing.
- `pub struct Store`; `Store::load(dir: &Path, limits: Limits, now_ms: u64) -> Store`; `record(&mut self, d: ClipData, now_ms: u64) -> Vec<FsOp>`; `toggle_pin(&mut self, id: u64) -> Vec<FsOp>`; `remove(&mut self, id: u64) -> Vec<FsOp>`; `ordered(&self) -> Vec<&Entry>` (pinned newest-first, then the rest newest-first); `get(&self, id: u64) -> Option<&Entry>`.
- `pub struct Limits { pub max_items: usize, pub days: u64 }`; `pub const MAX_TEXT: usize = 1 << 20; pub const MAX_PNG: usize = 16 << 20; const MAX_IMAGE_BYTES: usize = 32 << 20;`
- `pub enum FsOp { Write(String, Arc<[u8]>), Remove(String) }`; files `<id>.txt`, `<id>.png`, and `pins` (ids, one a line). `pub fn spawn_writer(dir: PathBuf) -> mpsc::Sender<Vec<FsOp>>` (creates dir 0700, files 0600, temp + rename).
- `Config` gains `clipboard: Limits` (defaults 200, 30); `max_items == 0` disables recording.

- [ ] Tests: `record_dedupes_to_top`; `prune_by_count_keeps_pins`; `prune_by_age`; `image_bytes_capped` (three 15 MiB PNGs → the oldest dropped); `whitespace_only_text_ignored`; `oversize_rejected`; `ordered_pins_first`; `roundtrip_through_ops` (apply ops to a temp dir, `load` returns the same entries, pins kept); config `clipboard_keys_parse`.
- [ ] Implement, commit `feat: clipboard history store with pins and retention`.

### Task 4: Record the clipboard

**Files:** `src/wl/clip.rs`, `src/daemon.rs`, `src/main.rs`, `src/wl/mod.rs`.

**Interfaces:**
- `pub fn choose_mime(mimes: &[String]) -> Option<&str>`: None if any is `x-kde-passwordManagerHint`; else first of `text/plain;charset=utf-8`, `UTF8_STRING`, `text/plain`, then `image/png`; else None.
- On `selection`: `receive(mime, write_fd)` over a `libc::pipe2(O_CLOEXEC)` pipe, close the write end, flush, read on a thread with a cap of `MAX_TEXT`/`MAX_PNG` + 1 (over the cap → discard); valid UTF-8 text → `Msg::Clip(ClipData::Text)`; PNG → `Msg::Clip(ClipData::Png)`. `primary_selection` offers are destroyed unread.
- `Msg::Clip(ClipData)`; `Daemon` owns `Store` and the writer `Sender<Vec<FsOp>>`; `Daemon::new` gains `clip: (Store, Option<mpsc::Sender<Vec<FsOp>>>)`.

- [ ] Tests: `choose_mime_prefers_utf8_text`, `password_hint_skips`, `image_only_offer`, `nothing_usable`; daemon `clip_msg_records`.
- [ ] Headless: `wl-copy hello` in the headless env → entry `hello` appears in the state dir; `wl-copy --type x-kde-passwordManagerHint …` style offer (two-type copy via a small test helper is fine: `examples/offer.rs` offering `text/plain` + the hint) → not recorded.
- [ ] Commit `feat: record clipboard history (text and PNG, password managers skipped)`.

### Task 5: Clipboard UI

**Files:** `src/results.rs`, `src/launcher.rs`, `src/daemon.rs`, `src/ui.rs`, `src/ctl.rs`, `src/main.rs`, `src/wl/mod.rs`.

**Interfaces:**
- `Row::Clip { id: u64, hl: Vec<usize> }`; `Inputs.clips: &[&Entry]` (ordered). Query `;rest`: all entries when `rest` is empty, else text entries matching `rest` (matcher on the first 200 chars, whitespace collapsed), score order then recency.
- `ctl::Cmd::Clipboard` (`"clipboard"`, CLI `woodhouse clipboard`) opens the launcher with query `";"`.
- `Key::Pin` (Ctrl+S) and `Key::Delete` (Ctrl+D) — ignored unless a `Row::Clip` is selected; the daemon applies `toggle_pin`/`remove`, sends the ops, rebuilds, keeps the selection index (clamped).
- Enter on a clip → `Effect::Copy(data)`; the record that follows moves it to the top.
- Images: the selected entry's PNG is decoded on a thread (`Msg::ClipImage(u64, ColorImage)`, scaled to fit 420x260); one decoded image kept. Row text: text's first line, or `Image W×H` (dimensions read from the PNG IHDR, pure fn `png_size(&[u8]) -> Option<(u32,u32)>`); tag `pinned` or age (`now`, `5m`, `3h`, `2d`).
- Preview pane: the text wrapped to the pane (up to 14 lines), or the image.

- [ ] Tests: `clip_prefix_lists_all`, `clip_query_filters_text`, `png_size_reads_ihdr`, `age_tag` (`0`→`now`, 5 min→`5m`, 3 h→`3h`, 2 days→`2d`), daemon `pin_and_delete_keys`, ctl `parse_roundtrip` covers `clipboard`.
- [ ] Headless screenshot: three texts and one PNG copied, `woodhouse clipboard`, one pinned.
- [ ] Sway binding in `~/.dotfiles/config/sway/config` after the Alt+Tab lines (only this line, not committed): `bindsym $mod+Shift+v exec /home/matt/.local/bin/woodhouse clipboard`.
- [ ] Commit `feat: clipboard history in the launcher (; prefix, woodhouse clipboard)`.

### Task 6: Emoji

**Files:** create `src/emoji.rs`; modify `Cargo.toml`, `src/results.rs`, `src/daemon.rs`, `src/ui.rs`.

**Interfaces:**
- `Row::Emoji { e: &'static str, hl: Vec<usize> }`; `pub fn search(q: &str, usage: &dyn Fn(&str) -> u32) -> Vec<(&'static str, Vec<usize>)>` — empty `q`: used ones by usage (key `emoji:<e>`) then the rest in table order; else best of `matcher::score` on name and on each shortcode, ties by usage. `hl` indexes the name.
- Enter → `Effect::Copy(Text(e))` and bump `emoji:<e>`. Row: the emoji in the icon slot at 22 px, name as text, `:shortcode:` as tag.

- [ ] Tests: `thumbs_finds_thumbs_up` (`"thumbs"` → first is 👍), `shortcode_matches` (`"tada"` → 🎉), `used_first_on_empty`, `emoji_enter_copies_and_counts`.
- [ ] `cargo add emojis@0.9`; commit body gives the reason (the table with names and shortcodes; ~1 MB of static data).
- [ ] Headless screenshot `:heart`; check the glyphs draw (egui's emoji font) rather than boxes.
- [ ] Commit `feat: emoji picker (: prefix)`.

### Task 7: Files

**Files:** create `src/files.rs`; modify `src/results.rs`, `src/daemon.rs`, `src/launcher.rs`, `src/ui.rs`, `src/wl/mod.rs`, `src/main.rs`.

**Interfaces:**
- `pub struct Hit { pub path: PathBuf, pub dir: bool, pub hl: Vec<usize> }` (`hl` into the file name).
- `pub enum Req { Browse(PathBuf, String), Find(String) }`; `pub fn request(q: &str, home: &Path) -> Option<Req>`: `~`, `~/…`, `/…` → `Browse(dir, last segment)`; `'rest` with non-empty rest → `Find(rest)`; else None. A trailing `/` means the segment is empty.
- `pub fn browse(entries: Vec<(String, bool)>, dir: &Path, seg: &str) -> Vec<Hit>`: hidden only if `seg` starts with `.`; empty seg → all, dirs first then name order; else matcher score, dirs first on ties.
- `pub fn rank_found(lines: &[String], home: &Path, q: &str) -> Vec<PathBuf>`: drop paths with a component starting `.` unless `q` has a `.`; home ones first, then shorter; 50 at most.
- Worker: `pub fn spawn(tx: Sender<Msg>) -> mpsc::Sender<(String, Req)>` keeps only the newest request, runs `read_dir` or `plocate -i -b -l 2000 -- <words>`, stats `dir`, sends `Msg::Files { query: String, hits: Vec<Hit> }`.
- `Daemon::take_file_request(&mut self) -> Option<(String, Req)>` polled by `wl/mod.rs` after each pass; hits are stored with their query and used for rows only while the launcher is in a file mode; a reply whose query is not the current one is still kept if no reply for the current query has come (no flicker) — but a newer reply is never replaced by an older one.
- `Row::File(usize)` (index into the stored hits). Keys: Enter `xdg-open path`; Shift+Enter `xdg-open parent`; Ctrl+Enter `Copy(Text(path))`; `Key::Tab` (Tab, new) completes a selected directory into the query (`~/` form under home, trailing `/`), else acts as Down.
- Row text: name (`/` after dirs), tag: parent dir with `~`; preview: big folder/file glyph, name, full path.

- [ ] Tests: `request_parses` (`"~"`, `"~/Doc"`, `"/usr/sh"`, `"~/a/"`, `"'notes"`, `"'"` → None, `"x"` → None); `browse_hides_dotfiles`, `browse_dirs_first`, `rank_found_home_first_and_hidden_dropped`; daemon `stale_reply_ignored` (reply for `~/D` after `~/Do` was answered is dropped), `tab_completes_dir`, `file_keys`.
- [ ] Headless screenshot `~/wid` and `'calc.rs`.
- [ ] Commit `feat: file browsing (/ and ~) and plocate search (')`.

### Task 8: Frecency and adaptive ranking

**Files:** `src/history.rs`, `src/results.rs`, `src/daemon.rs`.

**Interfaces:**
- `History::frecency(&self, key: &str, now: u64) -> f64` = stored score × 0.5^(days since last use / 30); `bump(&mut self, key, now)` = decayed score + 1, last = now. `history.tsv` lines `score\tlast\tkey`; old `n\tkey` lines load as score `n`, last = load time.
- `History::adapt(&mut self, typed: &str, key: &str, now: u64)` — `typed` trimmed and lowercased, `use = decayed use × 0.9 + 1`, at most 1000 entries (lowest dropped). `History::adaptive(&self, typed: &str, key: &str, now: u64) -> f64` — sum over entries whose input starts with `typed` (lowercased), each decayed by 0.975^days; entries older than 90 days are dropped at load. File `adaptive.tsv`: `use\tlast\tinput\tkey`.
- `Inputs.usage` stays `&dyn Fn(&str) -> u32` (frecency × 100); new `Inputs.adaptive: &dyn Fn(&str) -> u32` (× 100, query already bound). App sort key: `(Reverse(adaptive), Reverse(match score), Reverse(usage), name)`.
- Recorded in `finish_launch` for App, Command and Emoji keys when the query is not empty.

- [ ] Tests: `old_tsv_loads`, `frecency_halves_in_30_days`, `adaptive_prefix_and_decay`, `adaptive_capped`, results `adaptive_beats_match_score` (`"fi"` picked "Files" before → Files above Firefox).
- [ ] Commit `feat: frecency and adaptive (typed → picked) ranking`.

### Task 9: Snippets

**Files:** `src/config.rs`, `src/results.rs`, `src/daemon.rs`, `src/ui.rs`, `src/main.rs`.

**Interfaces:**
- `Config.snippets: Vec<(String, String)>` from `[snippets]` (rust-ini unescapes `\n`); `Daemon::new` takes them.
- `Row::Snippet { idx: usize, hl: Vec<usize> }` for queries of ≥2 chars matching the name, after windows; Enter → `Copy(Text(text))`; tag `snippet`; preview shows the text.

- [ ] Tests: `snippets_section_parses` (with `\n`), `snippet_row_and_copy`.
- [ ] Commit `feat: snippets from woodhouse.ini`.

### Task 10: dmenu mode

**Files:** `src/ctl.rs`, `src/main.rs`, `src/daemon.rs`, `src/results.rs`, `src/ui.rs`.

**Interfaces:**
- Client `woodhouse dmenu [-p PROMPT]`: reads stdin (lines, invalid UTF-8 lossily), connects (starting the daemon like the others), writes `dmenu\t<prompt>\n`, the items one per line, shuts down writing, reads one reply line: non-empty → print it, exit 0; empty/EOF → exit 1.
- Server: after a `dmenu` line, reads the rest as items, sends `Msg::Dmenu(Dmenu { prompt, items, reply: Reply })` where `pub struct Reply(pub mpsc::Sender<Option<String>>)` (Debug, PartialEq always false), then waits on the reply and writes it (`line\n` or nothing) and closes.
- Daemon: `dmenu: Option<Dmenu>`; while set, rows are `Row::Dmenu { idx, hl }` filtered by matcher, the query box shows the prompt as hint; Enter → reply `Some(item)`, Ctrl+Enter → `Some(query)`, hide/Esc/a new launcher or dmenu → `None` to the old one.

- [ ] Tests: ctl `dmenu_roundtrip` (fake daemon replies `b`, client gets `b`), `dmenu_client_gone` (server write fails silently); daemon `dmenu_enter_replies`, `dmenu_cancel_replies_none`, `second_dmenu_cancels_first`.
- [ ] Headless: `printf 'a\nb\nc\n' | woodhouse dmenu -p pick` + keys `b Enter` → prints `b`, exit 0; Esc → exit 1.
- [ ] Commit `feat: dmenu mode for scripts`.

### Task 11: Hints, docs, install

**Files:** `src/ui.rs`, `README.md`, `docs/screenshots/*`.

- [ ] Empty query: the right pane's foot lists `= calculate  : emoji  ; clipboard  ~ / files  ' find`; a selected row lists its keys (App: `Enter open · Shift+Enter new window`; File: `Enter open · Shift+Enter folder · Ctrl+Enter copy path · Tab complete`; Clip: `Enter copy · Ctrl+S pin · Ctrl+D delete`; System destructive: `Enter twice`).
- [ ] README: a section per feature with a cropped headless screenshot (clipboard, emoji, files, system confirm); the Keys table and the config table gain the new keys; Commands table gains `clipboard` and `dmenu`.
- [ ] `cargo install --path . --root ~/.local`, restart the daemons (`pkill -f 'woodhouse daemon'`; the next key starts them).
- [ ] Whole-branch review by a fresh agent; fix what it finds; commit; push.
</content>
</invoke>

## Rulings from the plan review (binding; they override the tasks above)

1. **Ctrl+Enter by mode** — clipboard and emoji: nothing; paths and find: runs the typed text as now; dmenu: returns the typed text. Copying a file's path is **Alt+Enter** (`Key::AltEnter`), not Ctrl+Enter.
2. **Clipboard image preview** — `Daemon::take_image_request() -> Option<(u64, PathBuf)>` polled by `wl/mod.rs` like file requests; decode on a thread; texture made in `wl/mod.rs` and passed to `ui::launcher` as `clip_image: Option<(u64, &TextureHandle)>`.
3. **`Cmd::Clipboard`** gets its own `on_ctl` arm before the switcher arms; every show of the launcher puts the text cursor at the end of the query.
4. **ext-data-control** — override `event_created_child` for the device's `data_offer` (sctk's default panics); offers carry `Mutex<Vec<String>>` user data for their mime events; destroy the previous selection offer on each new `selection`; handle `selection(None)` and `finished`; the reader thread uses `poll` with a 2 s timeout; the device is made in `new_seat`. The startup `selection` is recorded (tested).
5. **Hibernate** is in (spec): `systemctl hibernate`, listed only when logind's `CanHibernate` answers `yes` (asked once on a thread at start). `Launcher.armed` holds the **action index**, so a background rebuild that reorders rows cannot misfire.
6. **Clipboard memory** — text bodies over 64 KiB and all PNGs stay on disk; memory holds a 200-char preview, the size and the PNG dimensions. Copying an on-disk entry serves the file from the source's writer thread (`Effect::CopyFile(PathBuf, ClipKind)`). `MAX_IMAGE_BYTES` is dropped.
7. **One recorder per state dir** — `clipboard/lock` (flock); a daemon without it does not record (logs once) but still lists and copies. Headless runs use scratch `XDG_STATE_HOME`/`XDG_CONFIG_HOME` (the harness does).
8. **Privacy** — dmenu never writes History; Pin/Delete ignore key repeat; files are created 0600 with `OpenOptions::mode`, the dir chmod'ed 0700 before writing; the README says which password managers are skipped (KeePassXC, `wl-copy --sensitive`) and which are not.
9. **Adaptive ranking** needs a decayed use ≥ 1.5 (two picks) to count; the key → score map is built once per rebuild. A re-copied pinned entry keeps its pin.
10. **Snippets** parse with escapes off; only `\n` becomes a newline, so `¯\_(ツ)_/¯` survives (in the test).
11. **Emoji** — ZWJ sequences, flags and keycaps are checked in the headless screenshot and filtered out if egui draws them as pieces.
12. **dmenu** caps input at 50 000 lines / 8 MiB; Enter with no rows prints the typed text.
13. **Hints** — on an empty query the prefix list wins; `config::DEFAULT` gains the new keys and still parses to `Config::default()`.
