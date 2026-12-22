# Bar Layout Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let Matt show, hide and reorder the bar's twelve right-side items from a right-click menu and a jiggling rearrange mode, with the layout saved to a file.

**Architecture:** A new `src/layout.rs` owns the item ids, the ordered layout, its JSON file and the edit state (`Arrange`). `right_side` in `src/ui.rs` stops being a fixed sequence and walks the layout, calling one draw function per item. The context menu reuses the tray's popup menu under a reserved address; rearrange mode is UI state that asks `src/wl` for exclusive keyboard focus through `wl::Frame` and hears Escape as an egui key event.

**Tech Stack:** Rust 2024, egui 0.38 + egui_glow, smithay-client-toolkit 0.21, serde_json. No new crates.

**Spec:** `docs/superpowers/specs/2026-12-19-bar-layout-design.md`. Read it first; this plan argues from it.

## Global Constraints

- No new dependencies. egui stays at 0.38.
- `AGENTS.md` holds: anything that draws, clicks or places windows is tested on the headless sway from `scripts/headless`, never on the live session. Never move the live cursor.
- No test, unit or headless, may write `~/.config/statusbar/layout.json`. Unit tests write under `std::env::temp_dir()`; the headless bar uses `STATUSBAR_LAYOUT` (Task 3).
- Item ids, exactly: `tray`, `airdrop`, `bluetooth`, `network`, `cpu`, `memory`, `brightness`, `volume`, `weather`, `clock`, `power`, `notifications`. That is also the default order, left to right.
- Outside rearrange mode the bar must not request repaints it doesn't request today.
- The left side (`left_side`) keeps its behaviour in every task, apart from the title and dividers no longer sensing clicks (Task 3).
- Commit after each task: `feat:`/`test:`/`docs:` subject in the repo's style, ending with `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.
- `cargo test` must pass at the end of every task.

## Review Focus

Conditions the spec implies but doesn't spell out, most likely first. Each is pinned by a test in the task named.

1. **A layout file with the wrong shape** (duplicate ids, `"right"` not a list, non-string entries, an id only in `"hidden"`): the bar starts with a complete, duplicate-free order. → Task 1.
2. **An item vanishes mid-drag** (the dragged tray empties, volume goes away): the drag ends, nothing stays lifted, no panic. → Task 5.
3. **The pointer leaves the bar during a drag** (egui `PointerGone`): the item drops into its gap and the layout is saved. → Task 5.
4. **Every item hidden:** the bar still draws, a right-click on the right-hand area still opens the menu, rearrange mode with nothing to drag still ends on Escape. → Tasks 3 and 4.
5. **The save fails** (config directory unwritable, path blocked by a file): no panic, the in-memory layout stays in effect. → Task 1.

---

### Task 1: The layout and its file

**Files:**
- Create: `src/layout.rs`
- Modify: `src/main.rs` (add `mod layout;`)

**Interfaces:**
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item { Tray, Airdrop, Bluetooth, Network, Cpu, Memory, Brightness, Volume, Weather, Clock, Power, Notifications }
impl Item {
    /// Default order, left to right.
    pub const ALL: [Item; 12];
    pub fn id(self) -> &'static str;    // "tray", "airdrop", … (Global Constraints)
    pub fn name(self) -> &'static str;  // "Tray", "AirDrop", "Bluetooth", "Network", "CPU", "Memory",
                                        // "Brightness", "Volume", "Weather", "Clock", "Power", "Notifications"
}
/// `order` always holds all twelve items, each once.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout { pub order: Vec<Item>, pub hidden: HashSet<Item> }
impl Default for Layout;                         // Item::ALL, nothing hidden
impl Layout {
    pub fn parse(json: &str) -> Option<Layout>;  // None unless a JSON object
    pub fn to_json(&self) -> String;             // {"right":[…],"hidden":[…]}, hidden in `order`'s order
    pub fn visible(&self) -> impl Iterator<Item = Item> + '_;  // `order` minus hidden
    pub fn toggle(&mut self, item: Item);        // hide or show; position unchanged
    pub fn swap(&mut self, a: Item, b: Item);    // exchange the two positions in `order`
}
/// `$STATUSBAR_LAYOUT` if set (test hook), else `$XDG_CONFIG_HOME/statusbar/layout.json`,
/// else `$HOME/.config/statusbar/layout.json`.
pub fn path() -> PathBuf;
/// None when the file is missing or unusable; logs one line to stderr only when unusable.
pub fn load(path: &Path) -> Option<Layout>;
/// Creates the directory, writes `<path>.tmp` beside it, renames into place.
pub fn save(path: &Path, l: &Layout) -> std::io::Result<()>;
/// The right side's layout and its edit state, owned by main.
#[derive(Debug, Default)]
pub struct Arrange { pub layout: Layout, pub on: bool, pub drag: Option<Drag> }
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag { pub item: Item, /// Pointer x minus the item's left edge at the press.
                  pub grab: f32 }
