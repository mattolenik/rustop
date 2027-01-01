# Event Reminders Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** fantical's details card lists an event's reminders and lets Matt remove one or add one, changing nothing else in the event's file.

**Architecture:** A pure module, `reminders.rs`, reads and edits `VALARM` blocks in a file's raw text. `events.rs` keeps each file's path and hands every `Occurrence` its block's reminders; `write.rs` re-reads the file, applies an edit and replaces it atomically. `ui.rs` draws the row and starts the sync.

**Tech Stack:** Rust 2024, eframe/egui 0.38, calcard 0.3.14, chrono; no new dependencies.

**Spec:** `fantical/docs/superpowers/specs/2026-12-31-reminders-design.md`

## Global Constraints

- All paths are relative to `fantical/`, and commands run there, on branch `fantical-reminders`.
- An edit changes reminder blocks and marker lines only; every other byte of the file stays.
- Every edit deletes the `X-JMAP-USEDEFAULTALERTS` line, with its continuation lines, from every `VEVENT` block of the file.
- New lines use the line ending the block already uses (CRLF or LF). Existing lines are never re-folded.
- No panic on any file or input: checked arithmetic, `Option` for what cannot be read.
- Never run `vdirsyncer`, any network command, or anything that writes under `~/.local/share/calendars`. The only permitted use of the real calendars is Task 3's read-only `#[ignore]` test.
- Windows are opened only on the private desktop of `scripts/test-headless`, never on the live one.
- Colours come from `rustop_common::cur()`. No `cargo fmt`: the files are not rustfmt-clean, so match the surrounding style.
- Commit subjects are conventional (`feat(fantical): …`) and end with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`. Never stage `../.superpowers/`.
- This is a binary crate, so `dead_code` warnings for not-yet-used items are expected until Task 5, where `cargo clippy --all-targets` must be clean.

## Review Focus

1. **Double-click on `×`:** exactly one reminder goes, not also the row that moved up under the pointer (Task 5).
2. **The file changed or vanished between showing and clicking** (a sync ran): nothing is written over it (Tasks 1 and 3).
3. **A file that is not valid UTF-8:** it loads, lossily, as today; an edit is refused, never written back with replacement characters (Task 3).
4. **Text that looks like a block but is not:** a folded `DESCRIPTION` whose continuation reads ` BEGIN:VALARM` is not a reminder (Task 1).
5. **Opening another event with text in the add field:** the text and any error do not carry over (Task 5).

---

### Task 1: Read and edit reminders in a file's text

**Files:**
- Create: `src/reminders.rs`
- Modify: `src/main.rs` (add `mod reminders;`), `src/write.rs` (share the alarm's lines)
- Test: in `src/reminders.rs`

**Interfaces:**
- Consumes: `write::push_line(out: &mut String, line: &str)` and `write::escape`, which exist.
- Produces:

```rust
// reminders.rs
#[derive(Debug, Clone, PartialEq)]
pub enum Trigger {
    /// From the event's start; negative is before it.
    Start(TimeDelta),
    /// From its end (`RELATED=END`).
    End(TimeDelta),
    /// A fixed moment; true if UTC (`…Z`), false if a local clock time.
    At(NaiveDateTime, bool),
    /// Unreadable: the value as written.
    Other(String),
}
#[derive(Debug, Clone, PartialEq)]
pub struct Reminder {
    pub trigger: Trigger,
    /// The VALARM block exactly as in the file, BEGIN line through END line: what `remove` looks for.
    pub raw: String,
}
/// One VEVENT of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// Its place among the file's VEVENTs.
    pub index: usize,
    /// Its unfolded RECURRENCE-ID line; checked with `index`, so an edit never lands in another block.
    pub recurrence: Option<String>,
    /// In file order.
    pub reminders: Vec<Reminder>,
    /// fantical asked for the server's defaults and they have not been pulled back yet.
    pub waiting: bool,
}
pub fn read(text: &str) -> Option<Vec<Event>>;   // None: unbalanced BEGIN/END
pub fn remove(text: &str, event: &Event, raw: &str) -> Option<String>;
pub fn add(text: &str, event: &Event, title: &str, before: TimeDelta) -> Option<String>;

