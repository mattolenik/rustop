# Fantical visual redesign — Design

Date: 2026-12-01
Status: approved 2026-12-01
Builds on: `2026-11-30-fantical-design.md` (behaviour unchanged unless stated)

## Intent

Matt has used Fantical and wants it to look **much closer to Fantastical**.
He chose direction **A** from browser mockups (2026-12-01): Fantastical's mini
window look, with a proportional font, in the existing Catppuccin colours.
This is a visual change only. Data, sync, keys, the parser's rules and window
behaviour stay as they are.

## Goals

- Proportional UI font (Noto Sans) instead of the Meslo monospace font.
- A Fantastical-style quick-add input: a rounded box where the recognised
  parts of the text are **coloured as you type**.
- A cleaner month grid, an event list with a time column and calendar-colour
  bars, plain-word day headers, and a details card with a colour band.

## Non-goals

- New features: editing, deleting, day ticker, week views.
- Changing what the parser accepts, or any data or sync behaviour.
- Light mode or themes.
- Changing the window size (380 × 640) or how sway places it.

## Anti-goals

- Colours in the input that disagree with what will be saved.
- Unreadable text: dark text on a dark calendar colour, or the reverse.
- Slower to open, or repainting while idle.
- Missing icon glyphs (tofu boxes).

## Approaches

1. **Restyle the existing egui drawing code (chosen).** Noto Sans font,
   painter-drawn grid, rows and band. The parser reports the byte ranges of
   what it recognised, and the input colours them with egui's `layouter`
   hook on `TextEdit`. No new dependencies.
2. A different toolkit with CSS-like styling (iced, Slint). Rejected: a
   rewrite that abandons the activity-monitor template.
3. A separate colouring pass in the UI that re-detects dates. Rejected: a
   second copy of the parser's rules that would drift from what is saved.

## The design (direction A; mockups in `.superpowers/brainstorm/`, `direction.html` card A and `details.html`)

### Fonts

- Proportional: Noto Sans (`/usr/share/fonts/noto/NotoSans-Regular.ttf`,
  plus `NotoSans-Bold.ttf` for headings and titles if egui can load it as a
  separate family; otherwise use Regular for everything). Meslo stays in the
  list *after* Noto as a fallback, so Nerd Font icons render. If Noto is
  missing, fall back to egui's built-in font (same rule as Meslo today).
- Times use digits of even width (Noto's digits are tabular), right-aligned in
  the time column.

### Quick-add input

- A rounded box (radius 10, fill MANTLE `#181825`, 1 px border SURFACE1),
  14 px text, at the top with a 12 px margin.
- **Coloured parts (my call on the colours):**
  date/time/range/duration in yellow `#f9e2af`; `@location` in green
  `#a6e3a1`; `#calendar` in the resolved calendar's colour (or red `#f38ba8`
  when it's an error, e.g. read-only); repeat words (`weekly`,
  `every tuesday`, `until …`) in mauve `#cba6f7`; `!alarm` in peach
  `#fab387`; `:: notes` in OVERLAY0 grey. The title, meaning whatever's left,
  stays in normal text colour.
- How: `quickadd::parse` also returns the byte ranges it consumed, each with a
  kind. The API addition is `pub struct Span { pub start: usize, pub end: usize, pub kind: SpanKind }`
  and `parse_with_spans(text, now) -> (Result<Draft, String>, Vec<Span>)`;
  `parse` stays as a thin wrapper so tests don't change. Spans are positions
  in the **original** text. The parser lowercases with `to_ascii_lowercase`,
  so positions line up. Spans are recorded even when the parse ends in an
  error, so partial input is still coloured.
- Under the box, a preview line: a chip with the calendar dot and name, then
  `Fri Dec 4 · 12:00–13:00` (plus `@ place` / `↻ weekly` / `🔔 15m` as
  today). Errors show in yellow as now.

### Month grid

- Header: `December 2026` bold 15 px left, `‹ ›` right in OVERLAY0.
- Weekday row `SU MO TU …` in 10.5 px OVERLAY0 caps.
- Day cells 30 px high. Today is a **filled red circle** (`#f38ba8`, 24 px)
  with bold dark number. The selected day (if not today) gets a 1.5 px blue
  ring. Other-month days in SURFACE2 `#585b70`. Up to 3 calendar dots under
  the number. Hover highlights with a SURFACE0 circle.

### Event list

- A 1 px SURFACE0 line separates the grid from the list.
- Day header: bold `Today` / `Tomorrow` / weekday name (`Thursday`) with the
  date in grey after it (`Dec 3`; for Today/Tomorrow `Tuesday, Dec 1`).
  Further than 6 days out: `Mon Dec 14` style. 12 px.
  (This replaces `agenda::day_heading`'s `TUE DEC 1` caps form; update its
  test.)
- Event row, 2 lines, about 38 px:
  - **time column** 42 px wide, right-aligned, 11 px: start above end
    (end in OVERLAY0). All-day events show `all-day` on one line.
  - **3 px calendar-colour bar**, rounded, full row height.
  - **title** 13.5 px semibold, single line with ellipsis. Second line
    11.5 px OVERLAY0: the location if any, else the calendar name (my call).
- Highlighted row: rounded SURFACE0 background (8 px radius). Hover: SURFACE0
  at lower alpha.
- Empty Today: "Nothing scheduled" in grey, indented to the title column.

### Details card

- `‹ Back` in blue at the top left.
- **Colour band**: rounded (12 px) block in the calendar's colour, holding
  the calendar name (11.5 px caps) and the title (21 px bold, wraps).
  **Text colour on the band is chosen by contrast (my call):** BASE
  `#1e1e2e` on light colours and TEXT `#cdd6f4` on dark ones (e.g. Calendar
  `#711A76`), using relative luminance with a 0.4 threshold.
- Rows separated by 1 px SURFACE0 lines, each with a Nerd Font icon in
  OVERLAY0 (from Meslo):
  - time: date line, then `19:30 – 00:00 (4 h 30 m)` or `All day`, plus the
    zone label when it differs (existing rule)
  - location
  - repeat (`agenda::repeat_text`)
  - people: organizer and attendees (organizer marked)
  - notes, with links in blue (existing `urls`/`open_url`)
- The zoom animation stays.

## Testing

- `quickadd`: a test per span kind, using the spec's sample inputs. For
  example `Lunch with Sam fri noon @ Joe's #fam !15m` gives spans whose texts
  are `fri noon` (date/time), `@ Joe's` (location), `#fam` (calendar) and
  `!15m` (alarm). Plus: spans don't overlap and lie on char boundaries for a
  non-ASCII title (`Café 🎉 tomorrow 3pm`). Existing parser tests stay green.
- `agenda::day_heading` new forms (Today / Tomorrow / weekday / far date).
- Band text contrast picks dark text on `#A6E3A1` and light text on
  `#711A76`.
- By hand: Matt looks at it. Check the open time and that idle CPU stays
  ~0 (same as now).

## Left to the builder

- Exact pixel spacing within the mockup's look.
- Which Nerd Font icons to use for time, place, repeat, people and notes.
- Whether to load Noto Sans Bold as its own family or fake bold with
  `RichText::strong`.