```

`parse` rules (spec, "The layout file"): unknown ids are dropped; a repeated id keeps its first position; known ids missing from `"right"` go at the **front** in `Item::ALL` order; `"hidden"` entries that are unknown are dropped; a missing or wrong-typed `"right"` or `"hidden"` counts as empty.

- [ ] **Step 1: Write the failing tests** in `src/layout.rs` (`#[cfg(test)] mod tests`)

```rust
fn ids(l: &Layout) -> Vec<&'static str> { l.order.iter().map(|i| i.id()).collect() }

#[test]
fn default_is_todays_order() {
    assert_eq!(ids(&Layout::default()), ["tray", "airdrop", "bluetooth", "network", "cpu", "memory", "brightness", "volume", "weather", "clock", "power", "notifications"]);
    assert!(Layout::default().hidden.is_empty());
}

#[test]
fn round_trip() {
    let mut l = Layout::default();
    l.swap(Item::Cpu, Item::Clock);
    l.toggle(Item::Brightness);
    assert_eq!(Layout::parse(&l.to_json()), Some(l.clone()));
    l.toggle(Item::Brightness);
    assert!(l.hidden.is_empty());
    assert_eq!(l.visible().count(), 12);
}

#[test]
fn parse_repairs_the_order() {
    // Unknown and repeated ids go; ids the file doesn't name are added at the left end.
    let l = Layout::parse(r#"{"right":["power","bogus","cpu","power",7],"hidden":["cpu","bogus"]}"#).unwrap();
    assert_eq!(l.order.len(), 12);
    assert_eq!(&ids(&l)[10..], ["power", "cpu"]);
    assert_eq!(ids(&l)[0], "tray");
    assert_eq!(l.hidden, HashSet::from([Item::Cpu]));
    // Wrong shapes fall back to the default order rather than failing.
    assert_eq!(Layout::parse(r#"{"right":"tray","hidden":3}"#), Some(Layout::default()));
    assert_eq!(Layout::parse("{}"), Some(Layout::default()));
    assert_eq!(Layout::parse("[1,2]"), None);
    assert_eq!(Layout::parse("not json"), None);
}

#[test]
fn load_and_save() {
    let dir = std::env::temp_dir().join(format!("statusbar-layout-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("sub/layout.json");
    assert_eq!(load(&file), None); // missing
    let mut l = Layout::default();
    l.toggle(Item::Power);
    save(&file, &l).unwrap(); // creates sub/
    assert_eq!(load(&file), Some(l));
    assert!(!dir.join("sub/layout.json.tmp").exists());
    std::fs::write(&file, "{ truncated").unwrap();
    assert_eq!(load(&file), None); // corrupt
    // A file where the directory should be: the save fails, it doesn't panic.
    std::fs::write(dir.join("blocker"), "").unwrap();
    assert!(save(&dir.join("blocker/layout.json"), &Layout::default()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
```

- [ ] **Step 2: Run** `cargo test layout::` — expected: fails to compile (`Layout` not defined).
- [ ] **Step 3: Implement** the interface above with `serde_json::Value` (no derive; the crate has no `serde` dependency). `path()` reads the three environment variables in the order given.
- [ ] **Step 4: Run** `cargo test layout::` — expected: 4 passed.
- [ ] **Step 5: Commit** `feat: bar layout model and file`.

---

### Task 2: The right side draws from the layout

**Files:**
- Modify: `src/ui.rs` (`bar`, `right_side`, tests), `src/main.rs` (create the `Arrange`, pass it to `ui::bar`)