// write.rs
pub fn alarm_lines(title: &str, before: TimeDelta) -> [String; 5]; // unfolded; used by `to_ics` too
```

`remove` and `add` return `None` when the block at `event.index` is missing or its `RECURRENCE-ID` line differs, and `remove` also when no reminder in the block equals `raw`.

- [ ] **Step 1: Write the failing tests.** Build fixtures with a helper that joins lines with a given ending, and run every exact-text test for both `"\n"` and `"\r\n"`.

  | Test | Asserts |
  |---|---|
  | `reads_each_trigger_form` | `-PT120M`, `-PT2H` → `Start(-2 h)`; `-P1D`; `-P1W`; `-P6DT15H`; `-PT7H10M`; `PT9H` → `Start(+9 h)`; `-PT0M` → `Start(0)`; `TRIGGER;RELATED=START:-P1D` → `Start`; `TRIGGER;RELATED=END:-PT15M` → `End(-15 min)`; `TRIGGER;VALUE=DATE-TIME:20160906T170000Z` → `At(…, true)`; `-P99999999999999999999D` and `soon` → `Other` |
  | `reads_only_alarms_directly_in_a_vevent` | a `VTODO` with a `VALARM` beside a `VEVENT`: one event, no reminders; a folded `DESCRIPTION` continued by ` BEGIN:VALARM` is no reminder |
  | `picks_the_block` | a series with two `RECURRENCE-ID` blocks reads as three events with indices 0–2, `recurrence` `None`, then each line; removing from index 1 leaves blocks 0 and 2 as they were |
  | `waiting_is_a_true_marker_without_atag` | fantical's own line → true; the folded server line `X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN;X-JMAP-ATAG=05cdbd9a8fe090ad2fb5:` + continuation ` TRUE` → false, also with no `VALARM`; `…:FALSE` → false; absent → false |
  | `remove_takes_exactly_that_block` | the result equals the fixture with those lines left out, among three reminders, one holding a folded `DESCRIPTION`, `ACKNOWLEDGED` and `X-JMAP-ID` |
  | `add_goes_before_end_vevent` | the result equals the fixture with the five lines `BEGIN:VALARM`, `ACTION:DISPLAY`, `DESCRIPTION:<title>`, `TRIGGER:-PT15M`, `END:VALARM` inserted there; an 80-character title with `,` and `;` is escaped and folded, every line at most 75 octets, in the file's ending |
  | `every_edit_drops_the_marker_everywhere` | with the folded marker in two `VEVENT` blocks, both `remove` and `add` on one block delete both, continuation lines included |
  | `a_changed_file_is_refused` | `None` for a removed `raw`, an index past the end, and a differing `RECURRENCE-ID` |
  | `broken_files_read_as_none` | a missing `END:VEVENT`, a stray `END:VALARM` → `None`; `""` → `Some(vec![])` |
  | `an_added_reminder_leaves_the_event_as_it_was` | through `events::from_texts` + `occurrences`: title, start, end and rrule are equal before and after `add` |

- [ ] **Step 2: Run them.** `cargo test reminders::` — expected: does not compile, `reminders` items missing.
- [ ] **Step 3: Implement.** Work on `text.split_inclusive('\n')`, so that joining the kept pieces gives back the original. A line starting with a space or tab continues the one before. Compare `BEGIN`/`END` lines and property names without regard to case, and keep a stack of open components. Take the five alarm lines out of `write::to_ics` into `alarm_lines`, leaving its output as it is.
- [ ] **Step 4: Run** `cargo test` — expected: all pass, the existing `write::` tests included.
- [ ] **Step 5: Commit** `feat(fantical): read and edit reminders in an event file's text`.

### Task 2: Wording, order and the typed amount

**Files:**
- Modify: `src/reminders.rs`, `src/quickadd.rs:434-452`
- Test: in both files

**Interfaces:**
- Consumes: `Trigger`, `Reminder` (Task 1).
- Produces:

```rust
// reminders.rs
pub fn label(t: &Trigger, all_day: bool, local: chrono_tz::Tz) -> String;
/// Nearest to the event first.
pub fn sorted(reminders: &[Reminder]) -> Vec<&Reminder>;
// quickadd.rs
/// "15m", "2 h", "1d": the whole text, as after quick add's `!`.
pub fn amount(text: &str) -> Option<TimeDelta>;
```

- [ ] **Step 1: Write the failing tests.**

`labels`, a table test (local zone `America/Los_Angeles`):

