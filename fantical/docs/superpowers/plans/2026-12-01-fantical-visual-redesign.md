# Fantical Visual Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the Fantical popup look like Fantastical's mini window (direction A): proportional font, a coloured quick-add input, a cleaner grid and list, and a details card with a colour band.

**Architecture:** The parser also reports the byte ranges it recognised (`Span`s), and the input colours them through egui's `TextEdit::layouter`. `theme.rs` loads Noto Sans and gains a contrast helper. `agenda::day_heading` switches to word headers. `ui.rs` redraws the grid, rows and card with the painter. Data, sync, keys and window behaviour are unchanged.

**Tech Stack:** Rust 2024, eframe/egui 0.37. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-01-fantical-visual-redesign-design.md` (read it; mockups: `.superpowers/brainstorm/*/content/direction.html` card A and `details.html`, if present).

## Global Constraints

- No new dependencies. Window stays 380 × 640; behaviour unchanged (Escape levels, sync on open/refocus, quick-add Enter).
- Fonts: proportional = `/usr/share/fonts/noto/NotoSans-Regular.ttf` first, then Meslo `/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf` as fallback (Nerd icons); bold family `"bold"` = `/usr/share/fonts/noto/NotoSans-Bold.ttf` (then Meslo). Missing files are skipped silently, falling back to egui's built-in font.
- Colours (Catppuccin Mocha): BASE `#1e1e2e`, MANTLE `#181825`, SURFACE0 `#313244`, SURFACE1 `#45475a`, SURFACE2 `#585b70`, OVERLAY0 `#6c7086`, TEXT `#cdd6f4`, BLUE `#89b4fa`, YELLOW `#f9e2af`, GREEN `#a6e3a1`, MAUVE `#cba6f7`, PEACH `#fab387`, RED `#f38ba8`.
- Input span colours: Date → YELLOW, Location → GREEN, Calendar → the resolved calendar's colour (RED when `resolve` errs), Repeat → MAUVE, Alarm → PEACH, Notes → OVERLAY0; uncoloured text → TEXT.
- All displayed times stay 24-hour `%H:%M`.
- `cargo clippy --all-targets` warning-free; all existing tests stay green.

## Review Focus

1. **Non-ASCII text around recognised parts** (`Café 🎉 tomorrow 3pm`): spans lie on char boundaries and the input must not panic when colouring. Test in Task 1.
2. **Half-typed input that doesn't parse yet** (`Lunch fri` with no time, or `#hol`): parts already recognised are still coloured; the error shows below. Test in Task 1.
3. **A calendar with no colour file** (`color: None` → BLUE): band text stays readable. Test in Task 2.
4. **Long titles and locations** in list rows and the card: ellipsis in rows, wrapping in the card, never overflow the 380 px window. Manual check in Task 3.
5. **Noto Sans missing:** the app still starts, using egui's built-in font. Checked by reading `theme::apply` in Task 2's review (missing files are skipped, `"bold"` always defined).

---

### Task 1: Parser spans

**Files:** Modify `src/quickadd.rs`.

**Interfaces — Produces:**
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind { Date, Location, Calendar, Repeat, Alarm, Notes }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span { pub start: usize, pub end: usize, pub kind: SpanKind }   // byte range in the ORIGINAL `text`
pub fn parse_with_spans(text: &str, now: NaiveDateTime) -> (Result<Draft, String>, Vec<Span>)
pub fn parse(text: &str, now: NaiveDateTime) -> Result<Draft, String>        // = parse_with_spans(..).0
```
Spans are sorted by `start`, non-overlapping, on char boundaries, and are returned even when the result is `Err` (everything recognised before the error). Date covers dates, times, ranges, durations, "all day" and connector words the parser consumed with them (e.g. `at` in `at 3pm`, `for` in `for 90 min`); Repeat covers `daily…`, `every …` and `until <date>`; Location covers from `@` to its end; Notes covers from `::` to the end.

Approach: make `cut` replace `a..b` with `b - a` spaces (same byte length) so positions in `s` stay aligned with the original; map back by subtracting the leading padding (`s` is `" " + text.trim() + " "`, so `orig = pos - 1 + (text.len() - text.trim_start().len())`). Record one `Span` per cut site with its kind, and for the `::` and `@` truncations. If padding with spaces changes any existing test result, stop and report (don't adjust the tests).

- [ ] **Step 1: Failing tests** (now = 2026-11-28 10:00; helper `texts(input) -> Vec<(SpanKind, &str)>` slicing the input by each span):
  - `spans_by_kind`: `"Lunch with Sam fri noon @ Joe's #fam !15m"` → contains `(Date, "fri noon")` or `(Date, "fri")`+`(Date, "noon")` (either is fine: assert the concatenated Date texts with spaces removed equal `"frinoon"`), `(Location, "@ Joe's")`, `(Calendar, "#fam")`, `(Alarm, "!15m")`; no span covers `"Lunch with Sam"`.
  - `spans_repeat_and_notes`: `"Pay rent monthly 12/1 until 6/1/27 :: from checking"` → Repeat texts include `"monthly"` and a span containing `"until 6/1/27"`; Date includes `"12/1"`; `(Notes, ":: from checking")`.
  - `spans_non_ascii` (Review Focus 1): `"Café 🎉 tomorrow 3pm"` → every span satisfies `input.is_char_boundary(start) && input.is_char_boundary(end)`; Date texts = `"tomorrow"`, `"3pm"` (or one span `"tomorrow 3pm"`).
  - `spans_on_error` (Review Focus 2): `"Lunch #hol"` with `parse_with_spans` → `.0` is `Err("no date or time found")` and spans contain `(Calendar, "#hol")`.
  - `spans_sorted_disjoint`: for the inputs above, spans are sorted and `w[0].end <= w[1].start`.
  - `leading_whitespace_offset`: `"  Gym 7am"` → `(Date, "7am")` sliced from the original string.
- [ ] **Step 2:** `cargo test quickadd` → new tests fail (no `parse_with_spans`).
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** `cargo test` → all green (existing 53 + new).
- [ ] **Step 5: Commit** `feat: parser reports recognised spans`.

### Task 2: Theme fonts and contrast, word day headers

**Files:** Modify `src/theme.rs`, `src/agenda.rs`.

**Interfaces — Produces:**
```rust
// theme.rs
pub const SURFACE2: Color32; pub const GREEN: Color32; pub const MAUVE: Color32; pub const PEACH: Color32; pub const RED: Color32;
pub fn on_color(bg: Color32) -> Color32   // BASE when relative luminance of bg > 0.4, else TEXT
pub fn bold() -> egui::FontFamily         // FontFamily::Name("bold".into())
// agenda.rs (return type changes from String)
pub fn day_heading(date: NaiveDate, today: NaiveDate) -> (String, String)   // (bold word, grey date)
```
`day_heading` changes its return to a pair so the UI can style the two parts: `("Today", "Tuesday, Dec 1")`, `("Tomorrow", "Wednesday, Dec 2")`, within 6 days `("Thursday", "Dec 3")`, further `("Mon", "Dec 14")`, earlier than today `("Mon", "Nov 23")`. Relative luminance: sRGB → linear per channel, `0.2126 R + 0.7152 G + 0.0722 B`.

`theme::apply`: proportional family = Noto Regular then Meslo; monospace = Meslo; `"bold"` family = Noto Bold then Meslo (egui requires every named family used to exist: always define `"bold"`, falling back to the proportional list if Noto Bold is missing). Remove the `insert(0, "meslo")` into Proportional.

- [ ] **Step 1: Failing tests:**
  - `on_color_contrast` (Review Focus 3): `on_color(Color32::from_rgb(0xa6,0xe3,0xa1)) == BASE`; `on_color(Color32::from_rgb(0x71,0x1a,0x76)) == TEXT`; `on_color(BLUE) == BASE`; `on_color(BASE) == TEXT`.
  - `day_heading_words` (replaces `labels`' two `day_heading` asserts): today 2026-12-01 → `(Today, "Tuesday, Dec 1")`; 12-02 → `("Tomorrow", "Wednesday, Dec 2")`; 12-03 → `("Thursday", "Dec 3")`; 12-07 → `("Monday", "Dec 7")`; 12-14 → `("Mon", "Dec 14")`; 11-23 → `("Mon", "Nov 23")`.
- [ ] **Step 2:** fails. **Step 3:** implement (update the `ui.rs` call site minimally so it compiles: join the pair with a space for now). **Step 4:** `cargo test` green, clippy clean.
- [ ] **Step 5: Commit** `feat: Noto Sans fonts, contrast helper, word day headers`.

### Task 3: Redraw the popup (direction A)

**Files:** Modify `src/ui.rs`.

**Interfaces — Consumes:** `quickadd::parse_with_spans`, `Span`, `SpanKind` (Task 1); `theme::{on_color, bold, SURFACE2, GREEN, MAUVE, PEACH, RED}`, `agenda::day_heading -> (String, String)` (Task 2); existing `events::resolve`, `agenda::{time_label, repeat_text, preview}`, `zone_label`, `when_text`, `urls`, `open_url`.

Follow the spec section by section ("Quick-add input", "Month grid", "Event list", "Details card"); its pixel values are the targets. Specifics the spec leaves to this task:
- Store the spans next to `draft` (`spans: Vec<Span>`), recomputed on each text change from `parse_with_spans`; colour Calendar spans with the resolved calendar's colour or RED on `resolve` error.
- The `TextEdit` layouter builds a `LayoutJob` over `text` from the spans (uncoloured gaps in TEXT), 14 px proportional, inside a `Frame` with fill MANTLE, 1 px SURFACE1 stroke, corner radius 10, inner margin 9×12; the TextEdit itself frameless.
- Preview line: calendar chip (rounded SURFACE0, dot + name in the calendar colour) then the rest of `agenda::preview` minus the title and calendar name; keep yellow error text as now.
- Grid today = filled RED circle radius 12 with bold BASE number; selected (≠ today) = 1.5 px BLUE ring; hover = SURFACE0 circle; other-month numbers SURFACE2; weekday row caps OVERLAY0 10.5 px.
- Rows: 38 px; time column 42 px right-aligned (start TEXT, end OVERLAY0, 11 px; `all-day` single line); 3 px bar in calendar colour; title 13.5 px `bold()` family, ellipsized; second line location or else calendar name, 11.5 px OVERLAY0; highlight SURFACE0 rounded 8.
- Card: `‹ Back` BLUE; band in calendar colour, corner 12, text `on_color(band)`: calendar name 11.5 px caps then title 21 px `bold()` wrapping; then rows separated by 1 px SURFACE0 with Nerd Font icons in OVERLAY0 (time, location, repeat, people, notes); time row second line `HH:MM – HH:MM (Xh Ym)` or `All day`, plus zone label.

- [ ] **Step 1:** Implement. `cargo build --release`, `cargo test`, `cargo clippy --all-targets` clean.
- [ ] **Step 2:** Add a unit test for any new pure helper (e.g. duration text `4 h 30 m`, span → colour mapping) with exact expected strings/colours.
- [ ] **Step 3: Launch check:** `timeout 8 cargo run --release` on the live session starts without panics; record time to first frame (was 73 ms). Do not move focus between windows. List the visual checks (Review Focus 4 and 5, plus each spec section) for Matt.
- [ ] **Step 4: Install** `cargo install --path . --root ~/.local`.
- [ ] **Step 5: Commit** `feat: Fantastical-style redesign of the popup`.
