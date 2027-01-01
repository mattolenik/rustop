# Signal reactions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** See who reacted to a Signal message, and add, replace and remove my own reaction.

**Architecture:** woodhouse's emoji search moves to `rustop-common`. `signald` takes a `react` request, calls signal-cli's `sendReaction`, and logs a `reacted` record once it is accepted. The panel draws chips and a picker.

**Tech Stack:** Rust 2024, eframe/egui 0.38, serde_json, the `emojis` 0.9 crate, signal-cli 0.14.10 JSON-RPC.

**Spec:** docs/superpowers/specs/2027-01-01-signal-reactions-design.md

## Global Constraints

- No new dependency in the workspace: `emojis = "0.9"` moves from woodhouse to rustop-common.
- Never run `cargo fmt`; the sources are not rustfmt-clean. Match the surrounding long-line style.
- Colours only from `rustop_common::cur()`; text on a fill goes through `t.on(fill, colour)`.
- Never block the UI thread. ~0 % CPU while idle.
- Never start the real signal-cli, signald, notify-send or zenity. Windows only on the off-screen sway (`statusbar/AGENTS.md`).
- No clippy warnings: `cargo clippy --all-targets -p <crate>`.
- Comments say only the why the code can't show, in the file's plain style.

## Review Focus

- A reactor who is not in the contacts: their profile name shows, not an ACI (Task 2).
- The message is gone (deleted or expired) when the reaction is asked for: refused, no request sent (Task 2).
- signal-cli or signald stops with a reaction on its way: an error shows and the panel isn't left waiting (Tasks 2, 3).
- A reaction's answer arrives while a message is being sent: the draft is not cleared (Task 3).
- An emoji egui can't draw: still listed by name and can be picked (Task 3).

---

### Task 1: The emoji search moves to rustop-common

**Files:**
- Move: `woodhouse/src/matcher.rs` → `rustop-common/src/matcher.rs`, `woodhouse/src/emoji.rs` → `rustop-common/src/emoji.rs` (`git mv`, tests included)
- Modify: `rustop-common/Cargo.toml`, `rustop-common/src/lib.rs`, `woodhouse/Cargo.toml`, `woodhouse/src/{main,files,results,daemon,ui}.rs`, `Cargo.lock`

**Interfaces:**
- Produces: `rustop_common::matcher::{Match, is_subsequence, score}` (always built) and, with feature `emoji`, `rustop_common::emoji::{key, name, shortcode, drawable, search}`, signatures unchanged: `search(q: &str, usage: &dyn Fn(&str) -> u32) -> Vec<(&'static str, Vec<usize>)>`, `name(&str) -> &'static str`, `drawable(&str, impl Fn(char) -> bool) -> bool`.

- [ ] **Step 1:** Move both files. Add `emojis = { version = "0.9", optional = true }` and the feature `emoji = ["dep:emojis"]` with a comment like its neighbours'. Declare `pub mod matcher;` and `#[cfg(feature = "emoji")] pub mod emoji;`, neither re-exported from the root.
- [ ] **Step 2:** In woodhouse drop `mod emoji; mod matcher;` and the `emojis` dependency, turn on the feature, and point every use at `rustop_common`. No behaviour changes.
- [ ] **Step 3:** Run `cargo test -p woodhouse` and `cargo test -p rustop-common --features emoji`. Expected: pass, with the moved tests running in rustop-common.
- [ ] **Step 4:** Commit: `refactor(rustop-common,woodhouse): the emoji search is shared`

### Task 2: signald sends reactions, and a reaction knows who made it

**Files:**
- Modify: `signal-panel/src/wire.rs`, `signal-panel/src/daemon.rs`, `signal-panel/scripts/fake-signal-cli`, `signal-panel/README.md` (the socket tables), and in `signal-panel/src/ui.rs` only what the new type breaks
- Test: the `tests` modules of `wire.rs` and `daemon.rs`, `signal-panel/tests/signald.rs`