| Trigger | Timed | All-day |
|---|---|---|
| `Start(-30 min)` | `30 minutes before` | `23:30 the day before` |
| `Start(-1 min)` | `1 minute before` | `23:59 the day before` |
| `Start(-90 min)` | `1 hour 30 minutes before` | `22:30 the day before` |
| `Start(-120 min)` | `2 hours before` | `22:00 the day before` |
| `Start(-430 min)` | `7 hours 10 minutes before` | `16:50 the day before` |
| `Start(-1440 min)` | `1 day before` | `00:00 the day before` |
| `Start(-(2 d 15 h))` | `2 days 15 hours before` | `09:00, 3 days before` |
| `Start(-7 d)` | `1 week before` | `00:00, 7 days before` |
| `Start(-8 d)` | `8 days before` | `00:00, 8 days before` |
| `Start(0)` | `At the start` | `00:00 on the day` |
| `Start(+2 h)` | `2 hours after` | `2 hours after` |
| `End(-15 min)` | `15 minutes before the end` | the same |
| `End(0)` | `At the end` | the same |
| `At(2016-09-06 17:00, true)` | `Sep 6 2016 10:00` | the same |
| `At(2016-09-06 10:00, false)` | `Sep 6 2016 10:00` | the same |
| `Other("soon")` | `soon` | the same |

Weeks are used only when the amount is a whole number of weeks.

`sorted_nearest_first`: `-P2D`, `Other`, `-PT30M`, `+PT1H`, `-PT2H` → `-PT30M`, `+PT1H`, `-PT2H`, `-P2D`, `Other`. `Start` sorts by distance; everything else follows in file order.

`amount_takes_what_quick_add_takes`: `15m`, ` 2H `, `1 d`, `0m` parse; `""`, `15`, `m`, `-5m`, `15mm`, `1h 30m`, `!15m`, `9999999999d` are `None`.

- [ ] **Step 2: Run** `cargo test labels sorted amount` one filter at a time — expected: does not compile.
- [ ] **Step 3: Implement.** One amount parser on bytes, `fn amount_at(b: &[u8], i: usize) -> Option<(TimeDelta, usize)>` in `quickadd.rs`, serves both `amount` and the `!` scan, which keeps its own check on the character after the unit.
- [ ] **Step 4: Run** `cargo test` — expected: all pass, the existing `quickadd::` tests unchanged.
- [ ] **Step 5: Commit** `feat(fantical): reminders in words, and the amount parser shared with quick add`.

### Task 3: Occurrences carry their reminders, and a file can be edited

**Files:**
- Modify: `src/events.rs` (`Occurrence`, `Store`, `load`, `from_texts`, `occurrences`), `src/write.rs`, and the test helpers that build an `Occurrence` or call `from_texts` (`src/ui.rs`, `src/agenda.rs`, `src/write.rs`, `src/events.rs`, `src/reminders.rs`)
- Test: in `src/events.rs`, `src/write.rs`

**Interfaces:**
- Consumes: `reminders::{Event, read, remove}` (Task 1).
- Produces:

```rust
// events.rs, new fields of Occurrence
pub file: PathBuf,
/// Its block's reminders; None if the file's text could not be made sense of.
pub event: Option<reminders::Event>,
// events.rs
pub fn from_texts(calendars: Vec<Calendar>, files: Vec<(usize, PathBuf, String)>) -> Store;
// write.rs
/// Reads the file again, applies `change` and replaces it. Ok(false), nothing written:
/// the file is gone, or `change` no longer finds what it was to change.
pub fn edit(path: &Path, change: impl FnOnce(&str) -> Option<String>) -> std::io::Result<bool>;
```

