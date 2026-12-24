# Bar layout: show, hide and rearrange items — design

Date: 2026-12-19. Status: approved by Matt, 2026-12-19.

**Changed 2026-12-23, at Matt's request:** the left side is no longer separate. Its five items
(Apps, workspaces, workspace buttons, scratchpad, window title) are in the checklist, jiggle and
can be dragged, and an item of either side moves to the other once dragged past the middle of the
bar. The layout file gained a `left` list. What this document says below about the left side
being fixed describes the first version.

## Intent

Let Matt change what the right side of the bar shows, and in what order, from the bar itself.
Today the layout is code (`right_side` in `src/ui.rs`), and the first spec listed
configurability as a non-goal. This reverses that for the right side.

Matt did not say what prompted it. My guess: the right side has grown (tray, Bluetooth,
AirDrop, notifications) and every change of order or content is a rebuild.

## What Matt decided

- A **right-click on empty bar area** opens a context menu.
- The menu holds a **Rearrange** row and a **checklist of items**. Ticking and unticking is
  how items are added and removed. There is no settings window.
- **Rearrange mode:** the items jiggle, as icons do on macOS, to show they can be dragged. A
  plain left-button drag moves an item. **Escape** leaves the mode. (Matt first asked for
  drag while holding Meta and replaced it with this mode.)
- **Drag behaviour: lift and follow.** The grabbed item tracks the pointer along the bar,
  and its neighbours step aside as its middle passes theirs. On release it settles into the gap.
- **Items:** date and time stay one item, memory and swap stay one item, Bluetooth and
  AirDrop become separate items.
- **The left side is separate.** Items from the right cannot be dragged over there.

## Goals

- Twelve right-side items, each shown or hidden and placed independently. In today's order,
  left to right: `tray`, `airdrop`, `bluetooth`, `network`, `cpu`, `memory`, `brightness`,
  `volume`, `weather`, `clock`, `power`, `notifications`. (`right_side` draws right to left
  and adds Bluetooth before AirDrop, so AirDrop is the one on the left.)
- The layout survives a restart.
- With no layout file the bar looks as it does today, apart from the divider change below.
- Outside rearrange mode the bar costs what it costs today: it repaints only on input or a
  visible change.

## Non-goals

- Rearranging or hiding left-side items (Apps, workspaces, arrows, scratchpad, title). They
  don't jiggle and aren't in the checklist. (My reading of "separate"; Matt didn't correct it.)
- Moving an item between the two sides.
- Reordering individual tray icons: the tray is one item.
- Per-item settings, new kinds of items, user-defined items.
- A remove badge on items in rearrange mode. Removing is the checklist's job.
- Neighbours gliding aside. They snap in the first version; add a slide only if Matt finds the snap rough.
- A placeholder for an item that has nothing to show (no tray apps, no backlight, no
  Bluetooth adapter). It is in the checklist but not on the bar, so it can't be dragged until
  it appears. It keeps its place in the order.
- Watching the layout file for changes. It is read at startup and each time the context menu opens.
- A separate layout for the VNC desktop's bar. Both bars use the one file (see The layout file).

## Anti-goals (a failure even if it works)

- **The bar keeping the keyboard.** It takes exclusive keyboard focus during rearrange mode.
  If any exit path leaves it holding focus, Matt can't type anywhere. Every way out (Escape,
  Done, the layer surface being closed and recreated) must give focus back.
- **A layout file that stops the bar.** A missing, unreadable, corrupt or stale file must
  never prevent startup or blank the right side.
- **Losing the layout** to a half-written file.
- **A test run rewriting Matt's real layout** (see Constraints).
- Higher idle cost outside rearrange mode.

## Constraints

- Everything in `AGENTS.md` still holds: test anything that draws, clicks or places windows
  on the headless sway, never on the live session.
- The headless sway keeps the live `XDG_CONFIG_HOME`, so a headless bar would save over
  Matt's real layout. Headless runs must point the bar's layout at a scratch location. How is
  left to the builder (for example starting the test bar with its own `XDG_CONFIG_HOME`); the
  `AGENTS.md` example must be updated to match.
- No new dependencies. `serde_json` is already there for the file.
- egui 0.38. Checked in its source: `TextShape::with_angle_and_anchor` and `Mesh::rotate`
  exist, so text and icons can be rotated.

## Approaches

**How rearranging is triggered**

