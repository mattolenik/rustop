# Detach icon candidates

Icons drawn and picked on 2026-12-03 for the widget's Detach button. Kept as
candidates for other icons later.

- **Chosen:** `c2.svg` (round 2 #2, "Under the bar → column"), adjusted: the bar runs across both shapes, the column starts under it, and the corners are rounded 1 px. `detach_icon` in `src/ui.rs` paints it.
- `round1.html`: 24 candidates.
  - 1–14: Nerd Font glyphs from MesloLGM Nerd Font, listed in `nerd-font-glyphs.json`.
  - 15–19: `a1`–`a5`, window + arrow.
  - 20–24: `b1`–`b5`, docking / layout.
- `round2.html`: `c1`–`c3`, between 19 (`a5`) and 24 (`b5`).

The SVGs use a 16×16 grid with 1.5 strokes in Catppuccin TEXT (#cdd6f4) and BLUE (#89b4fa).
They use only lines, rounded rects and polylines, so egui's painter can redraw any of them.
The glyph pages need the Nerd Font installed locally.