**Interfaces:**
- Produces, in `wire`:
  - `pub struct Reaction { pub who: String, pub name: String, pub emoji: String }` (Debug, Clone, PartialEq, Default). `who` is empty for mine; `name` is the envelope's `sourceName`. `Message.reactions: Vec<Reaction>`.
  - `pub struct Tally { pub emoji: String, pub who: Vec<String>, pub mine: bool }` (Debug, Clone, PartialEq) and `Store::tally(&self, m: &Message) -> Vec<Tally>`: one per emoji in order of first arrival, U+FE0F ignored when comparing, the first spelling kept. `who` has names: "You" for mine, else the contacts' name, else `name`, else the id.
  - `Ask::React { id: i64, chat: String, ts: i64, emoji: String, remove: bool }`, on the wire `{"id": 7, "react": {"chat", "ts", "emoji", "remove"}}`; `ts` is the message's `Message.ts`.
  - `reaction_params(key: &str, group: bool, author: &str, ts: i64, emoji: &str, remove: bool) -> Value`
  - The record `{"reacted": {"chat", "ts", "emoji", "remove"}}`, applied by `Store::apply` exactly as my synced reaction is (share the code that replaces or removes).
- The answer is the existing `{"id", "ok", "chat"}` / `{"id", "ok": false, "error"}`, after the record.

- [ ] **Step 1: Failing tests in `wire.rs`**

```rust
assert_eq!(reaction_params(CREW, true, SAM, 5, "👍", false), json!({"groupId": CREW, "emoji": "👍", "targetAuthor": SAM, "targetTimestamp": 5, "remove": false}));
assert_eq!(reaction_params(ALEX, false, "+15550000000", 5, "👍", true), json!({"recipient": [ALEX], "emoji": "👍", "targetAuthor": "+15550000000", "targetTimestamp": 5, "remove": true}));
```

  Add `Ask::React` to `the_socket_lines_round_trip`. New test `reactions_are_tallied`: on one message, an unknown person with `sourceName` "Kim" reacts `❤️`, Sam (known as "Sam Lee") reacts `❤`, and I react `👍` by a `reacted` record: the tally is `[❤️: ["Kim", "Sam Lee"], not mine; 👍: ["You"], mine]`. Then my `reacted` with `😂` replaces the `👍`, and one with `remove: true` leaves the hearts alone.
- [ ] **Step 2: Failing tests in `daemon.rs`**, `a_reaction_from_start_to_finish`, with `Pipe` and `told` as the send test has them:
  - before signal-cli is connected: refused with `"Not sent: signal-cli isn't running"`
  - to Alex's message: one `sendReaction` with `targetAuthor` ALEX; nothing told until the answer; then `Told::Record` of the `reacted` record, then `Told::Answer { id, result: Ok(ALEX) }`
  - to my own message: `targetAuthor` is the account, `+15550000000`
  - to a `ts` no message has: refused with `"Not sent: that message is gone"`, and no request
  - an empty `emoji`: refused with `"Not sent: nothing to send"`, and no request
  - refused by signal-cli: its reason is the answer, no record
  - `stopped` with one on its way: answered with `"signal-cli stopped: check the phone before reacting again"`
  - after reopening the log the reaction is there
- [ ] **Step 3:** Run `cargo test -p signal-panel`. Expected: does not compile, for the missing names.
- [ ] **Step 4:** Implement. Requests to signal-cli have the id `react:<n>`, `n` from `Inner::next`; keep those under way in a map of their own beside `pending` (client, id, and the record to log), not by stretching `Pending`. Keep `ui.rs` compiling with its present look.
- [ ] **Step 5:** `fake-signal-cli` answers `sendReaction` as it does `send`, and refuses the emoji `💀` with `ValueError("Failed to send reaction")`. In `tests/signald.rs`, react to one of Alex's messages with client `a` and be refused with `💀`, both before client `b` connects, so that its existing `b.store == a.store` covers the log.
- [ ] **Step 6:** README: the `reacted` row, the `react` row, and that an answer also answers a `react`.
- [ ] **Step 7:** Run `cargo test -p signal-panel` and clippy. Expected: pass, no warnings.
- [ ] **Step 8:** Commit: `feat(signald): reactions are sent, and logged with who made them`

