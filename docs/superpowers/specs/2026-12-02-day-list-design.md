# Day list under a fixed-height graph (short design)

Date: 2026-12-02. Extends `2026-12-02-precip-graph-design.md`.

## Decided with Matt

- The chance-of-rain graph is a fixed ~350 px tall instead of filling the column.
- Below it, the 7-day forecast is a vertical list of rows (today first); the bottom
  row of day buttons (tiles) is removed.
- Rows stay clickable to switch the day (Today returns to today).

## My calls (Matt agreed "the rest looks right")

- Row: weekday (`Today` for today) + `Mon DD`, condition icon, `hi° / lo°`, chance %.
  Selected row highlighted (SURFACE1), hover tinted (SURFACE0).
- Up/Down move the selected day as well as Left/Right.
- Footer (`updated …` + Open-Meteo credit) stays pinned at the bottom.
- When the column is too short, the content above the footer scrolls (graph keeps
  its height); the scroll area never scrolls by dragging, so drags stay on the graph.

## Approaches

Only one sensible way: reuse `view::tiles` for the rows and the existing day
selection (`select_day`); a table/grid crate adds nothing. Only `src/ui.rs` changes.