**Interfaces:**
- Consumes: `layout::{Arrange, Item, Layout}` from Task 1.
- Produces:
  - `pub fn bar(ui: &mut Ui, s: &BarState, a: &mut Arrange, icons: &HashMap<String, TextureHandle>, frame: &mut wl::Frame) -> Vec<Action>` (new third parameter).
  - `fn shows(item: Item, s: &BarState) -> bool`: whether the item has anything to draw now (`Tray`: tray non-empty; `Airdrop` and `Bluetooth`: `s.bt != Bt::Hidden`; `Network`: any entry other than `Net::Hidden`; `Cpu`, `Memory`, `Brightness`, `Volume`: the field is `Some`; `Weather`, `Clock`, `Power`, `Notifications`: always).
  - `fn draw_item(ui: &mut Ui, item: Item, s: &BarState, icons: &HashMap<String, TextureHandle>, frame: &mut wl::Frame, acts: &mut Vec<Action>, right: f32)`: one item's existing drawing and interaction code, moved unchanged out of `right_side`.
  - Each drawn item's full rect is recorded for tests as `item:<id>` (for example `item:cpu`), next to the existing keys.
  - Test helper `fn pass_with(ctx: &egui::Context, s: &BarState, a: &mut Arrange, events: Vec<Event>) -> (Vec<Action>, wl::Frame)`; the existing `pass` becomes a wrapper using `Arrange::default()`.
  - In `main.rs` the `Arrange` is shared between the `draw` and `draw_menu` closures the way `state` is (`Rc<RefCell<…>>`), starting as `Arrange::default()`. Loading the file comes in Task 3.

Layout rules for `right_side`: still right to left, `PAD` at the right edge; the items are `a.layout.visible()` filtered by `shows`, reversed; one `sep` between every two of them and nothing else between items. The two special cases around power (`gap(ui, GAP)` with no divider before notifications, and `gap(ui, GAP + 10.0)`) are deleted. Spacing inside an item stays (time/date 21 px, swap/memory 21 px, flush tray icons). AirDrop takes its colour from `s.bt` exactly as today, independently of whether Bluetooth is hidden.

- [ ] **Step 1: Write the failing tests** in `src/ui.rs` tests

```rust
fn xs(keys: &[&str]) -> Vec<f32> {
    keys.iter().map(|k| test_rects::get(k).unwrap_or_else(|| panic!("no rect for {k}")).center().x).collect()
}

#[test]
fn layout_orders_and_hides_right_items() {
    let mut s = state(Vec::new());
    s.bt = Bt::On;
    let ctx = egui::Context::default();
    let mut a = Arrange::default();
    test_rects::clear();
    pass_with(&ctx, &s, &mut a, Vec::new());
    // Today's order: AirDrop left of Bluetooth, then CPU … notifications at the far right.
    let x = xs(&["item:airdrop", "item:bluetooth", "item:cpu", "item:weather", "item:clock", "item:power", "item:notifications"]);
    assert!(x.is_sorted(), "{x:?}");
    assert!(test_rects::get("item:volume").is_none()); // nothing to show

    a.layout.swap(Item::Cpu, Item::Clock);
    a.layout.toggle(Item::Bluetooth);
    test_rects::clear();
    pass_with(&ctx, &s, &mut a, Vec::new());
    let x = xs(&["item:airdrop", "item:clock", "item:weather", "item:cpu", "item:power"]);
    assert!(x.is_sorted(), "{x:?}");
    assert!(test_rects::get("item:bluetooth").is_none());
    assert!(test_rects::get("item:airdrop").is_some()); // AirDrop doesn't need the Bluetooth item
}

#[test]
fn all_hidden_still_draws() {
    let s = state(Vec::new());
    let mut a = Arrange::default();
    for i in Item::ALL { a.layout.toggle(i); }
    test_rects::clear();
    pass_with(&egui::Context::default(), &s, &mut a, Vec::new());
    assert!(test_rects::get("item:clock").is_none());
    assert!(test_rects::get("ws:1").is_some());
}
```

- [ ] **Step 2: Run** `cargo test ui::` — expected: fails to compile (`pass_with`, `Arrange` in `ui`).
- [ ] **Step 3: Implement** the Produces list. The existing tests (`clicks_map_to_actions`, the tray tests) must pass unchanged apart from going through the new `pass`.
- [ ] **Step 4: Run** `cargo test` — expected: all pass.
- [ ] **Step 5: Look at it.** On the headless sway (`AGENTS.md`), build, start the bar, `grim -g "2560,0 2560x48"` and read the picture: same items in the same order as before, with a `│` now between power and notifications.
- [ ] **Step 6: Commit** `feat: right side drawn from a layout`.

---

### Task 3: The context menu