### Task 3: Chips and the picker

**Files:**
- Modify: `signal-panel/Cargo.toml` (feature `emoji` of rustop-common), `signal-panel/src/worker.rs`, `signal-panel/src/ui.rs`, `signal-panel/README.md` ("Shown", "The panel"), root `README.md` (signal-panel section)

**Interfaces:**
- Consumes: Task 1's `emoji::{search, name, drawable}`; Task 2's `Tally`, `Store::tally`, `Ask::React`.
- Produces: `Req::React { key: String, ts: i64, emoji: String, remove: bool }`, `Reply::Reacted(Result<(), String>)`.

- [ ] **Step 1: Worker.** Sends and reactions share the id counter. The panel has one send under way at most, so the reader takes an answer for `Sent` if its id is the last send's (an atomic shared by the two threads) and for `Reacted` otherwise. A reaction that can't be written is answered `Reacted(Err("Not sent: signald isn't running"))`. Put the choice in a small pure function with a test: an answer to a reaction made during a send is not `Sent`.
- [ ] **Step 2: Rule for a click**, a pure function with a test: `fn toggle(tallies: &[Tally], emoji: &str) -> bool` returns whether picking `emoji` removes it (it is mine already, U+FE0F ignored). Test: mine → true; someone else's → false; `❤` when mine is `❤️` → true.
- [ ] **Step 3: Chips.** `View` carries each message's tallies. The bubble's foot is the time alone. Under the bubble, on its side, a wrapping row of chips no wider than `BUBBLE`: the emoji, and the count when above 1; accent outline when mine; hover text is the names, one a line; clicking toggles. Disabled while not connected.
- [ ] **Step 4: The button.** Beside the bubble, on its inner side, at a place that doesn't move the layout. It is always there for Tab and accesskit (labelled "React"), and drawn when the pointer is on the message's row, when it has focus, or while its picker is open. Not there while not connected.
- [ ] **Step 5: The picker.** `App` holds `reacting: Option<Picker>` with the message's `ts`, the search text and the results, recomputed only when the text changes. An egui popup at the button, kept inside the 380x520 window: the six `❤️ 👍 👎 😂 😮 😢`, the search field (focused on opening), and results in a `ScrollArea::show_rows`, each a glyph and its name; a neutral glyph that egui has stands in where `drawable` is false. Enter takes the first. Picking sends and closes. It closes on a click outside, on Escape (first in `App::escape`), and when the conversation is left or the message goes.
- [ ] **Step 6: State.** Count the reactions on their way. `tick`'s `keep` includes that count and a typed search. An error goes to `send_error`. When signald goes away (`Status(Err)`) with any on their way, the count becomes 0 and `send_error` says `"signald stopped: check the phone before reacting again"`. A `Reacted` answer touches neither `sending` nor the draft nor the picture.
- [ ] **Step 7:** Run `cargo test -p signal-panel` and clippy, then `cargo build --release -p signal-panel`.
- [ ] **Step 8: Look at it** on the off-screen sway with `scripts/fake-signal-cli` and a signald of its own, in a light and a dark scheme: chips on mine and theirs, several people on one emoji in a group, the button, the picker at the top, middle and bottom of the window, a search, adding, replacing, removing, `💀` refused, Escape, and an app window wider than the popup. Check idle CPU is about 0 %.
- [ ] **Step 9:** READMEs: what is shown and how to react, replace and remove; that emoji are in one colour and skin tones aren't offered.
- [ ] **Step 10:** Commit: `feat(signal-panel): reactions show who made them, and can be added and taken back`

### Afterwards

`make test` at the root, a whole-branch review, then `make install-signal-panel` and `systemctl --user restart signald`. Merging to main waits for Matt.