1. Drag while holding Meta (Matt's first idea). The bar never has keyboard focus, so it
   would rely on sway sending modifier state to the surface under the pointer, which is
   untested. Matt's sway config also has `bindsym --whole-window $mod+button1 nop`, which may
   swallow the press before the bar sees it.
2. **A rearrange mode entered from the menu** (chosen by Matt). Needs neither of those, and
   the jiggle makes the mode visible.

**Where add and remove live**

1. **A checklist in the context menu** (chosen by Matt). Reuses the tray's popup menu, which
   already draws check marks.
2. A separate settings window. Room for other settings later, but a new surface whose item
   list would duplicate rearrange mode.

**How a drag behaves**

1. **Lift and follow** (chosen by Matt). The macOS behaviour; you always see where the item will land.
2. Hop slot to slot: the item stays in the row and jumps over a neighbour as the pointer
   crosses it. Least code, but jerky and prone to flicker with items of very different widths.
3. Insertion line: nothing moves until release. Stable, but reads like a file manager and
   hides the result until the drop.

## Design

### Items and the layout

Each of the twelve items gets a stable id (the names above) and a display name for the
checklist. The layout is an ordered list of all twelve ids plus the set of hidden ones. A
hidden item keeps its position, so ticking it again puts it back where it was.

`right_side` stops being a fixed sequence: it walks the layout and draws each visible item
with that item's existing drawing code, moved into a function per item. Each item keeps its
current content, colours, click, wheel and popup behaviour.

Bluetooth and AirDrop draw independently. AirDrop still reads Bluetooth's state: grey while
Bluetooth is off, absent with no adapter, whether or not the Bluetooth item is shown. (My
call: AirDrop needs Bluetooth to work.)

**Dividers (my call, changes today's look slightly):** one `│` between every two adjacent
visible items, with the usual gaps. Today power and notifications have no divider between
them and power has 10 px of extra margin; both special cases go, so a divider appears between
those two. Spacing inside an item (date to time, swap to memory, flush tray icons) stays.

### The context menu

- Opens on a right-click that lands on no item: gaps, dividers, the empty stretch in the
  middle. The window title counts as empty area, since it does nothing when clicked. (My call.)
- Opens under the bar at the pointer's x, using the tray menu's popup, look and behaviour:
  Escape or a click elsewhere closes it.
- Rows: `Rearrange`, a separator, then the twelve items in their current order, each with a
  check mark when shown. In rearrange mode the first row reads `Done`.
- Ticking a row shows or hides the item at once, saves, and **leaves the menu open** so
  several can be changed. `Rearrange` and `Done` close it. (My call.)
- All twelve can be hidden, including power and notifications.

### Rearrange mode

- Entered from `Rearrange`. Left by Escape or `Done`.
- The bar takes exclusive keyboard focus for the whole mode, as it already does while a
  menu is open, so it hears Escape. sway's own key bindings keep working; typing into windows
  does not until the mode ends. Opening and closing the context menu inside the mode must not
  drop that focus.
- **Jiggle:** every visible right-side item rocks a degree or two about its own centre,
  continuously, neighbours out of phase. A multi-part item (clock, memory, tray) rocks as one
  rigid piece. The bar repaints every frame while the mode is on, at its existing 60 Hz cap,
  and stops when it ends. If rigid rotation proves awkward in egui, fall back to a small
  up-and-down wobble and tell Matt.
- **Clicks only drag.** In the mode no right-side item opens a popup, reacts to the wheel or
  opens a tray menu. The left side keeps working normally. (My call.)
- **Dragging:** pressing the left button on an item lifts it. It follows the pointer
  horizontally, clamped to the right side's span, and its slot stays open as a gap. When the
  lifted item's centre passes a neighbour's centre, that neighbour snaps to the other side of
  the gap. On release the item settles into the gap and the layout is saved. Hidden items are
  skipped over: the dragged item moves relative to visible neighbours only.
- Escape during a drag drops the item where the gap is, saves, and leaves the mode. (My call.)

### The layout file

- `$XDG_CONFIG_HOME/statusbar/layout.json`, else `~/.config/statusbar/layout.json` (the
  convention `~/widgets/woodhouse` uses for its config). Shape:
  `{ "right": ["tray", "airdrop", …], "hidden": ["brightness"] }`.
- Saved after every drop and every tick, written to a temporary file in the same directory
  and renamed into place. The directory is created if missing.
- **One file for every bar (my call).** The VNC sway runs its own bar as the same user
  (commit `0e0e587`), and it resolves the same path. So that neither bar saves a stale copy
  over the other's changes, the file is read at startup **and again each time the context
  menu opens**. Every edit starts from that menu (ticks happen in it, rearrange mode is
  entered from it), so an edit always starts from what is on disk. The other bar picks the
  change up the next time its menu opens or it restarts. Not per-compositor files:
  `WAYLAND_DISPLAY` names depend on start order, so the layouts could swap between desktops.
  If the re-read fails, the bar keeps the layout it has in memory.
- Missing file: today's order, nothing hidden. Unreadable or corrupt file: the same, with one
  line on stderr; the file is left alone until the next change saves over it.
- Unknown ids in the file are ignored. A known id missing from it (an item added in a later
  version) is shown, at the left end of the right side. (My call.)
- A save that fails logs one line and the bar carries on with the layout in memory.

## Testing

Pure tests, in the style `src/ui.rs` already uses (synthetic egui passes, item rects by key):

- The layout's order decides the items' left-to-right order; hidden items are absent.
- A simulated press, move past a neighbour's centre, and release reorders the layout.
- In rearrange mode a click on an item produces no action.
- Layout file handling: missing, corrupt, unknown ids, missing ids, round trip, and a file
  changed on disk being picked up when the menu opens.
- The menu's rows and check marks follow the layout; a tick toggles; `Rearrange` becomes `Done`.

On the headless sway: right-click on empty area opens the menu; a tick hides an item (screenshot);
Rearrange then Escape returns keyboard focus to the previously focused window; a drag moves an
item and the saved file shows the new order. The click helper (`examples/click.rs`) only
clicks today, so it needs a press-move-release form.

The jiggle's feel can't be judged from a screenshot. Matt judges it on the live bar after install.

## Left to the builder

- Module layout, where the mode and drag state live, and how Escape reaches the UI from the
  keyboard handler.
- The jiggle's angle, speed and phase. Keep the ends of wide items from swinging more than a
  couple of pixels.
- How the lifted item is marked (brighter, or simply no longer jiggling).
- How the headless bar is pointed at a scratch layout file.
- The order of releasing and retaking keyboard focus when `Rearrange` is clicked in the menu:
  the menu's close currently sets keyboard interactivity back to none.