**Files:**
- Modify: `src/ui.rs`, `src/main.rs`, `scripts/headless`, `AGENTS.md`

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces:
  - `pub const BAR_MENU: &str = "bar";` in `src/ui.rs`: the reserved menu address (tray addresses are D-Bus names, so it cannot collide).
  - `pub fn bar_menu(a: &Arrange) -> Vec<TrayEntry>`: row id `0` labelled `Rearrange` (or `Done` when `a.on`), one separator, then one row per item in `a.layout.order` with `id = 1 + position in Item::ALL`, `label = item.name()`, `checked = Some(shown)`. All rows `enabled`.
  - `pub fn bar_menu_click(a: &mut Arrange, id: i32) -> bool`: id `0` flips `a.on`, clears `a.drag`, returns `true` (close the menu); an item id toggles it in the layout and returns `false` (menu stays open); any other id returns `false`.
  - `bar` sets `frame.menu = Some((rect, BAR_MENU.into()))` on a right-click that no item took, where `rect` is zero-width at the pointer's x spanning the bar's height.

How empty area is detected: before either side is drawn, `bar` registers a click-sensing background over the whole bar; items drawn later sit on top and take their own clicks. `sep` and the window title stop sensing clicks (hover only), so a right-click on a divider or on the title reaches the background.

`main.rs` wiring:
- At startup `Arrange.layout = layout::load(&layout::path()).unwrap_or_default()`.
- Where `draw` reacts to `frame.menu`: for `BAR_MENU`, reload the layout from the file (keep the in-memory one if `load` returns `None`) instead of sending `tray::Cmd::MenuOpened`.
- In `draw_menu`: for `BAR_MENU`, draw `ui::menu(ui, &ui::bar_menu(&a))`; on a click call `bar_menu_click`, save after an item toggle, return `None` only when it returned `true`. A failed save logs one `statusbar: …` line and changes nothing else.

Headless scratch layout: the `env` file `scripts/headless start` writes also exports `STATUSBAR_LAYOUT=$dir/layout.json`, and `start` deletes that file. Add one bullet to `AGENTS.md` saying a headless bar saves its layout there, never to `~/.config`.

- [ ] **Step 1: Write the failing tests** in `src/ui.rs` tests

```rust
#[test]
fn bar_menu_rows_and_clicks() {
    let mut a = Arrange::default();
    let rows = bar_menu(&a);
    assert_eq!(rows.len(), 14);
    assert_eq!((rows[0].id, rows[0].label.as_str(), rows[0].checked), (0, "Rearrange", None));
    assert!(rows[1].separator);
    assert_eq!((rows[2].label.as_str(), rows[2].checked), ("Tray", Some(true)));
    assert_eq!(rows[3].label, "AirDrop");
    let cpu = rows.iter().find(|r| r.label == "CPU").unwrap().id;

    assert!(!bar_menu_click(&mut a, cpu)); // a tick leaves the menu open
    assert!(a.layout.hidden.contains(&Item::Cpu));
    assert_eq!(bar_menu(&a).iter().find(|r| r.label == "CPU").unwrap().checked, Some(false));
    // Ids name items, not rows: they survive a reorder.
    a.layout.swap(Item::Cpu, Item::Tray);
    assert_eq!(bar_menu(&a)[2].id, cpu);

    assert!(bar_menu_click(&mut a, 0)); // Rearrange closes it
    assert!(a.on);
    assert_eq!(bar_menu(&a)[0].label, "Done");
    assert!(bar_menu_click(&mut a, 0));
    assert!(!a.on);
    assert!(!bar_menu_click(&mut a, 99));
}

/// Right-clicks at `pos` and returns the menu the bar asked for.
fn right_click_at(s: &BarState, a: &mut Arrange, pos: Pos2) -> Option<(Rect, String)> {
    let ctx = egui::Context::default();
    pass_with(&ctx, s, a, Vec::new());
    let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::default() };
    pass_with(&ctx, s, a, vec![Event::PointerMoved(pos), btn(true), btn(false)]).1.menu
}

#[test]
fn right_click_on_empty_area_opens_the_bar_menu() {
    let mut s = state(Vec::new());
    s.sway.title = Some("a window".into());
    let mut a = Arrange::default();
    test_rects::clear();
    pass_with(&egui::Context::default(), &s, &mut a, Vec::new());
    let cpu = test_rects::get("item:cpu").unwrap();
    // The stretch between the title and the right side.
    let (rect, addr) = right_click_at(&s, &mut a, egui::pos2(cpu.left() - 300.0, 24.0)).unwrap();
    assert_eq!(addr, BAR_MENU);
    assert_eq!((rect.left(), rect.width()), (cpu.left() - 300.0, 0.0));
    // On an item: not empty area, even though CPU ignores right-clicks.
    assert_eq!(right_click_at(&s, &mut a, cpu.center()), None);
    // The title counts as empty.
    let title = test_rects::get("title").unwrap().center();
    assert_eq!(right_click_at(&s, &mut a, title).map(|m| m.1), Some(BAR_MENU.to_string()));
    // With every item hidden the right-hand area is all empty.
    for i in Item::ALL { a.layout.toggle(i); }
    assert!(right_click_at(&s, &mut a, cpu.center()).is_some());
}
```