- [ ] **Step 1: Write the failing tests.**
  - `events::tests::occurrences_carry_their_blocks_reminders`: a daily series with `-PT30M`, and a moved occurrence (`RECURRENCE-ID`) with `-PT2H`, preceded in the file by a `VTIMEZONE`. Ordinary occurrences have `event.index == 0` and the 30-minute reminder; the moved one has `index == 1` and the 2-hour one; each has the `file` passed in.
  - `write::tests::edit_replaces_the_file`: returns `Ok(true)`, the file holds the new text, and the folder holds only that file.
  - `write::tests::edit_refuses_a_changed_file`: `change` returning `None` → `Ok(false)` with the bytes untouched; a missing path → `Ok(false)` and no file made.
  - `write::tests::edit_refuses_what_is_not_utf8`: a file holding byte `0xE9` → `Err`, bytes untouched, `change` not called.
  - `events::tests::real_reminders_survive_editing`, `#[ignore]`, doc comment "read-only, over the real data: `cargo test -- --ignored real_reminders`": for every `.ics` under `data_root()`, `read` is `Some` with as many events as calcard finds `VEVENT`s; for every reminder, `remove` gives the original lines minus exactly that block and every marker line, and the result still parses. Prints the number of files and reminders. It only reads.
- [ ] **Step 2: Run** `cargo test` — expected: does not compile.
- [ ] **Step 3: Implement.** `Store.files` becomes a `Vec` of a private struct holding the calendar index, path, `ICalendar` and `Option<Vec<reminders::Event>>`. An occurrence's index is the number of `VEvent` components before `ev.comp_id`, since calcard numbers components in file order. Where the count of events read differs from calcard's `VEvent` count, store `None`. `edit` uses `std::fs::read_to_string` and `rustop_common::write_atomic`, whose temporary name ends in `.tmp`.
- [ ] **Step 4: Run** `cargo test`, then `cargo test --release -- --ignored real_reminders --nocapture` — expected: all pass; about 3,290 files and 7,900 reminders. If a real file fails, fix the reader and add a made-up fixture of the same shape. Never copy event content into the repo, a commit or a report.
- [ ] **Step 5: Commit** `feat(fantical): occurrences know their file and reminders`.

### Task 4: Sync twice after a quick add

**Files:**
- Modify: `src/ui.rs:29-41` (`start_sync`) and its callers
- Test: `tests/headless_sync.rs`

**Interfaces:**
- Produces:

```rust
enum Sync { Events, WithMeta, Twice }
fn start_sync(tx: &mpsc::Sender<Req>, failed: &Arc<AtomicBool>, what: Sync);
```

- [ ] **Step 1: Change the test.** Rename S7 to `s7_quick_add_writes_one_file_and_syncs_twice`: after the opening sync and one quick add, `calls_done(&w, 3)` and `lines(&w) == ["sync", "sync", "sync"]`. Correct the other counts that follow a quick add (S9 waits for 2 calls after its first one).
- [ ] **Step 2: Run** `scripts/test-headless start && eval "$(scripts/test-headless env)"`, then `cargo test --release --test headless_sync -- --ignored --test-threads=1 s7` — expected: FAIL, wanted 3 calls and got 2. Each new shell needs the `eval` again.
- [ ] **Step 3: Implement.** `Twice` runs `write::sync_now()` a second time only if the first succeeded (upload, then pull the defaults back: spec M2), and fails if either does. `add()` uses `Twice`, the refresh button `WithMeta`, everything else `Events`.
- [ ] **Step 4: Run** the whole `headless_sync` and `headless_vdirsyncer` suites the same way, then `scripts/test-headless stop` — expected: all pass.
- [ ] **Step 5: Commit** `feat(fantical): a quick add pulls its default reminders straight back`.

### Task 5: The reminders row in the details card

**Files:**
- Modify: `src/ui.rs`, `../README.md` (the fantical section), `tests/headless/mod.rs`
- Create: `tests/headless_reminders.rs`; add it to the list of crates in `scripts/test-headless`

**Interfaces:**
- Consumes: `Occurrence.{file, event, title, all_day, cal}`, `reminders::{label, sorted, remove, add, Trigger}`, `quickadd::amount`, `write::edit`, `start_sync(…, Sync::Events)`, `Calendar.read_only`.
- Produces: `World::event_with(&self, cal_id, uid, summary, start, minutes, extra: &str) -> PathBuf` in the test helpers, `extra` being whole CRLF lines placed before `END:VEVENT`; `event` calls it with `""`.

Behaviour, in `details_card` after the repeat row and before the attendees, through `detail_row` with the glyph `\u{f009a}` (md-bell):