(`left_side` records the title's rect as `"title"` for this test.)

- [ ] **Step 2: Run** `cargo test ui::` — expected: fails to compile (`bar_menu`).
- [ ] **Step 3: Implement** `BAR_MENU`, `bar_menu`, `bar_menu_click`, the background click and the non-sensing `sep`/title.
- [ ] **Step 4: Run** `cargo test` — expected: all pass. Workspace and tray right-clicks must still pass their existing tests.
- [ ] **Step 5: Wire `main.rs`, `scripts/headless` and `AGENTS.md`** as described above.
- [ ] **Step 6: Verify on the headless sway.** `scripts/headless start`, `eval "$(scripts/headless env)"`, confirm `echo $STATUSBAR_LAYOUT` is under the headless dir, start the bar. Screenshot, pick an empty x, `scripts/headless click X 20 right`, screenshot the area under the bar: the menu shows Rearrange and twelve ticked rows. Click the CPU row: the menu is still open, CPU is gone from the bar, and `cat $STATUSBAR_LAYOUT` lists `"hidden":["cpu"]`. `scripts/headless key` (Escape) closes the menu. Then the shared-file rule: overwrite `$STATUSBAR_LAYOUT` by hand with `{"right":[],"hidden":["clock"]}`, right-click empty area again, and screenshot: the clock is gone and CPU is back, without restarting the bar. Confirm `~/.config/statusbar/layout.json` was not created or changed.
- [ ] **Step 7: Commit** `feat: right-click menu to show and hide bar items`.

---

### Task 4: Rearrange mode: keyboard, Escape, no clicks

**Files:**
- Modify: `src/ui.rs`, `src/wl/mod.rs`, `src/wl/menu.rs`

**Interfaces:**
- Consumes: `Arrange.on` (Task 1), `bar` (Task 2), the menu (Task 3).
- Produces:
  - `wl::Frame` gains `pub keyboard: bool`: `bar` sets it to `a.on` every pass.
  - In `bar`, when `a.on`: Escape (`egui::Key::Escape` pressed this pass) sets `a.on = false` and clears `a.drag`; otherwise `ui.ctx().request_repaint()` is called (the jiggle needs every frame). When `a.on` is false, `bar` requests no repaint of its own.
  - In `bar`, when `a.on`: right-side items are drawn with a scratch `Vec<Action>` and a scratch `wl::Frame` that are thrown away, so clicks, wheel steps and tray menus do nothing. The left side is unchanged.
  - `App` gains `rearranging: bool`, set from `frame.keyboard` after each bar pass. Keyboard interactivity is `Exclusive` while a menu is open **or** `rearranging`, else `None`; `close_menu` applies that rule instead of always setting `None`.
  - `menu::Keys`: Escape closes an open menu; with no menu open and `rearranging`, it queues `egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }` on `app.events` and marks the bar dirty.
  - `LayerShellHandler::closed`: if `rearranging`, queue the same Escape event and clear `rearranging`, so the recreated layer (which starts with no keyboard) and the UI agree.

- [ ] **Step 1: Write the failing tests** in `src/ui.rs` tests

```rust
fn escape() -> Event {
    Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::default() }
}

#[test]
fn rearrange_mode_swallows_clicks_and_ends_on_escape() {
    let s = state(Vec::new());
    let ctx = egui::Context::default();
    let mut a = Arrange { on: true, ..Default::default() };
    test_rects::clear();
    let (_, frame) = pass_with(&ctx, &s, &mut a, Vec::new());
    assert!(frame.keyboard);
    let pos = test_rects::get("item:cpu").unwrap().center();
    let btn = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
    let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(pos), btn(true), btn(false)]);
    // No popup. (From Task 5 on, a press and release here is a zero-length drag and saves the layout.)
    assert!(!acts.iter().any(|a| matches!(a, Action::Popup { .. })), "{acts:?}");
    // The left side still works.
    let ws = test_rects::get("ws:2").unwrap().center();
    let btn = |pressed| Event::PointerButton { pos: ws, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };
    let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(ws), btn(true), btn(false)]);
    assert!(acts.contains(&actions::ws_switch("2")));

    let (_, frame) = pass_with(&ctx, &s, &mut a, vec![escape()]);
    assert!(!a.on && !frame.keyboard);
    // Nothing to drag at all: Escape still ends the mode.
    let mut a = Arrange { on: true, ..Default::default() };
    for i in Item::ALL { a.layout.toggle(i); }
    pass_with(&ctx, &s, &mut a, vec![escape()]);
    assert!(!a.on);
}

#[test]
fn only_rearrange_mode_repaints_continuously() {
    let s = state(Vec::new());
    let delay = |on: bool| {
        let ctx = egui::Context::default();
        let mut a = Arrange { on, ..Default::default() };
        let raw = || RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(2560.0, 48.0))), ..Default::default() };
        let mut last = std::time::Duration::ZERO;
        for _ in 0..3 { // egui asks for a second pass on its own first frame
            let mut out = ctx.run_pass(raw(), |ctx| { ctx.root_ui(|ui| bar(ui, &s, &mut a, &HashMap::new(), &mut wl::Frame::default())); });
            out.textures_delta.clear();
            last = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        last
    };
    assert_eq!(delay(false), std::time::Duration::MAX);
    assert_eq!(delay(true), std::time::Duration::ZERO);
}
```

- [ ] **Step 2: Run** `cargo test ui::` — expected: fails to compile (`frame.keyboard`).
- [ ] **Step 3: Implement** the `ui.rs` part. Run `cargo test` — expected: all pass.
- [ ] **Step 4: Implement** the `src/wl` part (no unit tests reach it; Step 5 is its test).
- [ ] **Step 5: Verify focus on the headless sway.** Keep a virtual keyboard plugged in for the whole check (`scripts/headless key 1 600000 &`, see the `key` usage in `scripts/headless`). Open a window that records typing, for example `swaymsg exec "foot sh -c 'read -rn1 k; touch \$XDG_RUNTIME_DIR/typed'"`. Then, checking after each line:
  1. Right-click empty area, click Rearrange. Press `a` (`scripts/headless key 30`): `typed` does **not** appear (the bar holds the keyboard).
  2. Right-click empty area (the row now reads Done), press Escape: the menu closes and the mode is still on. Press `a`: `typed` still does not appear.
  3. Press Escape, then `a`: `typed` appears (focus went back to the window).
  4. Repeat entering the mode, leave with Done instead of Escape, press `a` in a fresh recording window: it is recorded.
- [ ] **Step 6: Commit** `feat: rearrange mode holds the keyboard and ends on Escape`.

---

### Task 5: Dragging

**Files:**
- Modify: `src/ui.rs`, `src/actions.rs` (`Action::SaveLayout`), `src/main.rs` (handle it), `examples/click.rs`, `scripts/headless`, `AGENTS.md`

**Interfaces:**
- Consumes: `Arrange`, `Drag`, `Layout::swap` (Task 1); rearrange mode (Task 4).
- Produces:
  - `Action::SaveLayout`: pushed by `bar` when a drag ends; `main.rs` answers it with `layout::save`, logging one line on failure.
  - `scripts/headless drag X1 X2 [Y]`: left press at X1, pointer moved to X2 in about ten steps 20 ms apart, release. Implemented as a second form of `examples/click.rs`; add its line to the `AGENTS.md` example block.

Drag algorithm (the signature and tests don't fix it):
- In the mode, each drawn right-side item gets a drag-sensing response over its full rect, on top of the item.
- Press on an item: `a.drag = Some(Drag { item, grab: pointer.x - rect.left() })`.
- Each pass while dragging: the item keeps its slot in the row (that is the gap). Its painted shapes are shifted horizontally by `(pointer.x - grab) - rect.left()`, clamped so the item stays between the left edge of the leftmost drawn right-side item and the bar's right edge minus `PAD`. Record the shifted rect as `item:<id>` in tests, so the tests see where it is drawn.
- After all items are drawn, compare the lifted item's shifted centre with its two neighbours among the drawn items: left of the left neighbour's centre, or right of the right neighbour's centre, means `a.layout.swap(item, neighbour)`. One swap per pass.
- The drag ends when the button is released, when the pointer is gone, when Escape is pressed, or when the dragged item is no longer drawn (`shows` turned false, or it was hidden). Ending clears `a.drag` and pushes `Action::SaveLayout`; Escape also leaves the mode (Task 4).

- [ ] **Step 1: Write the failing tests** in `src/ui.rs` tests

```rust
fn press(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() }
}
fn centre(key: &str) -> f32 { test_rects::get(key).unwrap().center().x }
fn close(a: f32, b: f32) -> bool { (a - b).abs() < 0.01 }
fn order(a: &Arrange) -> Vec<&'static str> {
    a.layout.visible().map(|i| i.id()).filter(|i| ["cpu", "weather", "clock"].contains(i)).collect()
}
/// Rearrange mode with CPU lifted at its centre; returns the context and that centre.
fn lifted(s: &BarState, a: &mut Arrange) -> (egui::Context, Pos2) {
    let ctx = egui::Context::default();
    a.on = true;
    test_rects::clear();
    pass_with(&ctx, s, a, Vec::new());
    let at = test_rects::get("item:cpu").unwrap().center();
    pass_with(&ctx, s, a, vec![Event::PointerMoved(at), press(at, true)]);
    assert_eq!(a.drag.map(|d| d.item), Some(Item::Cpu));
    (ctx, at)
}

#[test]
fn drag_follows_the_pointer_and_swaps_past_a_neighbours_centre() {
    let s = state(Vec::new());
    let mut a = Arrange::default();
    let (ctx, at) = lifted(&s, &mut a);
    let weather = test_rects::get("item:weather").unwrap();
    // Short of the neighbour's centre: the item follows, the order holds.
    // (Grabbed at its centre, so the lifted item's centre is the pointer's x.)
    let near = egui::pos2(weather.center().x - 5.0, at.y);
    pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(near)]);
    assert!(close(centre("item:cpu"), near.x));
    assert_eq!(order(&a), ["cpu", "weather", "clock"]);
    // Past it: they swap, and the item stays under the pointer.
    let past = egui::pos2(weather.center().x + 5.0, at.y);
    pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(past)]);
    assert_eq!(order(&a), ["weather", "cpu", "clock"]);
    pass_with(&ctx, &s, &mut a, Vec::new());
    assert!(close(centre("item:cpu"), past.x));
    assert_eq!(order(&a), ["weather", "cpu", "clock"]); // no swap back
    // Release: it settles into its slot and the layout is saved.
    let (acts, _) = pass_with(&ctx, &s, &mut a, vec![press(past, false)]);
    assert_eq!(acts, vec![Action::SaveLayout]);
    assert!(a.drag.is_none() && a.on);
    pass_with(&ctx, &s, &mut a, Vec::new());
    assert!(centre("item:cpu") > centre("item:weather"));
}

#[test]
fn drag_is_clamped_to_the_right_side() {
    let s = state(Vec::new());
    let mut a = Arrange::default();
    let (ctx, at) = lifted(&s, &mut a);
    let left_edge = test_rects::get("item:cpu").unwrap().left();
    pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(100.0, at.y))]);
    assert!(close(test_rects::get("item:cpu").unwrap().left(), left_edge)); // CPU was already leftmost
    pass_with(&ctx, &s, &mut a, vec![Event::PointerMoved(egui::pos2(2559.0, at.y))]);
    assert!(test_rects::get("item:cpu").unwrap().right() <= 2560.0 - PAD);
}

#[test]
fn drag_ends_cleanly_when_interrupted() {
    // The pointer leaves the bar.
    let s = state(Vec::new());
    let mut a = Arrange::default();
    let (ctx, _) = lifted(&s, &mut a);
    let (acts, _) = pass_with(&ctx, &s, &mut a, vec![Event::PointerGone]);
    assert!(a.drag.is_none() && acts.contains(&Action::SaveLayout));
    // The dragged item stops having anything to show.
    let mut a = Arrange::default();
    let (ctx, _) = lifted(&s, &mut a);
    let mut gone = s.clone();
    gone.cpu = None;
    pass_with(&ctx, &gone, &mut a, Vec::new());
    assert!(a.drag.is_none());
    // Escape drops it and leaves the mode.
    let mut a = Arrange::default();
    let (ctx, _) = lifted(&s, &mut a);
    let (acts, _) = pass_with(&ctx, &s, &mut a, vec![escape()]);
    assert!(a.drag.is_none() && !a.on && acts.contains(&Action::SaveLayout));
}
```

(`BarState` needs `Clone` for the second case; derive it if it isn't already.)

- [ ] **Step 2: Run** `cargo test ui::` — expected: fails to compile (`Action::SaveLayout`).
- [ ] **Step 3: Implement** the drag in `ui.rs`, `Action::SaveLayout` and its handler in `main.rs`.
- [ ] **Step 4: Run** `cargo test` — expected: all pass.
- [ ] **Step 5: Add the `drag` form** to `examples/click.rs` and `scripts/headless`, and its line to `AGENTS.md`.
- [ ] **Step 6: Verify on the headless sway.** Enter rearrange mode, screenshot to read the x of two neighbouring items, `scripts/headless drag X1 X2` from one past the other, screenshot: they have changed places and `$STATUSBAR_LAYOUT` shows the new order. Press Escape. Restart the bar: the order is still the new one.
- [ ] **Step 7: Commit** `feat: drag bar items in rearrange mode`.

---

### Task 6: The jiggle

**Files:**
- Modify: `src/ui.rs`, `README.md`

**Interfaces:**
- Consumes: rearrange mode (Task 4), the drag shift (Task 5).
- Produces:
  - `const JIGGLE_DEG: f32 = 2.0; const JIGGLE_MAX_PX: f32 = 2.0; const JIGGLE_HZ: f64 = 4.0;`
  - `fn jiggle_angle(t: f64, index: usize, width: f32) -> f32`: the rotation in radians for the `index`-th drawn item at time `t` seconds. A sine at `JIGGLE_HZ`; amplitude the smaller of `JIGGLE_DEG` and the angle that moves an item `width` wide by `JIGGLE_MAX_PX` at its ends; odd indexes are the exact opposite of even ones.
  - Every drawn right-side item in the mode is rotated by that angle about its rect's centre as one rigid piece. The lifted item is not rotated (that is how it is marked).

How: `egui` 0.38 lets painted shapes be changed after the fact. Note the layer's next shape index before and after drawing an item, then for each index in between use `ctx.graphics_mut(|g| g.entry(layer_id).mutate_shape(idx, …))`. Rotate text with `TextShape`'s `pos` and `angle`, textured and filled rects with `RectShape`'s angle and pivot, meshes with `Mesh::rotate`, line segments by their points; anything else is left unrotated. The drag's horizontal shift from Task 5 goes through the same pass (`Shape::translate`). Time is `ui.input(|i| i.time)`.

If rigid rotation can't be made to look right (text that visibly detaches from its icon, blurry glyphs), fall back to a vertical wobble of `JIGGLE_MAX_PX` with the same timing using `Shape::translate`, and say so in the task report so Matt is told.

- [ ] **Step 1: Write the failing test** in `src/ui.rs` tests

```rust
#[test]
fn jiggle_is_small_and_out_of_phase() {
    let max = JIGGLE_DEG.to_radians();
    for i in 0..200 {
        let t = i as f64 * 0.013;
        let narrow = jiggle_angle(t, 0, 24.0);
        let wide = jiggle_angle(t, 0, 300.0);
        assert!(narrow.abs() <= max + 1e-6);
        assert!((wide.abs() * 150.0) <= JIGGLE_MAX_PX + 1e-3, "a wide item's ends swing too far");
        assert_eq!(jiggle_angle(t, 1, 24.0), -narrow);
    }
    // It actually moves.
    assert!((0..50).any(|i| jiggle_angle(i as f64 * 0.013, 0, 24.0).abs() > max / 2.0));
}
```

- [ ] **Step 2: Run** `cargo test jiggle` — expected: fails to compile.
- [ ] **Step 3: Implement** `jiggle_angle` and the rotation pass. Run `cargo test` — expected: all pass, including Task 5's position tests (rotation must not change the recorded `item:<id>` rects).
- [ ] **Step 4: Verify on the headless sway.** In rearrange mode take two screenshots of the right half 100 ms apart: they differ, and the left half is identical in both. After Escape two screenshots are identical. View one mode screenshot: text is tilted slightly, nothing is clipped at the bar's top or bottom edge, multi-part items (clock, memory) tilt as one piece.
- [ ] **Step 5: Update `README.md`:** one short paragraph on the right-click menu, rearrange mode, and the layout file's path.
- [ ] **Step 6: Commit** `feat: items jiggle in rearrange mode`.

---

## After the last task

Do not install. The jiggle's feel and the drag's feel are Matt's to judge on the live bar: report that the branch is ready, with the headless screenshots, and let him run `cargo install --path . --root ~/.local` and restart the bar.