- One line per `sorted` reminder: `label(…)` in the card's main text size, and a frameless `×` at the right with the hover text `Remove this reminder`.
- Under them a single-line field with the hint `add: 15m, 2h, 1d`. Enter adds. It takes focus only on a click, and keeps it after an add.
- Text that `amount` refuses shows `a number and m, h or d: 15m, 2h, 1d` under the field and stays. An amount equal to a listed `Trigger::Start` writes nothing and clears the field.
- `write::edit` giving `Ok(true)`: clear the field and error, send `Req::Load`, `start_sync(Events)`, reset `last_sync`. `Ok(false)`: show `this event changed; reloaded` and send `Req::Load`. `Err(e)`: show `could not save: {e}` and keep the text.
- Errors use `t.warn` and the `↳ ` prefix, as in quick add.
- `event.waiting`: only the line `Fastmail's defaults, arriving with the next sync`.
- Read-only calendar: the labels only, and no row at all if there are none. `event` is `None`: no row.
- Act on `×` only if `clicked() && !double_clicked()`, so the second click of a double-click does not remove the row that moved up.
- New `App` fields hold the field's text and its error. Opening or closing a card clears both; a reload that keeps the card open does not.
- Escape in the card: with text in the field, clear text and error; otherwise close the card.
- `Focus::tick`'s `keep` is true while detached or while the field holds text.

- [ ] **Step 1: Write the failing headless tests** in `tests/headless_reminders.rs`, marked `#[ignore = "needs scripts/test-headless"]` like the others. Open the card with `key("Down")` and `key("Return")`, as W5 does. Take the positions of `×` and the field from a `w.shot(…)` and name them as constants.

  | Test | Asserts |
  |---|---|
  | `r1_x_removes_that_reminder_and_syncs` | with `-PT30M` and `-PT2H`, `×` on the first line leaves the file equal to the original minus that block; one more `sync` call follows |
  | `r2_typing_an_amount_adds_it` | click the field, type `15m\n`: the file has `TRIGGER:-PT15M` and the old reminders; then `45m\n` without another click adds that too |
  | `r3_bad_text_writes_nothing_and_stays` | `soon\n`: file unchanged, no sync; Escape leaves the card open, a second Escape closes the card |
  | `r4_read_only_shows_no_controls` | calendar id in the `readonly` config: clicks where `×` and the field would be change nothing |
  | `r5_waiting_defaults_cannot_be_edited` | fantical's marker line and no `VALARM`: the same clicks and typing change nothing |
  | `r6_typed_text_keeps_the_popup_open` | as W6 with `click_to_focus(true)` and `hold_keyboard`: with `15` typed in the field the popup survives a click on the filler; after Escape clears it, such a click closes the popup |
  | `r7_text_does_not_follow_to_another_event` | type `15` in one event's field, Back, open the next event, press Enter in its field: neither file changes |
  | `r8_double_click_removes_one` | a double-click on the first `×` of three leaves two. Use a double-click of `agent-desktop` if its command line has one, else two button presses sent in one call; the two must be under 300 ms apart or the test proves nothing |

- [ ] **Step 2: Run** `cargo test --release --test headless_reminders -- --ignored --test-threads=1` on the private desktop — expected: the tests that edit fail, since there is no row yet.
- [ ] **Step 3: Implement** the behaviour above.
- [ ] **Step 4: Run** `cargo test`, `cargo clippy --all-targets` and the full `scripts/test-headless` — expected: all pass, no warnings.
- [ ] **Step 5: README.** In the fantical section add "reminders" to what opening an event shows; add a **Reminders** paragraph (the row, `×`, the field, clock times on all-day events, a whole series changing together, the arriving state, and that Fastmail and the phone fire them, not fantical); change "Events cannot be edited or deleted here" to say that only an event's reminders can be changed here.
- [ ] **Step 6: Commit** `feat(fantical): see, add and remove reminders in an event's card`.

### Task 6: Look at it, and the checks against Fastmail

Done by the controller, not an implementer.

- [ ] **Step 1:** On the private desktop, screenshot the card in a dark and a light scheme with: three reminders, an all-day event, a long reminder label, the error line, a read-only calendar, the waiting line. Nothing overlaps or is cut off, and the `×` are readable in both.
- [ ] **Step 2:** Ask Matt for leave before the two checks that write throwaway 2030 events to his Fastmail (spec, "To verify", items 3 and 4): a calendar without default reminders, and a series with a moved occurrence on defaults. Delete the events afterwards and confirm each is gone from the server.
- [ ] **Step 3:** Ask Matt before merging to `main` and before `make install`.
