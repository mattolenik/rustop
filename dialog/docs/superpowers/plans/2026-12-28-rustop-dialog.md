# rustop-dialog Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One program, `rustop-dialog`, that stands in for `zenity`, `qarma` and `kdialog` and answers the desktop portal's file chooser, permission prompt and app chooser, all drawn with the same new components in `rustop-common`.

**Architecture:** Each front-end (three command lines, one D-Bus service) is pure code that turns its input into a `Dialog` and turns the `Answer` back into its own output. One eframe app draws a `Dialog` with components from `rustop-common` (feature `dialogs`). One fresh process per dialog; the portal service is windowless and starts a child per request.

**Tech Stack:** Rust 2024, eframe/egui 0.38 (glow), `rustop-common`, `serde`/`serde_json`, `zbus` 5.19, `chrono`, `image` 0.25, `libc`. All are already in the workspace's `Cargo.lock`.

**Spec:** [the design](../specs/2026-12-28-rustop-dialog-design.md) and [the catalogue of the three command lines](../research/2026-12-28-cli-contracts.md). The catalogue is the contract: where a task says "catalogue, zenity §3" it means that section of that file. Read both before any task.

## Global Constraints

- Work only in the worktree `/home/matt/widgets/rustop/.worktrees/dialog` (branch `dialog`). Never `cd` to `/home/matt/widgets/rustop`, never push, never merge.
- Read `rustop-skill/SKILL.md` and the root `README.md` sections "How the popups behave" and "Development" first. Their rules hold: colours only from `rustop_common::cur()` read at draw time; no helper copied into a program; never block the UI thread; about 0 % CPU while idle (`request_repaint_after` only while something moves); cap the font atlas with `raw_input_hook` (`max_texture_side = Some(2048)`).
- eframe line, exactly: `eframe = { version = "0.38", default-features = false, features = ["glow", "accesskit", "wayland", "default_fonts", "clipboard"] }`.
- New dependencies: none beyond the Tech Stack list. `cargo` must run with the root `Cargo.lock`; when a manifest changes, commit the root `Cargo.lock` too.
- App id `me.olenik.rustop-dialog`. A dialog takes no single-instance lock and does not use `rustop_common::Focus`.
- Text style: 24-hour times, en_US, weeks start on Sunday. Dates in lists as `Dec 27 14:02`.
- **Never open a window on the live desktop.** Windows are tested only on the off-screen sway: read `statusbar/AGENTS.md` first and begin every such shell call with the setup script in "Off-screen testing" below. Never start the real `zenity`, `kdialog`, or anything that talks to a D-Bus service, with the live session bus in the environment: use `dbus-run-session -- …`.
- Never write to stdout with `println!` in `dialog/` (it panics on a closed pipe): use `write!` on a locked `stdout` and ignore the error.
- Never panic on arguments, stdin, file names or file contents. File names are `OsString`/`PathBuf` end to end.
- Verification for every task: `cargo test -p <crate>` (for `rustop-common`: `cargo test -p rustop-common --all-features`), `cargo clippy -p <crate> --all-targets` (with `--all-features` for `rustop-common`) with no warnings, `cargo build --release -p rustop-dialog` once that crate exists.
- Commits: conventional subjects (`feat(dialog): …`, `feat(rustop-common): …`), each message ending with the line `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.
- Do not install anything (`make install`), do not edit `~/.dotfiles`, `~/.config` or `~/.local`. The last task lists what Matt must run.

## Off-screen testing

Create `$SCRATCH/offscreen.sh` once (use your scratchpad directory; `$SCRATCH` below):

```sh
cd /home/matt/widgets/rustop/.worktrees/dialog/statusbar || exit 1
export STATUSBAR_HEADLESS_DIR=/run/user/$(id -u)/rustop-dialog-test
scripts/headless start && eval "$(scripts/headless env)"
case "$SWAYSOCK" in "$STATUSBAR_HEADLESS_DIR"/*) ;; *) echo 'not the off-screen sway' >&2; exit 1 ;; esac
export XDG_STATE_HOME="$STATUSBAR_HEADLESS_DIR/state" XDG_CONFIG_HOME="$STATUSBAR_HEADLESS_DIR/config"
mkdir -p "$XDG_STATE_HOME" "$XDG_CONFIG_HOME"
grep -q me.olenik.rustop-dialog "$STATUSBAR_HEADLESS_DIR/sway.config" || { echo 'for_window [app_id="me.olenik.rustop-dialog"] floating enable, move position center' >> "$STATUSBAR_HEADLESS_DIR/sway.config"; swaymsg reload; }
```

Every shell call that opens a window starts with `. $SCRATCH/offscreen.sh` on a line of its own. Look at a window with `grim $SCRATCH/shot.png` and the Read tool; click with `scripts/headless click X Y`, press Escape with `scripts/headless key` (another key: its evdev code as the argument). When a task is done: source the script once more and run `scripts/headless stop`. Only one task uses this sway at a time.

## Review Focus

1. **Text that is not valid markup** (`Tom & Jerry`, `a < b`, an unclosed `<b>`): shown literally, never dropped, never an error. Test in Task 1.
2. **A closed stdout** (`zenity --entry | head -0`, a caller that exited): the program exits with its normal code and does not panic. Test in Task 6.
3. **Very long content**: a message of 5000 characters, a list of 20 000 rows, a folder of 20 000 files. The window stays within the screen, scrolls, and draws only visible rows. Tests in Tasks 3, 4, 9 and 10.
4. **File names that are not UTF-8, and folders that cannot be read**: the picker lists them (lossy display), returns the exact bytes, and shows "Can't read this folder" in the list instead of failing. Test in Task 9.
5. **stdin that is binary, endless, or never closes**: progress and list readers skip lines that are not UTF-8 (lossy), never grow without bound on one line (cap a line at 1 MiB), and the window stays responsive. Test in Task 7.

---

## File structure

```
rustop-common/
  Cargo.toml                 feature `dialogs = ["dep:image", "icons"]`
  src/lib.rs                 `#[cfg(feature = "dialogs")] pub mod dialog;` and `launch_env`
  src/launch.rs              PATH and GTK_USE_PORTAL for programs rustop starts (Task 15)
  src/dialog/mod.rs          module list
  src/dialog/markup.rs       tags → spans → LayoutJob (Task 1)
  src/dialog/frame.rs        title row, alert icons, button row (Task 1)
  src/dialog/list.rs         the filterable, sortable list (Task 4)
  src/dialog/calendar.rs     month grid and date arithmetic (Task 5)
  src/dialog/progress.rs     the bar (Task 5)
  src/dialog/picture.rs      load a picture file scaled down (Task 5)
  src/dialog/files/mod.rs    the file picker: re-exports
  src/dialog/files/model.rs  listing, sorting, filtering, selection (Task 9)
  src/dialog/files/places.rs places, bookmarks, devices, MIME globs (Task 9)
  src/dialog/files/view.rs   the picker's egui view (Task 10)
dialog/
  Cargo.toml  Makefile
  scripts/shim               the one shim script; `zenity`, `kdialog`, `qarma` are links to it
  assets/                    rustop-dialog.portal, the D-Bus service file (Task 14)
  src/main.rs                `rustop-dialog <zenity|qarma|kdialog|portal|request> …`
  src/request.rs             Dialog, Kind, Answer, Update (Task 2)
  src/app/mod.rs             the eframe app: window, title, buttons, timeout, sizing (Task 2)
  src/app/simple.rs          message, entry, password, scale (Task 3)
  src/app/list.rs            list (Task 4)
  src/app/more.rs            calendar, colour, text, picture, progress, form (Task 5)
  src/app/files.rs           files (Task 10)
  src/text.rs                backslash escapes and date patterns (Task 6)
  src/zenity/mod.rs          entry point for zenity and qarma
  src/zenity/args.rs         option table and parser (Task 6)
  src/zenity/build.rs        parsed options → Invocation (Tasks 6, 7, 10)
  src/zenity/print.rs        Answer → stdout and exit code (Tasks 6, 7, 10)
  src/zenity/feed.rs         stdin protocols (Task 7)
  src/notify.rs              org.freedesktop.Notifications (Task 7)
  src/handover.rs            find and exec the real program (Task 8)
  src/kdialog/mod.rs         entry point (Task 11)
  src/kdialog/args.rs        parser (Task 11)
  src/kdialog/build.rs       parsed → Invocation (Task 11)
  src/kdialog/print.rs       Answer → stdout and exit code (Task 11)
  src/kdialog/dontagain.rs   the KDE config file (Task 11)
  src/kdialog/progress.rs    the D-Bus progress service (Task 12)
  src/portal/mod.rs          the service and the child runner (Task 14)
  src/portal/uri.rs          file:// URIs (Task 14)
  src/portal/files.rs, access.rs, apps.rs   the three interfaces (Task 14)
  tests/real.rs              #[ignore] comparisons with the installed programs (Task 16)
```

---

### Task 1: Markup, title row, alert icons and button row in rustop-common

**Files:**
- Modify: `rustop-common/Cargo.toml` (feature `dialogs = ["dep:image", "icons"]`; `image = { version = "0.25", default-features = false, features = ["jpeg", "png", "webp", "gif"], optional = true }`)
- Modify: `rustop-common/src/lib.rs` (`#[cfg(feature = "dialogs")] pub mod dialog;`, documented "Not re-exported from the root, like `bt`")
- Modify: `rustop-common/src/chrome.rs` (add `pub fn close_button`)
- Create: `rustop-common/src/dialog/mod.rs`, `rustop-common/src/dialog/markup.rs`, `rustop-common/src/dialog/frame.rs`

**Interfaces:**
- Produces, in `rustop_common::dialog::markup`:
  ```rust
  #[derive(Clone, Debug, PartialEq, Default)]
  pub struct Span { pub text: String, pub bold: bool, pub italic: bool, pub underline: bool, pub strike: bool,
                    pub mono: bool, pub scale: f32, pub color: Option<[u8; 3]>, pub link: Option<String> }
  /// Pango's and Qt's tags. None if the text is not well-formed markup.
  pub fn parse(text: &str) -> Option<Vec<Span>>;
  /// `parse`, or the text as one plain span when `markup` is false or parsing fails.
  pub fn spans(text: &str, markup: bool) -> Vec<Span>;
  pub fn job(spans: &[Span], size: f32, color: egui::Color32, wrap_width: f32) -> egui::text::LayoutJob;
  /// A wrapped, selectable label; a click on a link opens it with `xdg-open`.
  pub fn label(ui: &mut egui::Ui, spans: &[Span], size: f32, wrap: bool) -> egui::Response;
  ```
- Produces, in `rustop_common::dialog::frame`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Icon { Info, Warning, Error, Question, Password }
  /// Painted, not a glyph: accent for Info, Question and Password, `warn`, `error`.
  pub fn icon(ui: &mut egui::Ui, icon: Icon, size: f32) -> egui::Response;
  /// The title at the left (17 px) and, if `closable`, the close button at the right. True when it was clicked.
  pub fn title_row(ui: &mut egui::Ui, title: &str, closable: bool) -> bool;
  /// Buttons right-aligned in the order given; `default` is outlined in the accent colour;
  /// `enabled[i] == false` greys one out. The index clicked.
  pub fn button_row(ui: &mut egui::Ui, labels: &[String], default: Option<usize>, enabled: &[bool]) -> Option<usize>;
  ```
- Produces, in `rustop_common` (root, from `chrome.rs`): `pub fn close_button(ui: &mut egui::Ui) -> egui::Response` (the existing private icon button with the existing close icon; `window_buttons` then uses it).

Rules for `parse`: tags `b strong`, `i em`, `u`, `s strike`, `tt code`, `big` (scale 1.2), `small` (0.85), `br` (newline), `p` (blank line between paragraphs), `a href`, `span` and `font` with `foreground`/`color` (`#rgb`, `#rrggbb`, and the CSS names `red green blue yellow orange purple black white gray grey`), `size`/`font_size` (`small large x-large` → 0.85, 1.2, 1.44; others ignored), `weight="bold"`, `style="italic"`, `underline="single"`, `strikethrough="true"`. Any other well-formed tag is dropped and its content kept. Entities `&amp; &lt; &gt; &quot; &apos; &#NN; &#xHH;`. Not well-formed (a bare `&`, a `<` that opens no tag, an unclosed or mismatched tag): `None`. In `job`, bold is drawn in `cur().strong` (the font has no bold face), italic with egui's italics, links in `cur().accent` underlined, `Span.color` passed through `cur().on(cur().bg, …)`.

- [ ] **Step 1: Write the failing tests** in `markup.rs`:

```rust
#[test]
fn tags_become_spans() {
    let s = parse("a <b>b</b> <span foreground=\"#ff0000\">c</span>").unwrap();
    assert_eq!(s.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["a ", "b", " ", "c"]);
    assert!(s[1].bold && !s[0].bold);
    assert_eq!(s[3].color, Some([255, 0, 0]));
}
#[test]
fn qt_tags_and_entities() {
    let s = parse("x<br>y &amp; <font color='blue'>z</font>").unwrap();
    assert_eq!(s.iter().map(|x| x.text.as_str()).collect::<String>(), "x\ny & z");
    assert_eq!(parse("<a href=\"https://e.org\">e</a>").unwrap()[0].link.as_deref(), Some("https://e.org"));
}
#[test]
fn unknown_tags_keep_their_text() {
    assert_eq!(parse("<sub>x</sub>y").unwrap().iter().map(|x| x.text.as_str()).collect::<String>(), "xy");
}
#[test]
fn bad_markup_is_shown_as_it_is() {
    for bad in ["Tom & Jerry", "a < b", "<b>open", "<b>x</i>"] {
        assert_eq!(parse(bad), None, "{bad}");
        assert_eq!(spans(bad, true), vec![Span { text: bad.into(), scale: 1.0, ..Default::default() }]);
    }
    assert_eq!(spans("<b>x</b>", false)[0].text, "<b>x</b>");
}
```

- [ ] **Step 2: Run** `cargo test -p rustop-common --all-features markup` — expected: fails to compile (`parse` not defined).
- [ ] **Step 3: Implement** `markup.rs` (a hand-written scanner; no XML crate) and `frame.rs`, and `close_button` in `chrome.rs`. `Span::scale` defaults to 1.0 in every span `parse` and `spans` return.
- [ ] **Step 4: Run** `cargo test -p rustop-common --all-features` and `cargo clippy -p rustop-common --all-features --all-targets` — expected: pass, no warnings. Then `make test-rustop-common` and `cargo build --release -p about-computer` (the feature must not leak into programs that don't ask for it).
- [ ] **Step 5: Commit** `feat(rustop-common): markup text, alert icons and a button row for dialogs`, with `Cargo.lock`.

---

### Task 2: The `rustop-dialog` project, its request types and an empty dialog window

**Files:**
- Create: `dialog/Cargo.toml`, `dialog/Makefile`, `dialog/scripts/shim` (+ links `zenity`, `kdialog`, `qarma` → `shim`), `dialog/src/main.rs`, `dialog/src/request.rs`, `dialog/src/app/mod.rs`
- Modify: root `Cargo.toml` (`"dialog",` in `members`, alphabetical), root `Cargo.lock`

**Interfaces:**
- Consumes: Task 1.
- Produces `dialog/src/request.rs` (all `#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]`, every struct `#[serde(default)]` with `Default`):
  ```rust
  pub struct Text { pub s: String, pub markup: bool }
  pub enum How { Ok, No, Cancel, Closed, Timeout, Extra(usize) }
  pub struct Button { pub label: String, pub how: How }
  pub struct Dialog {
      pub title: String,
      pub width: Option<f32>, pub height: Option<f32>,
      pub timeout: Option<u32>,          // seconds
      pub buttons: Vec<Button>,           // left to right
      pub default: Option<usize>,         // Enter presses it
      pub closable: bool,                 // close button and Escape
      pub kind: Kind,
  }
  pub enum Icon { None, Info, Warning, Error, Question, Password, Named(String) } // Named: a file path or an icon name
  pub enum Kind {
      Message { icon: Icon, text: Text, details: Option<String>, wrap: bool, dont_again: bool },
      Entry { text: Text, value: String, hide: bool, choices: Vec<String>, free: bool, number: Option<Number> },
      Password { text: Text, username: bool, verify: bool },
      List(List),
      Progress { text: Text, percent: f32, pulsate: bool, auto_close: bool, time_remaining: bool },
      Scale { text: Text, value: i64, min: i64, max: i64, step: i64, hide_value: bool },
      Calendar { text: Text, year: i32, month: u32, day: u32 },
      Color { rgba: [u8; 4], palette: bool, alpha: bool },
      TextView { text: String, editable: bool, checkbox: Option<String>, auto_scroll: bool, wrap: bool, font_size: Option<f32>, entry: bool },
      Picture { path: std::path::PathBuf, text: Option<Text>, entry: bool },
      Form { text: Text, fields: Vec<Field> },
      Files(Files),
  }
  pub enum Number { Int(i64), Float(f64) }
  pub enum Select { One, Many, Check, Radio }
  pub struct List { pub text: Text, pub columns: Vec<String>, pub rows: Vec<Vec<String>>, pub select: Select,
                    pub state_column: bool,  // column 0 is the check state ("true", any case), drawn as a box
                    pub image_column: bool,  // column 0 (after the state column) is a picture's path
                    pub hidden: Vec<usize>, pub show_header: bool, pub editable: bool, pub preselect: Option<usize> }
  pub enum Field { Entry { label: String, value: String }, Password { label: String }, Multiline { label: String },
                   Calendar { label: String }, Combo { label: String, values: Vec<String>, value: Option<String>, free: bool },
                   List { label: String, columns: Vec<String>, rows: Vec<Vec<String>>, show_header: bool },
                   Checkbox { label: String } }
  pub enum FilesMode { Open, OpenMany, Save, Folder, Folders }
  pub struct Filter { pub name: String, pub patterns: Vec<String> }
  pub struct Files { pub mode: FilesMode, pub folder: Option<std::path::PathBuf>, pub name: Option<String>,
                     pub filters: Vec<Filter>, pub filter: usize, pub accept: Option<String> }
  pub enum Value { None, Text(String), Number(f64), Date { year: i32, month: u32, day: u32 }, Color([u8; 4]),
                   Rows(Vec<Vec<String>>),            // the chosen rows, every cell, as they are now
                   UserPass { user: String, pass: String },
                   Fields(Vec<Value>),
                   Files { paths: Vec<std::path::PathBuf>, filter: usize } }
  pub struct Answer { pub how: How, pub value: Value, pub dont_again: bool }
  /// What a feeder thread sends to an open dialog.
  pub enum Update { Row(Vec<String>), Percent(f32), Label(Text), Pulsate(bool), Append(String),
                    Buttons(Vec<Button>), Done, Close(How) }
  ```
  `Default` for `Dialog`: no buttons, `closable: true`, `kind: Kind::Message` with empty text. `Default for How` is `Closed`.
- Produces `dialog/src/app/mod.rs`:
  ```rust
  #[derive(Clone)]
  pub struct Feeder { /* a Sender<Update> and the egui Context */ }
  impl Feeder { pub fn send(&self, u: Update);         // also requests a repaint
                pub fn for_test() -> (Feeder, std::sync::mpsc::Receiver<Update>); }  // no window behind it
  #[derive(Default)]
  pub struct Hooks {
      pub feed: Option<Box<dyn FnOnce(Feeder) + Send>>,       // run on its own thread once the window exists
      pub changed: Option<Box<dyn FnMut(&Value) + Send>>,     // called when the value changes (zenity --print-partial)
  }
  /// Shows the dialog and returns what the user did. Err if no window could be opened.
  pub fn run(dialog: Dialog, hooks: Hooks) -> Result<Answer, String>;
  /// Every kind's view implements this; `app/mod.rs` owns title, buttons, timeout, Escape, Enter and sizing.
  pub trait View {
      fn ui(&mut self, ui: &mut egui::Ui) -> Event;
      fn value(&self) -> Value;
      fn update(&mut self, _u: Update) {}
      fn enabled(&self, _how: &How) -> bool { true }   // e.g. OK while a checkbox is unticked
      fn dont_again(&self) -> bool { false }           // the "Do not ask again" box (Task 3)
      fn wants_escape(&self) -> bool { false }         // true: Escape goes to the view first (a typed filter)
      fn resizable(&self) -> bool { false }
      fn default_size(&self) -> Option<egui::Vec2> { None }
  }
  pub enum Event { None, Accept, Changed }             // Accept: Enter in a field, a double click on a row
  ```
- Produces `main.rs`: `rustop-dialog request` reads one `Dialog` as JSON from stdin, runs it, writes the `Answer` as JSON to stdout, exit 0 (exit 1 and the reason on stderr if no window opened or the JSON is bad). `rustop-dialog` with no or an unknown first argument: usage on stderr, exit 2. `zenity`, `qarma`, `kdialog`, `portal` print `rustop-dialog: <name>: not built yet` and exit 2 until their tasks.
- Produces `scripts/shim`: `exec "${RUSTOP_DIALOG_BIN:-${0%/*}/../rustop-dialog}" "${0##*/}" "$@"` under `#!/bin/sh`.
- Produces `Makefile`: `build`, `test`, `install` as in `weather/Makefile`; `install` runs `cargo install --locked --path . --root $(PREFIX)` then `install -Dm755 -t $(PREFIX)/bin/rustop scripts/zenity scripts/kdialog scripts/qarma`.

What `app/mod.rs` does: one window, app id `me.olenik.rustop-dialog`, title `dialog.title` (also the viewport title). Layout: `frame::title_row`, the view, `frame::button_row`. Enter presses `default` (unless the view handles Enter itself); Escape and the close button answer `How::Closed` if `closable`; a window closed by the compositor answers `How::Closed` always. `timeout` answers `How::Timeout` with the current value (`request_repaint_after`). A view's `Event::Accept` presses the default button. In this task the only view is a placeholder for every kind: the kind's name as a label, `Value::None`. Sizing: `width`/`height` if given, else the view's `default_size`, else fit the content (measure, then `ViewportCommand::InnerSize`, as `volume-panel/src/ui.rs` does) between 280×90 and 900×800; `with_resizable(view.resizable())`; a window that is not resizable sets min and max inner size equal so sway floats it even without its rule.

- [ ] **Step 1: Write the failing tests** in `request.rs`:

```rust
#[test]
fn a_dialog_survives_json() {
    let d = Dialog { title: "T".into(), timeout: Some(3), default: Some(1),
        buttons: vec![Button { label: "No".into(), how: How::Cancel }, Button { label: "Yes".into(), how: How::Ok }],
        kind: Kind::Message { icon: Icon::Question, text: Text { s: "Sure?".into(), markup: true }, details: None, wrap: true, dont_again: false },
        ..Default::default() };
    let json = serde_json::to_string(&d).unwrap();
    assert_eq!(serde_json::from_str::<Dialog>(&json).unwrap(), d);
}
#[test]
fn missing_fields_take_defaults() {
    let d: Dialog = serde_json::from_str(r#"{"title":"x","kind":{"Scale":{"text":{"s":"v","markup":false},"value":3,"min":0,"max":10,"step":1,"hide_value":false}}}"#).unwrap();
    assert!(d.closable && d.buttons.is_empty() && d.timeout.is_none());
}
#[test]
fn paths_that_are_not_utf8_survive_json() {
    use std::os::unix::ffi::OsStringExt;
    let p = std::path::PathBuf::from(std::ffi::OsString::from_vec(vec![b'/', 0xff, b'a']));
    let a = Answer { how: How::Ok, value: Value::Files { paths: vec![p.clone()], filter: 0 }, dont_again: false };
    assert_eq!(serde_json::from_str::<Answer>(&serde_json::to_string(&a).unwrap()).unwrap(), a);
}
```

(The third needs paths serialised as bytes, not strings: a small `serde(with = …)` module in `request.rs`.)

- [ ] **Step 2: Run** `cargo test -p rustop-dialog` — expected: fails to compile.
- [ ] **Step 3: Implement** the files above.
- [ ] **Step 4: Run** the tests, clippy and `cargo build --release -p rustop-dialog` — expected: pass.
- [ ] **Step 5: Check the window off screen.**

```sh
. $SCRATCH/offscreen.sh
echo '{"title":"Hello","timeout":3,"buttons":[{"label":"Cancel","how":"Cancel"},{"label":"OK","how":"Ok"}],"default":1,"kind":{"Scale":{"text":{"s":"v","markup":false},"value":3,"min":0,"max":10,"step":1,"hide_value":false}}}' | ../target/release/rustop-dialog request & sleep 1; grim $SCRATCH/t2.png; swaymsg -t get_tree | jq '.. | objects | select(.app_id? == "me.olenik.rustop-dialog") | {type, rect}'; wait
```

Expected: the tree shows the window as `floating_con`, centred; the screenshot shows the title "Hello", the close button, the placeholder, and Cancel and OK at the bottom right with OK outlined; after 3 s the command prints `{"how":"Timeout",…}`. Run it again without the timeout and press Escape with `scripts/headless key`: `"how":"Closed"`.
- [ ] **Step 6: Commit** `feat(dialog): the rustop-dialog project, its request types and window`.

---

### Task 3: Message, entry, password and scale

**Files:**
- Create: `dialog/src/app/simple.rs`
- Modify: `dialog/src/app/mod.rs` (choose the view by kind)

**Interfaces:**
- Consumes: `View`, `Event`, `Kind`, `Value` (Task 2); `markup`, `frame` (Task 1); `rustop_common::icons::{find_icon, icon_roots, load}` for `Icon::Named`.
- Produces: `pub fn view(kind: &Kind) -> Option<Box<dyn View>>` in `simple.rs`, `Some` for `Message`, `Entry`, `Password`, `Scale`.

Behaviour:
- **Message**: classic layout, icon (36 px) at the left, text beside it, wrapped at the window's width unless `wrap` is false. `details`: a "Details" toggle under the text that shows them in a scrolling box. `dont_again`: a "Do not ask again" checkbox at the bottom left; its state is `Answer.dont_again` (the view exposes it through `value()` as `Value::None` and a separate `fn dont_again(&self) -> bool` on `View`, default false). Text is selectable. A message longer than the screen scrolls.
- **Entry**: text above a field with the focus and `value` selected; `hide` shows dots; Enter is `Event::Accept`. With `choices`: an egui `ComboBox`; if `free`, a field with the dropdown beside it. With `number`: an egui `DragValue` (two decimals for `Float`). `value()`: `Value::Text`, or `Value::Number`.
- **Password**: an optional Username field, a Password field, and with `verify` a second one; with `verify`, OK is disabled until both match. `value()`: `Value::Text(pass)` or `Value::UserPass`.
- **Scale**: text, an egui `Slider` from `min` to `max` in whole steps of `step` for the arrow keys, the number beside it unless `hide_value`. A change is `Event::Changed`. `value()`: `Value::Number`.

- [ ] **Step 1: Write the failing tests** in `simple.rs` (state only, no egui):

```rust
#[test]
fn password_needs_a_match_when_verifying() {
    let mut p = PasswordView::new(&Text::default(), false, true);
    p.pass = "a".into(); p.again = "b".into();
    assert!(!p.enabled(&How::Ok));
    p.again = "a".into();
    assert!(p.enabled(&How::Ok));
    assert_eq!(p.value(), Value::Text("a".into()));
}
#[test]
fn entry_values() {
    assert_eq!(EntryView::new(&Text::default(), "x", false, &[], false, None).value(), Value::Text("x".into()));
    assert_eq!(EntryView::new(&Text::default(), "", false, &[], false, Some(Number::Int(4))).value(), Value::Number(4.0));
    // A combo that is not free starts on `value` if it is a choice, else on nothing.
    let c = ["a".to_string(), "b".to_string()];
    assert_eq!(EntryView::new(&Text::default(), "b", false, &c, false, None).value(), Value::Text("b".into()));
    assert_eq!(EntryView::new(&Text::default(), "", false, &c, false, None).value(), Value::Text(String::new()));
}
```

- [ ] **Step 2: Run** `cargo test -p rustop-dialog simple` — expected: fails to compile.
- [ ] **Step 3: Implement** the four views.
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Check off screen**, with `rustop-dialog request` as in Task 2: a question with three buttons and a 5000-character text (it must scroll and stay within the screen: Review Focus 3); an entry (type with `scripts/headless key`, Enter answers `Ok` with the text); a password with `verify`; a scale. Compare the message and the entry with the spec's sketches. Check `top -b -n 3 -p <pid>` shows about 0 % for an open message.
- [ ] **Step 6: Commit** `feat(dialog): message, entry, password and scale dialogs`.

---

### Task 4: The list component and the list dialog

**Files:**
- Create: `rustop-common/src/dialog/list.rs`, `dialog/src/app/list.rs`
- Modify: `rustop-common/src/dialog/mod.rs`, `dialog/src/app/mod.rs`

**Interfaces:**
- Produces, in `rustop_common::dialog::list`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Select { One, Many, Check, Radio }
  pub struct List { /* private state: filter text, sort column and direction, checks, selection, cursor */ }
  impl List {
      /// `rows` hold only the cells to show. `checked.len() == rows.len()` for Check and Radio, else empty.
      pub fn new(columns: Vec<String>, rows: Vec<Vec<String>>, select: Select, checked: Vec<bool>) -> List;
      pub fn header(self, show: bool) -> List;
      pub fn hide(self, columns: Vec<usize>) -> List;
      pub fn editable(self, yes: bool) -> List;
      pub fn pictures(self, yes: bool) -> List;          // column 0 holds a picture file's path
      pub fn select_row(&mut self, row: usize);
      pub fn push(&mut self, row: Vec<String>, checked: bool);
      pub fn set_filter(&mut self, text: &str);
      pub fn sort_by(&mut self, column: usize);           // again on the same column: the other direction
      /// Row indexes after the filter (case-insensitive substring of any shown cell) and the sort.
      pub fn visible(&self) -> Vec<usize>;
      /// The answer. Check and Radio: every checked row, in the original order, filtered out or not.
      /// One and Many: the selected rows that are visible, in the order shown.
      pub fn chosen(&self) -> Vec<usize>;
      pub fn row(&self, i: usize) -> &[String];           // as it is now, after edits
      /// Draws the filter field, the header and the rows (only the visible ones are laid out:
      /// `ScrollArea::show_rows`). True when a row was activated: Enter or a double click, in One and Many.
      pub fn show(&mut self, ui: &mut egui::Ui) -> bool;
  }
  ```
- Produces: `pub fn view(kind: &Kind) -> Option<Box<dyn View>>` in `dialog/src/app/list.rs` for `Kind::List`. It splits `request::List.rows` into the state column (checked when the cell is `true` in any case), and the shown cells; `value()` is `Value::Rows` with every original cell of each chosen row, the shown ones as edited; `update(Update::Row)` appends a row (a short row is padded with empty cells). Default size 480×360, resizable.

Behaviour: `One` starts with `preselect` (or nothing) selected; arrow keys move; in `Check` a click or Space on a row toggles it; in `Radio` it moves the one mark; `Many` selects with Ctrl and Shift. Typing goes to the filter field unless a cell is being edited; Escape clears a non-empty filter before the dialog sees it (the view reports that it consumed Escape through `fn wants_escape(&self) -> bool` on `View`, default false). A click on a header calls `sort_by`. Numeric-looking columns sort as numbers.

- [ ] **Step 1: Write the failing tests** in `rustop-common/src/dialog/list.rs`:

```rust
fn rows(n: &[&[&str]]) -> Vec<Vec<String>> { n.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect() }
#[test]
fn filter_and_sort() {
    let mut l = List::new(vec!["Name".into(), "N".into()], rows(&[&["pear", "10"], &["Apple", "9"], &["fig", "100"]]), Select::One, vec![]);
    assert_eq!(l.visible(), [0, 1, 2]);
    l.sort_by(0); assert_eq!(l.visible(), [1, 2, 0]);        // case-insensitive
    l.sort_by(1); assert_eq!(l.visible(), [1, 0, 2]);        // as numbers
    l.sort_by(1); assert_eq!(l.visible(), [2, 0, 1]);
    l.set_filter("P"); assert_eq!(l.visible(), [0, 1]);
}
#[test]
fn checked_rows_are_answered_even_when_filtered_out() {
    let mut l = List::new(vec!["x".into()], rows(&[&["a"], &["b"], &["c"]]), Select::Check, vec![true, false, true]);
    l.set_filter("b");
    assert_eq!(l.chosen(), [0, 2]);
}
#[test]
fn a_plain_list_answers_only_what_is_shown() {
    let mut l = List::new(vec!["x".into()], rows(&[&["a"], &["b"]]), Select::One, vec![]);
    assert!(l.chosen().is_empty());
    l.select_row(1); assert_eq!(l.chosen(), [1]);
    l.set_filter("a"); assert!(l.chosen().is_empty());
}
#[test]
fn radio_keeps_one_mark() {
    let l = List::new(vec!["x".into()], rows(&[&["a"], &["b"], &["c"]]), Select::Radio, vec![true, false, true]);
    assert_eq!(l.chosen(), [2]);                             // the last one given wins
}
#[test]
fn twenty_thousand_rows_filter_quickly() {
    let big: Vec<Vec<String>> = (0..20_000).map(|i| vec![format!("row {i}")]).collect();
    let mut l = List::new(vec!["x".into()], big, Select::One, vec![]);
    let t = std::time::Instant::now();
    l.set_filter("1999"); assert_eq!(l.visible().len(), 12);   // 1999, 11999, 19990-19999
    assert!(t.elapsed() < std::time::Duration::from_millis(200));
}
```

- [ ] **Step 2: Run** `cargo test -p rustop-common --all-features list` — expected: fails to compile.
- [ ] **Step 3: Implement** the component (cache `visible()` so drawing does not refilter each frame), then the dialog view.
- [ ] **Step 4: Run** tests and clippy for both crates.
- [ ] **Step 5: Check off screen**: a checklist of four rows with two columns (compare with the spec's sketch); a plain list of 20 000 rows (scrolls smoothly, 0 % CPU when left alone); type a filter, press Escape once (filter cleared, dialog open) and again (closed).
- [ ] **Step 6: Commit** `feat(dialog): the list component and the list dialog`.

---

### Task 5: Calendar, colour, text, picture, progress and form

**Files:**
- Create: `rustop-common/src/dialog/calendar.rs`, `rustop-common/src/dialog/progress.rs`, `rustop-common/src/dialog/picture.rs`, `dialog/src/app/more.rs`
- Modify: `rustop-common/src/dialog/mod.rs`, `dialog/src/app/mod.rs`

**Interfaces:**
- Produces, in `rustop_common::dialog::calendar`:
  ```rust
  pub fn days_in_month(year: i32, month: u32) -> u32;
  /// 0 = Sunday.
  pub fn weekday(year: i32, month: u32, day: u32) -> u32;
  /// Whether the three make a real date (month 1-12, day within the month).
  pub fn valid(year: i32, month: u32, day: u32) -> bool;
  /// A month grid, weeks starting on Sunday, with previous/next month buttons. `date` is (year, month, day).
  /// True when a day was double-clicked.
  pub fn show(ui: &mut egui::Ui, date: &mut (i32, u32, u32), today: (i32, u32, u32)) -> bool;
  ```
- Produces, in `rustop_common::dialog::progress`: `pub fn bar(ui: &mut egui::Ui, fraction: Option<f32>)` (`None` pulses, and asks for a repaint about 30 times a second only then).
- Produces, in `rustop_common::dialog::picture`: `pub fn load(path: &std::path::Path, max_side: u32) -> Result<egui::ColorImage, String>` (svg through `icons::load`; png, jpg, webp, gif through `image`; scaled down to `max_side`, never up; a file over 64 MiB is refused).
- Produces: `pub fn view(kind: &Kind) -> Option<Box<dyn View>>` in `more.rs` for `Calendar`, `Color`, `TextView`, `Picture`, `Progress`, `Form`.

Behaviour:
- **Calendar**: text above the grid; an invalid starting date becomes today; a double click on a day is `Event::Accept`. `value()`: `Value::Date`. Today comes from `chrono::Local::now()`.
- **Color**: egui's colour picker (`egui::color_picker::color_picker_color32`), with alpha only if `alpha`. `value()`: `Value::Color`.
- **TextView**: a scrolling monospace `TextEdit::multiline`, read-only unless `editable`; `Update::Append` adds text and, with `auto_scroll`, follows the end; `checkbox`: a checkbox under the text, and `enabled(&How::Ok)` is false until it is ticked; `entry` (kdialog `--textinputbox`): always editable. `value()`: `Value::Text` when editable, else `Value::None`. Default size 560×420, resizable.
- **Picture**: the picture loaded on a thread with `picture::load(path, 1024)`, shown at most 800×600; an error is shown as text in `cur().error`. With `entry`: a text field under it and `Value::Text`.
- **Progress**: text, bar, and under it "62 %" and, with `time_remaining`, "about H:MM:SS left" (elapsed × (100 − p) / p; nothing at 0 or 100). Updates: `Percent` (0-100), `Label`, `Pulsate`, `Buttons` (replaces the dialog's buttons: `app/mod.rs` handles this one), `Done` (bar to 100 %, pulsing stops; with `auto_close` answer `How::Ok`), `Close(how)` (answer `how`). `enabled(&How::Ok)` is false until 100 % or `Done`.
- **Form**: one row per field, label at the left; `Calendar` as a button showing the date that opens the grid in a popup; `List` with the list component (`Select::One`); `Multiline` three lines high. `value()`: `Value::Fields` in order: `Text` for entry, password, multiline and combo (a combo with nothing selected: `" "`), `Date`, `Rows` (the one chosen row or none), `Text("true"|"false")` for a checkbox.

- [ ] **Step 1: Write the failing tests** in `calendar.rs`:

```rust
#[test]
fn month_lengths_and_weekdays() {
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(2100, 2), 28);
    assert_eq!(days_in_month(2026, 12), 31);
    assert_eq!(weekday(2026, 12, 28), 1);     // a Monday
    assert_eq!(weekday(2000, 1, 1), 6);       // a Saturday
    assert!(valid(2024, 2, 29) && !valid(2026, 2, 29) && !valid(2026, 13, 1) && !valid(2026, 1, 0));
}
```
and in `more.rs`:
```rust
#[test]
fn progress_enables_ok_only_at_the_end() {
    let mut p = ProgressView::new(&Text::default(), 0.0, false, false, false);
    assert!(!p.enabled(&How::Ok));
    p.update(Update::Percent(100.0)); assert!(p.enabled(&How::Ok));
    let mut q = ProgressView::new(&Text::default(), 10.0, true, false, false);
    q.update(Update::Done); assert!(q.enabled(&How::Ok));
}
#[test]
fn text_view_checkbox_gates_ok() {
    let mut t = TextViewState::new("x", false, Some("I agree".into()));
    assert!(!t.enabled(&How::Ok)); t.ticked = true; assert!(t.enabled(&How::Ok));
    assert_eq!(t.value(), Value::None);
}
#[test]
fn form_values_in_order() {
    let f = FormView::new(&Text::default(), &[Field::Entry { label: "a".into(), value: "x".into() }, Field::Checkbox { label: "c".into() },
        Field::Combo { label: "k".into(), values: vec![], value: None, free: false }]);
    assert_eq!(f.value(), Value::Fields(vec![Value::Text("x".into()), Value::Text("false".into()), Value::Text(" ".into())]));
}
```

- [ ] **Step 2: Run** the tests — expected: fail to compile.
- [ ] **Step 3: Implement.** Before writing the month grid, read `fantical/src/ui.rs` `fn grid`: if fantical's grid can use `calendar::show` without losing its event marks, leave fantical alone anyway and say so in the commit body (changing fantical is not in this plan).
- [ ] **Step 4: Run** tests and clippy for both crates.
- [ ] **Step 5: Check off screen** each of the six with `rustop-dialog request`; for progress, a second shell cannot feed a `request`-mode dialog, so check its updates in Task 7. Check that a pulsing bar repaints and a still one does not (`top`).
- [ ] **Step 6: Commit** `feat(dialog): calendar, colour, text, picture, progress and form dialogs`.

---

### Task 6: The zenity front-end: options, the simple dialogs, output and exit codes

**Files:**
- Create: `dialog/src/text.rs`, `dialog/src/zenity/mod.rs`, `dialog/src/zenity/args.rs`, `dialog/src/zenity/build.rs`, `dialog/src/zenity/print.rs`, `dialog/src/zenity/feed.rs` (in this task only `#[derive(Clone, Debug, PartialEq)] pub enum Stdin { None, Progress, ListCells { columns: usize }, Text, Notify }`)
- Modify: `dialog/src/main.rs`, `dialog/src/request.rs` (`Fail`)

**Interfaces:**
- Consumes: `Dialog`, `Answer`, `app::run`, `Hooks`.
- Produces, in `dialog/src/text.rs`:
  ```rust
  /// GLib's g_strcompress: \n \t \r \b \f \v, octal \NNN, any other \x → x.
  pub fn compress(s: &str) -> String;
  /// strftime patterns through chrono; an invalid pattern gives the pattern itself.
  pub fn strftime(pattern: &str, year: i32, month: u32, day: u32) -> String;
  /// Qt date patterns: d dd ddd dddd M MM MMM MMMM yy yyyy, text in single quotes literal.
  pub fn qt_date(pattern: &str, year: i32, month: u32, day: u32) -> String;
  ```
- Produces, in `dialog/src/zenity/mod.rs`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Dialect { Zenity, Qarma }
  pub struct Env { pub vars: Vec<(String, String)>, pub today: (i32, u32, u32) }   // ZENITY_* and DIALOG_* are read from vars
  // `Fail` lives in `dialog/src/request.rs` (kdialog uses it too):
  // #[derive(Debug, PartialEq)] pub struct Fail { pub stderr: String, pub code: i32 }
  #[derive(Debug, PartialEq)]
  pub enum Action {
      Show(Box<Dialog>),
      Print(String),                       // --version, --help: to stdout, exit 0
      Notify { title: String, body: String, icon: String, listen: bool },   // Task 7
      HandOver,                            // Task 8
  }
  pub struct Invocation { pub dialect: Dialect, pub action: Action, pub out: print::Out, pub warnings: Vec<String>,
                          pub stdin: feed::Stdin /* always `Stdin::None` in this task */, pub auto_kill: bool }
  pub fn parse(dialect: Dialect, args: &[String], env: &Env) -> Result<Invocation, Fail>;
  /// The process: parse, warnings to stderr, show, print, exit code.
  pub fn main(dialect: Dialect, args: Vec<String>) -> i32;
  ```
- Produces, in `print.rs`: `pub struct Out { … }` (what `parse` learned that the printer needs: the mode, separator, print columns, date pattern, exit codes) and `pub fn output(out: &Out, answer: &Answer, dialog: &Dialog) -> (Vec<u8>, i32)`.

Scope of this task: the general options, `--info --warning --error --question --entry --password --scale --calendar --color-selection`, `--version`, `--help*`. The other modes parse to `Fail { stderr: "This option is not available. Please see --help for all possible usages.\n", code: 255 }` until Tasks 7 and 10.

Rules, all from the catalogue's zenity part (§ numbers) unless marked:
- Parser (§2 "Parser rules"): `--opt value` and `--opt=value`; no abbreviations; last value wins; integers in base 0 (`0x10`, `010`; `08`, `1.5`, empty are errors); `--` ends options and is dropped (the kept `--` cell is a bug: not copied); `-h`, `-?`.
- Errors (§9): no mode → `You must specify a dialog type. See 'zenity --help' for details\n`, 255; any parse error → the "This option is not available…" line, 255; two modes → `Two or more dialog options specified\n`, 255; an option of another mode → `--X is not supported for this dialog\n`, 255 for the options §2 lists, silently ignored for the ones it lists as ignored. `--cancel-label` with info, warning or error: 255. The scale's range errors and `--auto-close --percentage=100` print their message and exit 255 (the originals' exit 0 for the scale is the bug).
- Deprecated options (§2): `--window-icon` and `--icon-name` warn and act as `--icon`; `--attach`, `--confirm-overwrite`, `--hint`, `--mid-search` warn and do nothing. Exact warning texts in §2. `--modal`, `--app-id`: accepted, nothing.
- Defaults (§8 table): headings (the `Dialog.title` when `--title` is absent), texts, buttons. Question: `No` (How::Cancel) then `Yes` (How::Ok), default Yes, or No with `--default-cancel`; `--switch` leaves only the extra buttons and needs one. Others: `Cancel` (How::Cancel), `OK` (How::Ok); info, warning, error: `OK` only. `--ok-label`, `--cancel-label` relabel. `--extra-button` (repeatable) adds `How::Extra(i)` before the standard buttons. A leading `_` mnemonic mark in a label is removed.
- Text (§8 table): `--text` goes through `text::compress` and is markup for messages (unless `--no-markup`, which also turns the escapes off), scale and calendar; no markup for entry and password. For qarma, escapes are not processed (catalogue, qarma §6).
- Entry (§9.8): choices are `--entry-text` followed by the positionals; a combo only when there are two or more.
- Calendar: an invalid `--day/--month/--year` warns `Invalid date provided. Falling back to today's date.\n` and uses today. Date pattern: `--date-format`; zenity default `%m/%d/%Y`; for qarma a pattern containing `%` is strftime, otherwise a Qt pattern, default `yyyy-MM-dd` (my call: Qt's locale short form is not reproduced).
- Output (§3 tables): what each mode prints on OK and on timeout, always with `\n` except where the table says not; an extra button prints its label and `\n` and nothing else. Colour: zenity `rgb(r,g,b)` or `rgba(r,g,b,a)` with `a` as a decimal 0-1 when not opaque; qarma `#rrggbb`.
- Exit codes (§3): OK 0, Cancel 1, Esc/closed 1, extra 1, timeout 5, each overridden by `ZENITY_OK`, `DIALOG_OK` and so on, read with C `atoi` rules; no window could be opened: the reason on stderr and 1 (Task 8 puts the real program in front of that). Qarma uses zenity's codes and errors throughout (spec, "My calls"), and honours the variables too.
- Sizes and the rest: `--width`, `--height` (the window's inner size), `--icon` (`Icon::Named`), `--no-wrap` (`wrap: false`), `--ellipsize` (accepted), `--hide-text`, `--hide-value`, `--password --text`. `--print-partial`: `Hooks.changed` writes each new value and `\n` as it changes.
- `--version`: zenity `4.2.2\n`; qarma `1.1.0\n`. `--help` and `--help-<group>`: a short usage text naming the modes, exit 0 (the full option listing is not reproduced: my call).
- `main`: `--timeout` only if > 0. Stdout through `write_all`, errors ignored (Review Focus 2).

- [ ] **Step 1: Write the failing tests.** In `text.rs`:

```rust
#[test]
fn escapes() {
    assert_eq!(compress(r"a\nb\tc\\d\101\q"), "a\nb\tc\\dAq");
    assert_eq!(compress("trailing\\"), "trailing");
}
#[test]
fn dates() {
    assert_eq!(strftime("%Y-%m-%d", 2026, 12, 28), "2026-12-28");
    assert_eq!(strftime("%m/%d/%Y", 2024, 2, 3), "02/03/2024");
    assert_eq!(qt_date("yyyy-MM-dd", 2026, 12, 28), "2026-12-28");
    assert_eq!(qt_date("ddd MMM d yyyy", 2026, 12, 28), "Mon Dec 28 2026");
    assert_eq!(qt_date("d 'of' MMMM yy", 2026, 3, 5), "5 of March 26");
}
```
In `zenity/mod.rs` (helper `p(args) = parse(Dialect::Zenity, &args.iter().map(…).collect(), &env())`, `env()` with no variables and today 2026-12-28; helper `out(args, answer) = output(&inv.out, &answer, dialog)`):

```rust
#[test]
fn errors_are_the_originals() {
    assert_eq!(p(&[]).unwrap_err(), Fail { stderr: "You must specify a dialog type. See 'zenity --help' for details\n".into(), code: 255 });
    for bad in [&["--bogus"][..], &["--info", "--width=08"], &["--info", "--width=abc"], &["--vers"], &["--question", "--switch"]] {
        assert_eq!(p(bad).unwrap_err(), Fail { stderr: "This option is not available. Please see --help for all possible usages.\n".into(), code: 255 }, "{bad:?}");
    }
    assert_eq!(p(&["--info", "--entry"]).unwrap_err().stderr, "Two or more dialog options specified\n");
    assert_eq!(p(&["--info", "--day=3"]).unwrap_err().stderr, "--day is not supported for this dialog\n");
    assert_eq!(p(&["--info", "--cancel-label=x"]).unwrap_err().code, 255);
    assert_eq!(p(&["--scale", "--min-value=5", "--max-value=5"]).unwrap_err().code, 255);
}
#[test]
fn question_defaults_and_buttons() {
    let inv = p(&["--question", "--extra-button=Maybe", "--ok-label=_Sure"]).unwrap();
    let Action::Show(d) = &inv.action else { panic!() };
    assert_eq!(d.title, "Question");
    assert_eq!(d.buttons.iter().map(|b| (b.label.as_str(), b.how.clone())).collect::<Vec<_>>(),
               [("Maybe", How::Extra(0)), ("No", How::Cancel), ("Sure", How::Ok)]);
    assert_eq!(d.default, Some(2));
    assert!(matches!(&d.kind, Kind::Message { text, icon: Icon::Question, .. } if text.s == "Are you sure you want to proceed?" && text.markup));
}
#[test]
fn text_escapes_and_markup() {
    let Action::Show(d) = p(&["--info", r"--text=a\nb"]).unwrap().action else { panic!() };
    assert!(matches!(&d.kind, Kind::Message { text, .. } if text.s == "a\nb"));
    let Action::Show(d) = p(&["--info", "--no-markup", r"--text=a\nb"]).unwrap().action else { panic!() };
    assert!(matches!(&d.kind, Kind::Message { text, .. } if text.s == r"a\nb" && !text.markup));
}
#[test]
fn entry_is_a_combo_from_two_choices() {
    let k = |a: &[&str]| { let Action::Show(d) = p(a).unwrap().action else { panic!() }; d.kind };
    assert!(matches!(k(&["--entry", "one"]), Kind::Entry { choices, .. } if choices.is_empty()));
    assert!(matches!(k(&["--entry", "--entry-text=a", "b"]), Kind::Entry { choices, value, free: true, .. } if choices == ["a", "b"] && value == "a"));
}
#[test]
fn output_and_exit_codes() {
    let ok = |v| Answer { how: How::Ok, value: v, dont_again: false };
    assert_eq!(out(&["--entry"], ok(Value::Text("hi".into()))), (b"hi\n".to_vec(), 0));
    assert_eq!(out(&["--password", "--username"], ok(Value::UserPass { user: "u".into(), pass: "p".into() })), (b"u|p\n".to_vec(), 0));
    assert_eq!(out(&["--scale"], ok(Value::Number(42.0))), (b"42\n".to_vec(), 0));
    assert_eq!(out(&["--calendar"], ok(Value::Date { year: 2024, month: 2, day: 3 })), (b"02/03/2024\n".to_vec(), 0));
    assert_eq!(out(&["--calendar", "--date-format=%Y-%m-%d"], ok(Value::Date { year: 2024, month: 2, day: 3 })), (b"2024-02-03\n".to_vec(), 0));
    assert_eq!(out(&["--color-selection"], ok(Value::Color([255, 128, 0, 255]))), (b"rgb(255,128,0)\n".to_vec(), 0));
    assert_eq!(out(&["--info"], ok(Value::None)), (vec![], 0));
    let how = |h| Answer { how: h, value: Value::Text("cur".into()), dont_again: false };
    assert_eq!(out(&["--entry"], how(How::Cancel)), (vec![], 1));
    assert_eq!(out(&["--entry"], how(How::Closed)), (vec![], 1));
    assert_eq!(out(&["--entry"], how(How::Timeout)), (b"cur\n".to_vec(), 5));
    assert_eq!(out(&["--password"], how(How::Timeout)), (vec![], 5));
    assert_eq!(out(&["--question", "--extra-button=Maybe"], how(How::Extra(0))), (b"Maybe\n".to_vec(), 1));
}
#[test]
fn exit_codes_from_the_environment() {
    let env = Env { vars: vec![("ZENITY_CANCEL".into(), "7".into()), ("DIALOG_ESC".into(), "9x".into()), ("ZENITY_TIMEOUT".into(), "junk".into())], today: (2026, 12, 28) };
    let inv = parse(Dialect::Zenity, &["--entry".to_string()], &env).unwrap();
    let Action::Show(d) = &inv.action else { panic!() };
    let code = |h| output(&inv.out, &Answer { how: h, value: Value::None, dont_again: false }, d).1;
    assert_eq!((code(How::Cancel), code(How::Closed), code(How::Timeout)), (7, 9, 0));
}
#[test]
fn qarma_differs() {
    let q = |a: &[&str]| parse(Dialect::Qarma, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &env()).unwrap();
    let inv = q(&["--color-selection"]);
    let Action::Show(d) = &inv.action else { panic!() };
    assert_eq!(output(&inv.out, &Answer { how: How::Ok, value: Value::Color([255, 128, 0, 255]), dont_again: false }, d).0, b"#ff8000\n");
    let inv = q(&["--calendar", "--date-format=yyyy/MM/dd"]);
    let Action::Show(d) = &inv.action else { panic!() };
    assert_eq!(output(&inv.out, &Answer { how: How::Ok, value: Value::Date { year: 2026, month: 1, day: 2 }, dont_again: false }, d).0, b"2026/01/02\n");
    let Action::Show(d) = q(&["--info", r"--text=a\nb"]).action else { panic!() };
    assert!(matches!(&d.kind, Kind::Message { text, .. } if text.s == r"a\nb"));
    assert!(matches!(q(&["--version"]).action, Action::Print(v) if v == "1.1.0\n"));
}
```
Add a row to these tables for every other line of the catalogue's §2 "Options used in the wrong mode", §3 and §8 tables that belongs to this task's modes.

- [ ] **Step 2: Run** `cargo test -p rustop-dialog zenity text` — expected: fails to compile.
- [ ] **Step 3: Implement.** `args.rs` is one table (`name`, takes a value, kind, which modes accept it, what a wrong mode does) and one loop; `build.rs` turns the parsed options into the `Dialog`; `print.rs` holds `Out` and `output`. Wire `zenity` and `qarma` in `main.rs`.
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Check the whole path off screen**: `../target/release/rustop-dialog zenity --question --text='Delete <b>3</b> pictures?' --timeout=2; echo $?` prints nothing and `5`; `RUSTOP_DIALOG_BIN=../target/release/rustop-dialog ../dialog/scripts/zenity --entry --entry-text=hi --timeout=1` prints `hi`; `../target/release/rustop-dialog zenity --entry --timeout=1 | head -c0; echo ${pipestatus[1]}` (in zsh) prints `5`, not 101 (Review Focus 2).
- [ ] **Step 6: Commit** `feat(dialog): the zenity front-end for the simple dialogs`.

---

### Task 7: zenity's list, forms, text view, progress and notification, with their stdin protocols

**Files:**
- Create: `dialog/src/notify.rs`
- Modify: `dialog/src/zenity/feed.rs`, `args.rs`, `build.rs`, `print.rs`, `mod.rs`, `dialog/Cargo.toml` (`zbus = "5.19"`)

**Interfaces:**
- Consumes: Task 6's parser and printer; `Hooks`, `Feeder`, `Update`.
- Produces, in `feed.rs`:
  ```rust
  /// One progress line → the updates it causes. Pure.
  pub fn progress_line(dialect: Dialect, line: &str) -> Vec<Update>;
  /// Reads `input` line by line (lossy UTF-8, a line capped at 1 MiB) and feeds the dialog until EOF.
  pub fn run(stdin: Stdin, dialect: Dialect, input: impl std::io::BufRead, feeder: Feeder);
  ```
- Produces, in `notify.rs`: `pub fn send(app: &str, replaces: u32, icon: &str, title: &str, body: &str, timeout_ms: i32) -> Result<u32, String>` (a blocking `org.freedesktop.Notifications.Notify` call).

Rules (catalogue, zenity §3-§7 and §9; qarma §1-§3 for its variants):
- **List** (§5): cells from the positionals, an incomplete last row dropped; from stdin (only when there are no positionals) one cell per line, a partial last row kept. `--checklist`/`--radiolist` make column 1 the state column; `--imagelist` the picture column. Plain single lists preselect row 0; `--multiple` preselects nothing. The three sanity errors print their text and exit 255 (the originals' 0 is the bug). `--print-column` (comma list, `ALL` in any case; default 1, or 2 with a state column; `ALL` skips the state column), `--hide-column`, `--hide-header`, `--editable`, `--separator` (unescaped with `compress`). Output: every printed cell of every chosen row joined by the separator, then `\n`; nothing at all when nothing is chosen. Qarma: `ALL` (exact case only) joins a row's cells with a tab and rows with the separator; an empty choice prints `\n`; `--mid-search` is accepted silently; `--hide-column` may repeat.
- **Forms** (§7): fields in command-line order; the Nth `--combo-values`, `--list-values`, `--column-values` belong to the Nth combo or list (column values fall back to the first set; none: one column named `column`); `--show-header`; `--forms-date-format` (also accepted as `--date-format` when the mode is forms: my call, the original rejects it); `--separator` literal. Output: values joined by the separator, `\n`; a list's cells joined by `,`. Qarma adds `--add-checkbox`, `--entry-value`, `--combo-default`, `--combo-free-entry`, `--tooltip` (accepted, not shown), binds values by position as its §1 describes, and joins a list's cells with nothing.
- **Text view** (§4): `--filename` (unreadable: warning on stderr, empty view) or stdin appended live; `--editable`, `--checkbox`, `--auto-scroll`, `--no-wrap`, `--font` (only a trailing number is used, as the size). Output only with `--editable`: the text with no newline added (qarma: with `\n`). `--html`, `--url`, `--no-interaction`: the "not available" failure.
- **Progress** (§4 table): `progress_line` implements the table exactly, including the digit-skipping number reader (`50%` → 50, `5/10` → 510 → 100) and that a number does not stop pulsing. EOF sends `Update::Done`. Buttons: `Cancel` and `OK`; `--auto-close` removes OK; `--no-cancel` removes Cancel and makes the dialog not closable. `--auto-kill` (in `main`): on the Cancel button send SIGHUP to the parent process (qarma: SIGTERM on anything but OK). Qarma's reader (qarma §3): leading digits only, no `pulsate:` lines.
- **Notification** (§3, §4): with `--text` and no `--listen`: text unescaped, split at the first newline into title and body, sent, exit 0; neither: exit 1 silently; `--listen`: lines `command: value` (`message`/`tooltip` send, replacing the last; `icon` sets the icon; `visible` ignored; no colon → stderr `Could not parse command from stdin`), and the process stays after EOF until killed or `--timeout`. No window in any case.

- [ ] **Step 1: Write the failing tests.** In `feed.rs`:

```rust
#[test]
fn zenity_progress_lines() {
    use Update::*;
    let z = |l| progress_line(Dialect::Zenity, l);
    assert_eq!(z("42"), [Percent(42.0)]);
    assert_eq!(z("50%"), [Percent(50.0)]);
    assert_eq!(z("5/10"), [Percent(100.0)]);
    assert_eq!(z("12.5"), [Percent(12.5)]);
    assert_eq!(z("# Unpacking <b>x</b>"), [Label(Text { s: "Unpacking <b>x</b>".into(), markup: true })]);
    assert_eq!(z("pulsate:false"), [Pulsate(false)]);
    assert_eq!(z("pulsate:FALSE"), [Pulsate(false)]);
    assert_eq!(z("pulsate:yes"), [Pulsate(true)]);
    for ignored in ["pulsate", " 5", "-5", "abc", ""] { assert!(z(ignored).is_empty(), "{ignored:?}"); }
}
#[test]
fn qarma_progress_lines() {
    let q = |l| progress_line(Dialect::Qarma, l);
    assert_eq!(q("50.7"), [Update::Percent(50.0)]);
    assert!(q("pulsate:true").is_empty());
}
#[test]
fn bad_stdin_does_not_stop_the_reader() {
    // Collect what a reader sends, with a Feeder made for tests (`Feeder::for_test() -> (Feeder, Receiver<Update>)`).
    let (f, rx) = Feeder::for_test();
    let mut input = Vec::from(&b"10\n\xff\xfe\n"[..]);
    input.extend(std::iter::repeat(b'x').take(3 << 20)); input.extend(b"\n90\n");
    run(Stdin::Progress, Dialect::Zenity, std::io::Cursor::new(input), f);
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Update::Percent(10.0), Update::Percent(90.0), Update::Done]);
}
#[test]
fn list_cells_become_rows() {
    let (f, rx) = Feeder::for_test();
    run(Stdin::ListCells { columns: 2 }, Dialect::Zenity, std::io::Cursor::new("a\nb  \nc\n"), f);
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Update::Row(vec!["a".into(), "b".into()]), Update::Row(vec!["c".into()]), Update::Done]);
}
```
In `zenity/mod.rs`:
```rust
#[test]
fn list_printing() {
    let rows = |r: &[&[&str]]| Answer { how: How::Ok, value: Value::Rows(r.iter().map(|x| x.iter().map(|c| c.to_string()).collect()).collect()), dont_again: false };
    assert_eq!(out(&["--list", "--column=A", "--column=B", "a", "b"], rows(&[&["a", "b"]])).0, b"a\n");
    assert_eq!(out(&["--list", "--column=A", "--column=B", "--print-column=2,1", "a", "b"], rows(&[&["a", "b"]])).0, b"b|a\n");
    assert_eq!(out(&["--list", "--column=A", "--column=B", "--print-column=all", "--separator=\\n", "--multiple", "a", "b", "c", "d"], rows(&[&["a", "b"], &["c", "d"]])).0, b"a\nb\nc\nd\n");
    assert_eq!(out(&["--list", "--checklist", "--column=x", "--column=N", "TRUE", "one", "FALSE", "two"], rows(&[&["TRUE", "one"]])).0, b"one\n");
    assert_eq!(out(&["--list", "--checklist", "--column=x", "--column=N", "--print-column=ALL", "TRUE", "one"], rows(&[&["TRUE", "one"]])).0, b"one\n");
    assert_eq!(out(&["--list", "--column=A", "a"], rows(&[])), (vec![], 0));
}
#[test]
fn list_cells_and_state() {
    let Action::Show(d) = p(&["--list", "--radiolist", "--column=x", "--column=N", "TRUE", "one", "true", "two", "dangling"]).unwrap().action else { panic!() };
    let Kind::List(l) = &d.kind else { panic!() };
    assert_eq!((l.rows.len(), l.state_column, l.select.clone()), (2, true, Select::Radio));
    assert_eq!(p(&["--list", "a"]).unwrap_err(), Fail { stderr: "No column titles specified for List dialog.\n".into(), code: 255 });
    assert_eq!(p(&["--list", "--column=A"]).unwrap().stdin, Stdin::ListCells { columns: 1 });
}
#[test]
fn forms_output() {
    let a = Answer { how: How::Ok, dont_again: false, value: Value::Fields(vec![Value::Text("x".into()), Value::Text(" ".into()),
        Value::Rows(vec![vec!["1".into(), "2".into()]]), Value::Date { year: 2026, month: 12, day: 28 }]) };
    assert_eq!(out(&["--forms", "--add-entry=E", "--add-combo=C", "--add-list=L", "--list-values=1|2", "--column-values=A|B", "--add-calendar=D", "--forms-date-format=%Y-%m-%d"], a).0, b"x| |1,2|2026-12-28\n");
}
#[test]
fn progress_buttons() {
    let b = |a: &[&str]| { let Action::Show(d) = p(a).unwrap().action else { panic!() }; (d.buttons.iter().map(|b| b.label.clone()).collect::<Vec<_>>(), d.closable) };
    assert_eq!(b(&["--progress"]), (vec!["Cancel".to_string(), "OK".to_string()], true));
    assert_eq!(b(&["--progress", "--auto-close", "--no-cancel"]), (vec![], false));
    assert_eq!(p(&["--progress", "--auto-close", "--percentage=100"]).unwrap_err().stderr, "Combining the options --auto-close and --percentage=100 is not supported.\n");
}
```
Add rows for the qarma variants named in the rules.

- [ ] **Step 2: Run** the tests — expected: fail to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Check off screen**: `(echo 10; sleep 1; echo '# Half'; echo 50; sleep 1; echo 100) | ../target/release/rustop-dialog zenity --progress --auto-close; echo $?` (screenshot in between; ends by itself with 0); `seq 1 20000 | ../target/release/rustop-dialog zenity --list --column=N --timeout=3` (rows arrive, window responsive, prints `1` and exits 5); `yes | ../target/release/rustop-dialog zenity --text-info --timeout=3` (stays responsive: cap what the view keeps at 16 MiB, dropping the oldest text). Notifications: under `dbus-run-session`, with `dbus-monitor` watching, `zenity --notification --text='T\nB'` sends title `T`, body `B` (a missing notification server makes `send` return `Err`: stderr, exit 1).
- [ ] **Step 6: Commit** `feat(dialog): zenity's list, forms, text view, progress and notification`.

---

### Task 8: Handing over to the real program, and qarma's extra modes

**Files:**
- Create: `dialog/src/handover.rs`
- Modify: `dialog/src/zenity/args.rs`, `build.rs`, `mod.rs`

**Interfaces:**
- Produces, in `handover.rs`:
  ```rust
  /// The first executable called `name` on `path` that is not one of ours: not in `skip_dirs`,
  /// and not resolving to `this_exe`.
  pub fn find(name: &str, path: &std::ffi::OsStr, skip_dirs: &[std::path::PathBuf], this_exe: &std::path::Path) -> Option<std::path::PathBuf>;
  /// `find` with the real PATH, `~/.local/bin/rustop` and `<this exe's folder>/rustop`, then exec. Returns only on failure.
  pub fn exec(name: &str, args: &[String]) -> std::io::Error;
  ```
- Consumes: `Action::HandOver`.

Rules: **no window.** In `zenity::main`, when `app::run` returns `Err` (no window could be opened), call `handover::exec("zenity" or "qarma", &args)`; only if that returns, print the reason to stderr and exit 1. Nothing may have been read from stdin before that point (the feeder starts only once the window exists). Task 11 does the same for kdialog.

For `Dialect::Qarma`, `--font-selection` and `--dzen` (first on the command line, as qarma's "first mode flag wins") give `Action::HandOver`; `main` then calls `handover::exec("qarma", args)` and, when that returns, prints `rustop-dialog: qarma is not installed, and --font-selection is not built in\n` to stderr and exits 1. `--about` for zenity and `--html`/`--url` stay failures (spec, "My calls"). Qarma's remaining additions in this task: `--entry --values=a|b|c --int=N --float=X`, `--password --prompt=TEXT`, `--selectable-labels` (accepted), `--pos`, `--popup`, `--class`, `--name` (accepted, nothing), `--color-selection --custom-palette` (accepted, nothing), `--file-selection --preview-images` (accepted; Task 10). Entry output with `--int`: `%d`; with `--float`: two decimals.

- [ ] **Step 1: Write the failing tests** in `handover.rs` (with a temp dir holding `a/zenity` (a link to a fake "this exe"), `shims/zenity`, `b/zenity`, all executable):

```rust
#[test]
fn skips_ourselves_and_the_shims() {
    // PATH = shims:a:b → b/zenity
    assert_eq!(find("zenity", &path, &[shims.clone()], &this_exe), Some(b.join("zenity")));
    assert_eq!(find("qarma", &path, &[shims], &this_exe), None);
}
```
and in `zenity/mod.rs`:
```rust
#[test]
fn qarma_hands_its_rarities_over() {
    let q = |a: &[&str]| parse(Dialect::Qarma, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &env());
    assert!(matches!(q(&["--font-selection"]).unwrap().action, Action::HandOver));
    assert!(matches!(q(&["--dzen", "-p"]).unwrap().action, Action::HandOver));
    assert_eq!(parse(Dialect::Zenity, &["--font-selection".to_string()], &env()).unwrap_err().code, 255);
    let inv = q(&["--entry", "--float=1.5"]).unwrap();
    let Action::Show(d) = &inv.action else { panic!() };
    assert_eq!(output(&inv.out, &Answer { how: How::Ok, value: Value::Number(2.0), dont_again: false }, d).0, b"2.00\n");
    assert!(matches!(q(&["--entry", "--values=a|b"]).unwrap().action, Action::Show(d) if matches!(&d.kind, Kind::Entry { choices, free: true, .. } if choices == &["a", "b"])));
}
```

- [ ] **Step 2: Run** — expected: fail to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Commit** `feat(dialog): qarma's additions, and its rarities handed to the real program`.

---

### Task 9: The file picker's model

**Files:**
- Create: `rustop-common/src/dialog/files/mod.rs`, `model.rs`, `places.rs`
- Modify: `rustop-common/src/dialog/mod.rs`

**Interfaces:**
- Produces, in `rustop_common::dialog::files`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Mode { Open, OpenMany, Save, Folder, Folders }
  #[derive(Clone, Debug, PartialEq)]
  pub struct Filter { pub name: String, pub patterns: Vec<String> }
  #[derive(Clone, Debug, PartialEq)]
  pub struct Entry { pub name: std::ffi::OsString, pub dir: bool, pub hidden: bool,
                     pub size: u64,            // bytes, or the item count for a folder (u64::MAX: unknown)
                     pub modified: Option<std::time::SystemTime> }
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum SortKey { Name, Size, Modified }
  /// Reads a folder. Blocks: call it on a worker thread.
  pub fn list(dir: &std::path::Path) -> std::io::Result<Vec<Entry>>;
  /// Case-insensitive glob: `*`, `?`, `[abc]`, `[a-z]`. An empty pattern list matches everything.
  pub fn matches(patterns: &[String], name: &std::ffi::OsStr) -> bool;
  /// "640 kB", "3.2 MB", "12 items" (decimal units, one decimal from MB up).
  pub fn size_text(e: &Entry) -> String;
  pub struct Model { /* folder, entries or the error, filter index, typed text, hidden shown, sort, selection, history */ }
  impl Model {
      pub fn new(mode: Mode, folder: std::path::PathBuf, filters: Vec<Filter>, filter: usize) -> Model;
      pub fn folder(&self) -> &std::path::Path;
      pub fn go(&mut self, folder: std::path::PathBuf);        // clears entries, selection and typed text; pushes history
      pub fn back(&mut self) -> bool;
      pub fn up(&mut self) -> bool;
      pub fn loaded(&mut self, folder: &std::path::Path, result: std::io::Result<Vec<Entry>>); // ignored if `folder` is not the current one
      pub fn error(&self) -> Option<&str>;                      // "Can't read this folder: …"
      pub fn set_typed(&mut self, text: &str);
      pub fn set_filter(&mut self, index: usize);
      pub fn toggle_hidden(&mut self);
      pub fn sort_by(&mut self, key: SortKey);
      /// What the list shows: folders first, then by the sort; files must match the filter's patterns
      /// (in Folder and Folders modes no files at all); everything must contain the typed text (any case).
      pub fn visible(&self) -> Vec<&Entry>;
      pub fn select(&mut self, name: &std::ffi::OsStr, add: bool);   // `add` only in OpenMany and Folders
      pub fn selected(&self) -> Vec<std::path::PathBuf>;
      /// The answer if the user accepts now. Save: folder + `name` (None if `name` is empty or contains '/').
      /// Folder with nothing selected: the folder shown. Open with nothing selected: None.
      pub fn answer(&self, name: &str) -> Option<Vec<std::path::PathBuf>>;
      /// Completes a typed path: (the text extended to the longest common prefix, the candidates).
      pub fn complete(typed: &str, home: &std::path::Path) -> (String, Vec<String>);
  }
  ```
- Produces, in `rustop_common::dialog::files::places`:
  ```rust
  #[derive(Clone, Debug, PartialEq)]
  pub struct Place { pub name: String, pub path: std::path::PathBuf }
  /// Home, then the XDG user folders that exist, from `user_dirs` (the text of ~/.config/user-dirs.dirs).
  pub fn places(home: &std::path::Path, user_dirs: &str) -> Vec<Place>;
  /// GTK's bookmarks file: `file:///path optional label` per line.
  pub fn bookmarks(text: &str) -> Vec<Place>;
  pub fn add_bookmark(text: &str, path: &std::path::Path) -> String;     // unchanged if already there
  pub fn remove_bookmark(text: &str, path: &std::path::Path) -> String;
  /// Mounted volumes a user expects to see, from the text of /proc/self/mountinfo:
  /// mount points under /run/media, /media and /mnt, and file systems of type cifs, nfs, nfs4, sshfs (fuse.sshfs).
  pub fn devices(mountinfo: &str) -> Vec<Place>;
  /// The patterns of a MIME type, from the text of /usr/share/mime/globs2 (`weight:type:glob`); `image/*` works.
  pub fn mime_globs(globs2: &str, mime: &str) -> Vec<String>;
  /// `file://` URIs both ways, percent-encoding every byte outside unreserved characters and '/'.
  pub fn to_uri(path: &std::path::Path) -> String;
  pub fn from_uri(uri: &str) -> Option<std::path::PathBuf>;
  ```

- [ ] **Step 1: Write the failing tests** (`model.rs`, with a temp dir built by a helper; `places.rs` with literal texts):

```rust
#[test]
fn globs_ignore_case() {
    let p = vec!["*.png".to_string(), "*.jp?g".to_string(), "[a-c]*.txt".to_string()];
    for yes in ["x.PNG", "y.jpeg", "b.txt"] { assert!(matches(&p, yes.as_ref()), "{yes}"); }
    for no in ["x.gif", "d.txt", "png"] { assert!(!matches(&p, no.as_ref()), "{no}"); }
    assert!(matches(&[], "anything".as_ref()));
}
#[test]
fn listing_sorting_filtering() {
    // dir: sub/ (2 items), .hid (5 bytes), b.png (3 bytes), A.txt (10 bytes)
    let mut m = Model::new(Mode::Open, dir.clone(), vec![Filter { name: "Pictures".into(), patterns: vec!["*.png".into()] }, Filter { name: "All".into(), patterns: vec![] }], 0);
    m.loaded(&dir, list(&dir));
    assert_eq!(names(&m), ["sub", "b.png"]);
    m.set_filter(1); assert_eq!(names(&m), ["sub", "A.txt", "b.png"]);
    m.toggle_hidden(); assert_eq!(names(&m), ["sub", ".hid", "A.txt", "b.png"]);
    m.sort_by(SortKey::Size); assert_eq!(names(&m), ["sub", "b.png", ".hid", "A.txt"]);
    m.set_typed("TX"); assert_eq!(names(&m), ["A.txt"]);
    assert_eq!(size_text(m.visible()[0]), "10 B");
}
#[test]
fn answers_by_mode() {
    let mut m = Model::new(Mode::Open, dir.clone(), vec![], 0); m.loaded(&dir, list(&dir));
    assert_eq!(m.answer(""), None);
    m.select("A.txt".as_ref(), false); assert_eq!(m.answer(""), Some(vec![dir.join("A.txt")]));
    let s = Model::new(Mode::Save, dir.clone(), vec![], 0);
    assert_eq!(s.answer("new.pdf"), Some(vec![dir.join("new.pdf")]));
    assert_eq!(s.answer(""), None); assert_eq!(s.answer("a/b"), None);
    let f = Model::new(Mode::Folder, dir.clone(), vec![], 0);
    assert_eq!(f.answer(""), Some(vec![dir.clone()]));
}
#[test]
fn odd_names_and_unreadable_folders() {
    use std::os::unix::ffi::OsStringExt;
    // a file named b"\xff.png" in the fixture
    let odd = std::ffi::OsString::from_vec(vec![0xff, b'.', b'p', b'n', b'g']);
    let mut m = Model::new(Mode::Open, dir.clone(), vec![], 0); m.loaded(&dir, list(&dir));
    m.select(&odd, false); assert_eq!(m.answer(""), Some(vec![dir.join(&odd)]));
    m.go("/nonexistent/x".into()); m.loaded("/nonexistent/x".as_ref(), list("/nonexistent/x".as_ref()));
    assert!(m.error().unwrap().starts_with("Can't read this folder")); assert!(m.visible().is_empty());
}
#[test]
fn a_late_answer_for_another_folder_is_dropped() {
    let mut m = Model::new(Mode::Open, dir.clone(), vec![], 0);
    m.go(dir.join("sub")); m.loaded(&dir, list(&dir));
    assert!(m.visible().is_empty());
}
#[test]
fn twenty_thousand_files() {
    let entries: Vec<Entry> = (0..20_000).map(|i| Entry { name: format!("f{i}.txt").into(), dir: false, hidden: false, size: i, modified: None }).collect();
    let mut m = Model::new(Mode::Open, "/x".into(), vec![], 0); m.loaded("/x".as_ref(), Ok(entries));
    let t = std::time::Instant::now(); m.set_typed("1999"); assert_eq!(m.visible().len(), 12);   // f1999, f11999, f19990-f19999
    assert!(t.elapsed() < std::time::Duration::from_millis(200));
}
```
```rust
#[test]
fn places_bookmarks_devices_globs_uris() {
    let p = places(home, "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_PICTURES_DIR=\"$HOME/nope\"\n# c\n");   // home has Downloads only
    assert_eq!(p.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Home", "Downloads"]);
    let b = bookmarks("file:///home/m/my%20docs\nfile:///srv/x Work\n");
    assert_eq!(b, [Place { name: "my docs".into(), path: "/home/m/my docs".into() }, Place { name: "Work".into(), path: "/srv/x".into() }]);
    assert_eq!(add_bookmark("file:///a\n", "/b c".as_ref()), "file:///a\nfile:///b%20c\n");
    assert_eq!(add_bookmark("file:///a\n", "/a".as_ref()), "file:///a\n");
    assert_eq!(remove_bookmark("file:///a\nfile:///b x\n", "/b".as_ref()), "file:///a\n");
    let d = devices("36 28 0:31 / /run/media/m/backup rw shared:1 - ext4 /dev/sdb1 rw\n22 1 0:20 / / rw - btrfs /dev/dm-0 rw\n40 28 0:40 / /home/m/nas rw - cifs //nas/x rw\n");
    assert_eq!(d.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["backup", "nas"]);
    let g = "50:image/png:*.png\n50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n50:text/plain:*.txt\n";
    assert_eq!(mime_globs(g, "image/jpeg"), ["*.jpg", "*.jpeg"]);
    assert_eq!(mime_globs(g, "image/*"), ["*.png", "*.jpg", "*.jpeg"]);
    assert_eq!(to_uri("/a b/ü#.txt".as_ref()), "file:///a%20b/%C3%BC%23.txt");
    assert_eq!(from_uri("file:///a%20b/%C3%BC%23.txt"), Some("/a b/ü#.txt".into()));
    assert_eq!(from_uri("http://x/y"), None);
}
```
(Build the fixtures so that every assertion holds as written.)

- [ ] **Step 2: Run** `cargo test -p rustop-common --all-features files` — expected: fails to compile.
- [ ] **Step 3: Implement.** No egui in these three files. A folder's item count comes from a second `read_dir` inside `list` and is `u64::MAX` when that fails.
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Commit** `feat(rustop-common): the file picker's model, places and bookmarks`.

---

### Task 10: The file picker's view, the files dialog and zenity's `--file-selection`

**Files:**
- Create: `rustop-common/src/dialog/files/view.rs`, `dialog/src/app/files.rs`
- Modify: `rustop-common/src/dialog/files/mod.rs`, `dialog/src/app/mod.rs`, `dialog/src/zenity/args.rs`, `build.rs`, `print.rs`

**Interfaces:**
- Consumes: Task 9's `Model`, `places`; `picture::load` (Task 5); `list` drawing ideas from Task 4.
- Produces, in `rustop_common::dialog::files`:
  ```rust
  pub struct Picker { /* the Model, a worker thread for listings and previews, the Name field, the sidebar's data */ }
  pub enum Picked { None, Accept(Vec<std::path::PathBuf>), }
  impl Picker {
      /// `folder`: where to open (None: the folder last used, from `state_dir()/rustop-dialog/last-folder`, else home).
      pub fn new(ctx: &egui::Context, mode: Mode, folder: Option<std::path::PathBuf>, name: Option<String>, filters: Vec<Filter>, filter: usize) -> Picker;
      /// Everything between the title row and the button row. `Accept` on Enter or a double click on a file.
      pub fn show(&mut self, ui: &mut egui::Ui) -> Picked;
      /// The paths if the user pressed the accept button now; None if there is nothing to accept yet,
      /// or if a Save over an existing file still needs its question answered (the question is then shown).
      pub fn accept(&mut self) -> Option<Vec<std::path::PathBuf>>;
      pub fn filter(&self) -> usize;
      pub fn wants_escape(&self) -> bool;          // a typed filter, an open path field or question to close first
      /// Saves the folder shown as the last one used. Call when the dialog is accepted.
      pub fn remember(&self);
  }
  ```
- Produces: `pub fn view(kind: &Kind) -> Option<Box<dyn View>>` in `dialog/src/app/files.rs` for `Kind::Files`; default size 900×560, resizable; the accept button's label is `Files.accept`, else `Open` or `Save`.

The view is the spec's "The file picker" section and sketch, to the letter: toolbar (Back, Up, the path as clickable parts, the filter field), sidebar (Places, Bookmarks, Devices; a section with nothing in it is not drawn), the list with Name, Size and Modified headers that sort, the preview pane only while exactly one picture is selected, the filter dropdown at the bottom left (hidden with no filters), and in Save mode the Name row on top and a New folder button. Keys: typing filters; `/`, `~` or Ctrl+L open the path field (Tab completes with `Model::complete`, Enter goes there, a path to a file selects it); Alt+Left, Alt+Up, Backspace (up, when nothing is typed); Ctrl+H; Ctrl+D adds the folder shown to the bookmarks, a right click on a bookmark offers Remove; Enter and double click go into a folder or accept. Listings and previews run on one worker thread (`bluetooth-panel/src/worker.rs` is the pattern: latest request wins). Rows are laid out with `ScrollArea::show_rows`. Modified dates as `Dec 27 14:02`, or `Dec 27 2024` when older than a year (format with libc `localtime_r`; no chrono in `rustop-common`). New folder: an inline name field in the list; errors shown inline in `cur().error`. Overwrite: a question drawn over the list ("Replace report.pdf?" with Cancel and Replace); nothing is ever written except the new folder and the two state files (`last-folder`, GTK's bookmarks through `write_atomic`).

zenity (catalogue, zenity §6): the mode table; `--filename` (ends in `/`: that folder; with a directory part: its parent and the name; a bare name: the name only); `--file-filter` (`Name | *.a *.b`, or the whole string as name and patterns), repeatable; `--separator` literal; `--extra-button` and `--confirm-overwrite` warn and are ignored; `--cancel-label` is the "not supported" failure; `--ok-label` relabels. Output: absolute paths joined by the separator, `\n`. Cancel and closed both use the Cancel code. Qarma: `--multiple` with `--directory`: the last flag wins.

- [ ] **Step 1: Write the failing tests** in `zenity/mod.rs`:

```rust
#[test]
fn file_selection_modes_and_filters() {
    let f = |a: &[&str]| { let Action::Show(d) = p(a).unwrap().action else { panic!() }; let Kind::Files(f) = d.kind else { panic!() }; f };
    assert_eq!(f(&["--file-selection"]).mode, FilesMode::Open);
    assert_eq!(f(&["--file-selection", "--multiple", "--directory"]).mode, FilesMode::Folders);
    assert_eq!(f(&["--file-selection", "--multiple", "--save"]).mode, FilesMode::OpenMany);
    assert_eq!(f(&["--file-selection", "--save", "--directory"]).mode, FilesMode::Save);
    let x = f(&["--file-selection", "--file-filter=Pictures | *.png *.jpg", "--file-filter=*.txt", "--filename=/tmp/dir/name.txt"]);
    assert_eq!(x.filters, [Filter { name: "Pictures".into(), patterns: vec!["*.png".into(), "*.jpg".into()] }, Filter { name: "*.txt".into(), patterns: vec!["*.txt".into()] }]);
    assert_eq!((x.folder, x.name), (Some("/tmp/dir".into()), Some("name.txt".into())));
    let y = f(&["--file-selection", "--filename=/tmp/dir/"]);
    assert_eq!((y.folder, y.name), (Some("/tmp/dir".into()), None));
    assert_eq!(p(&["--file-selection", "--cancel-label=x"]).unwrap_err().code, 255);
}
#[test]
fn file_selection_output() {
    let a = Answer { how: How::Ok, dont_again: false, value: Value::Files { paths: vec!["/a b".into(), "/c".into()], filter: 0 } };
    assert_eq!(out(&["--file-selection", "--multiple"], a.clone()).0, b"/a b|/c\n");
    assert_eq!(out(&["--file-selection", "--multiple", "--separator=\\n"], a).0, b"/a b\\n/c\n");
}
```
and, in `view.rs`, tests for the pure helpers you split out (the date text; the path's parts for the toolbar: `parts("/home/m/Pictures", "/home/m")` → `["Home", "Pictures"]`, `parts("/usr/share", "/home/m")` → `["/", "usr", "share"]`).

- [ ] **Step 2: Run** — expected: fail to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** tests and clippy for both crates.
- [ ] **Step 5: Check off screen**, in a scratch folder you fill yourself (a few pictures made with ImageMagick's `magick` if present, else copied from `*/docs/screenshots/`, a subfolder, a file with a non-UTF-8 name, a folder of 20 000 empty files, a folder with mode 000): open, save, folder and multiple modes; compare with the spec's sketch; the preview appears for a picture and goes away for a text file; the 20 000-file folder scrolls and filters without lag; the unreadable folder shows its message; saving over an existing file asks first; `--filename` forms; Escape order (filter, then close). Idle CPU about 0 %. `HOME` and `XDG_CONFIG_HOME` must point into the scratch folder for these runs so no bookmark or last-folder file of Matt's is touched.
- [ ] **Step 6: Commit** `feat(dialog): the file picker, and zenity --file-selection`.

---

### Task 11: The kdialog front-end

**Files:**
- Create: `dialog/src/kdialog/mod.rs`, `args.rs`, `build.rs`, `print.rs`, `dontagain.rs`
- Modify: `dialog/src/main.rs`

**Interfaces:**
- Consumes: `Dialog`, `Answer`, `Fail` (`request.rs`), `app::run`, `text::qt_date`, `handover::exec` (also when `app::run` returns `Err`: see Task 8), `notify::send`.
- Produces, in `kdialog/mod.rs`:
  ```rust
  #[derive(Debug, PartialEq)]
  pub enum Action { Show(Box<Dialog>), Print(String), Notify { title: String, body: String, icon: String, timeout_ms: i32 },
                    Progress { text: String, title: String, total: i32 },      // Task 12
                    HandOver, Nothing(i32) }                                    // Nothing: exit with this code, no dialog
  pub struct Invocation { pub action: Action, pub out: print::Out, pub print_winid: bool, pub dont_again: Option<(String, String)> }
  pub fn parse(args: &[String], cwd: &std::path::Path, home: &std::path::Path) -> Result<Invocation, Fail>;
  pub fn main(args: Vec<String>) -> i32;
  ```
- Produces, in `print.rs`: `pub fn output(out: &Out, answer: &Answer) -> (Vec<u8>, i32)`.
- Produces, in `dontagain.rs`:
  ```rust
  /// The stored answer for `entry` in a KDE config text: Some(true) for "true", Some(false) for "false".
  pub fn read(config: &str, entry: &str) -> Option<bool>;
  /// The config text with `entry=value` set in `[Notification Messages]`, everything else kept.
  pub fn write(config: &str, entry: &str, value: bool) -> String;
  pub fn file(name: &str, home: &std::path::Path) -> std::path::PathBuf;   // absolute as given, else ~/.config/<name>
  ```

Rules, all from the catalogue's kdialog part:
- Parser ("Parsing rules"): `--opt value` and `--opt=value`; a value on a flag: `kdialog: Unexpected value after '--X'.\n`, 1; an option takes the next argument verbatim; `--` ends options; unknown: `kdialog: Unknown option 'X'.\n`, 1; missing value: `kdialog: Missing value after '--X'.\n`, 1; with several modes the first in the listed order wins; only the first value belongs to the option, the rest are positionals.
- Modes, buttons, output and exit codes: the "Message boxes" and "Other modes" tables and "Per-mode details". Buttons map to `How` so that the printer's codes are: `Ok` → 0, `No` → 1, `Cancel` → 2 in message boxes and 1 elsewhere, `Closed` → 2 in message boxes and 1 elsewhere. `--warningcontinuecancel`: Continue is `How::Ok`, its Cancel button is `How::No`. Labels: `--yes-label`, `--no-label`, `--cancel-label`, `--continue-label`, `--ok-label`, each only where the modifier table says; `&` mnemonic marks removed. Icons: question, warning, error, information as the tables say.
- `details`: used when there is exactly one positional.
- Text ("Text handling"): `\n` and `\\` only, other backslashes kept; applied to what that section lists. Rich text is detected: text that `markup::parse` accepts and that contains a tag is markup.
- Lists: `--menu` (`Select::One`, shows items, answers tags, `--default` matches the item text), `--checklist` and `--radiolist` (`on` exactly; state column), `--combobox` (an `Entry` with choices, not free). Checklist output: `"a" "c d" \n` (quotes, trailing space) or one per line with `--separate-output`; nothing at all when nothing is chosen. The "prints `\n` on cancel" entries of the table are copied.
- Syntax errors: the five exact `Syntax: …` lines, 255. No mode: usage on stdout, 0. `--version`, `-v`: `kdialog 26.12.0\n`.
- `--textbox FILE [W H]` (`-` is stdin, read before the window opens; a missing file: no dialog, exit 0, as the original), `--textinputbox`, `--imgbox`, `--imginputbox`, `--inputbox`, `--password`, `--newpassword` (verify), `--slider` (`Scale`, starts at min), `--calendar` (`--dateformat`, default `ddd MMM d yyyy`; `--default` parsed with it; today otherwise), `--getcolor` (`--default`, `--format` per its rules including `Invalid format pattern\n` on stdout with exit 0; default `#rrggbb`).
- Files (section 6): `--getopenfilename`, `--getopenurl`, `--getsavefilename`, `--getsaveurl`, `--getexistingdirectory`. Start folder: absolute paths as they are; `~` and relative paths resolved against home and `cwd` (the original's web-address reading is the bug); `:label` and an absent one: no start folder. A path that is not an existing folder: its parent, with the last part as the name. Filter: with `*`, lines split at `|` and newlines; a part without `*` right after a part with patterns is that filter's name (`*.cpp *.cc|C++ files|*.h|Headers` → two filters); Qt's `Name (*.a *.b)` form is read too; without `*`: MIME types through `places::mime_globs` and `/usr/share/mime/globs2`. Output: `path\n`; `--multiple`: paths joined by spaces with a trailing space, `\n`; `--multiple --separate-output`: one per line; the `url` modes print `places::to_uri` with spaces left raw (replace `%20` back: the original leaves spaces).
- `--passivepopup T [seconds]`: `Action::Notify` (missing, 0 or non-numeric seconds: 10000 ms; negative: -1); `main` sends it and exits 0, or exits 1 with the error on stderr when no notification server answers.
- `--geticon`: `Action::HandOver`; `main` execs the real `kdialog`, else `kdialog: --geticon is not built into rustop-dialog and no other kdialog is installed.\n`, 1.
- `--dontagain file:entry` (section 5), message boxes only: read first; the short-circuit table gives `Action::Nothing(code)`; otherwise the dialog gets the checkbox, and `main` writes with `write_atomic` after the answer, by the "What gets saved" rules.
- `--title` (empty or absent: `KDialog`), `--geometry` (`WxH` used, offsets ignored), `--icon` (accepted; the notification's icon), `--attach`, `--embed`, `--desktopfile` (accepted, nothing), `--print-winid` (`main` prints `winId: 0\n` before showing).

- [ ] **Step 1: Write the failing tests** in `kdialog/mod.rs` (`p(args)` parses with cwd `/work` and home `/home/u`; `code(args, how)` and `out(args, answer)` run `output`):

```rust
#[test]
fn message_box_exit_codes() {
    assert_eq!((code(&["--yesno", "q"], How::Ok), code(&["--yesno", "q"], How::No), code(&["--yesno", "q"], How::Closed)), (0, 1, 2));
    assert_eq!(code(&["--yesnocancel", "q"], How::Cancel), 2);
    assert_eq!(code(&["--msgbox", "m"], How::Closed), 2);
    let Action::Show(d) = p(&["--warningcontinuecancel", "w", "--continue-label", "&Go"]).unwrap().action else { panic!() };
    assert_eq!(d.buttons, [Button { label: "Go".into(), how: How::Ok }, Button { label: "Cancel".into(), how: How::No }]);
    assert_eq!(d.title, "KDialog");
    assert_eq!(code(&["--inputbox", "t"], How::Closed), 1);
}
#[test]
fn errors() {
    assert_eq!(p(&["--bogus"]).unwrap_err(), Fail { stderr: "kdialog: Unknown option 'bogus'.\n".into(), code: 1 });
    assert_eq!(p(&["--yesno"]).unwrap_err(), Fail { stderr: "kdialog: Missing value after '--yesno'.\n".into(), code: 1 });
    assert_eq!(p(&["--multiple=x", "--getopenfilename"]).unwrap_err().stderr, "kdialog: Unexpected value after '--multiple'.\n");
    assert_eq!(p(&["--menu", "t", "tag"]).unwrap_err(), Fail { stderr: "Syntax: --menu text tag item [tag item] ...\n".into(), code: 255 });
    assert_eq!(p(&["--slider", "t", "1", "2"]).unwrap_err().code, 255);
    assert!(matches!(p(&[]).unwrap().action, Action::Print(_)));
    assert!(matches!(p(&["--version"]).unwrap().action, Action::Print(v) if v == "kdialog 26.12.0\n"));
}
#[test]
fn list_outputs() {
    let rows = |r: &[&[&str]]| Answer { how: How::Ok, dont_again: false, value: Value::Rows(r.iter().map(|x| x.iter().map(|c| c.to_string()).collect()).collect()) };
    let cl = ["--checklist", "t", "a", "A", "on", "c d", "C", "off"];
    assert_eq!(out(&cl, rows(&[&["on", "a", "A"], &["off", "c d", "C"]])), (b"\"a\" \"c d\" \n".to_vec(), 0));
    assert_eq!(out(&[&cl[..], &["--separate-output"]].concat(), rows(&[&["on", "a", "A"]])), (b"a\n".to_vec(), 0));
    assert_eq!(out(&cl, rows(&[])), (vec![], 0));
    assert_eq!(out(&["--menu", "t", "k1", "One", "k2", "Two"], rows(&[&["k2", "Two"]])).0, b"k2\n");
    assert_eq!(out(&["--radiolist", "t", "a", "A", "off"], Answer { how: How::Cancel, value: Value::None, dont_again: false }), (b"\n".to_vec(), 1));
    assert_eq!(out(&["--menu", "t", "a", "A"], Answer { how: How::Cancel, value: Value::None, dont_again: false }), (vec![], 1));
}
#[test]
fn text_and_details() {
    let Action::Show(d) = p(&["--error", r"a\nb\tc\\", "more"]).unwrap().action else { panic!() };
    assert!(matches!(&d.kind, Kind::Message { text, details: Some(x), icon: Icon::Error, .. } if text.s == "a\nb\\tc\\" && x == "more"));
    let Action::Show(d) = p(&["--msgbox", "<b>x</b>"]).unwrap().action else { panic!() };
    assert!(matches!(&d.kind, Kind::Message { text, .. } if text.markup));
    let Action::Show(d) = p(&["--msgbox", "1 < 2"]).unwrap().action else { panic!() };
    assert!(matches!(&d.kind, Kind::Message { text, .. } if !text.markup));
}
#[test]
fn file_dialogs() {
    let f = |a: &[&str]| { let Action::Show(d) = p(a).unwrap().action else { panic!() }; let Kind::Files(f) = d.kind else { panic!() }; f };
    // `p` uses a temp folder as home here, holding `Documents/`; `home` is its path.
    assert_eq!(f(&["--getopenfilename", "~/Documents"]).folder, Some(home.join("Documents")));
    let n = f(&["--getsavefilename", "~/Documents/new.txt"]);
    assert_eq!((n.folder, n.name), (Some(home.join("Documents")), Some("new.txt".into())));
    assert_eq!(f(&["--getsavefilename", ":label"]).folder, None);
    assert_eq!(f(&["--getopenfilename", "/", "*.cpp *.cc|C++ files|*.h|Headers"]).filters,
               [Filter { name: "C++ files".into(), patterns: vec!["*.cpp".into(), "*.cc".into()] }, Filter { name: "Headers".into(), patterns: vec!["*.h".into()] }]);
    assert_eq!(f(&["--getopenfilename", "/", "Images (*.png *.jpg)"]).filters[0].patterns, ["*.png", "*.jpg"]);
    assert_eq!(f(&["--getexistingdirectory"]).mode, FilesMode::Folder);
    let a = Answer { how: How::Ok, dont_again: false, value: Value::Files { paths: vec!["/a b".into(), "/c#".into()], filter: 0 } };
    assert_eq!(out(&["--getopenfilename", "--multiple"], a.clone()).0, b"/a b /c# \n");
    assert_eq!(out(&["--getopenfilename", "--multiple", "--separate-output"], a.clone()).0, b"/a b\n/c#\n");
    assert_eq!(out(&["--getopenurl", "--multiple", "--separate-output"], a).0, b"file:///a b\nfile:///c%23\n");
}
#[test]
fn colour_formats_and_calendar() {
    let c = Answer { how: How::Ok, dont_again: false, value: Value::Color([255, 128, 0, 255]) };
    assert_eq!(out(&["--getcolor"], c.clone()).0, b"#ff8000\n");
    assert_eq!(out(&["--getcolor", "--format", "%d,%d,%d"], c.clone()).0, b"255,128,0\n");
    assert_eq!(out(&["--getcolor", "--format", "%f %f %f"], c.clone()).0, b"1.000000 0.501961 0.000000\n");
    assert_eq!(out(&["--getcolor", "--format", "%d"], c), (b"Invalid format pattern\n".to_vec(), 0));
    let d = Answer { how: How::Ok, dont_again: false, value: Value::Date { year: 2026, month: 12, day: 28 } };
    assert_eq!(out(&["--calendar", "t"], d).0, b"Mon Dec 28 2026\n");
}
#[test]
fn dont_again_file() {
    let cfg = "[Other]\nk=v\n\n[Notification Messages]\nasked=true\nno=false\n";
    assert_eq!((dontagain::read(cfg, "asked"), dontagain::read(cfg, "no"), dontagain::read(cfg, "x")), (Some(true), Some(false), None));
    assert_eq!(dontagain::write(cfg, "x", false), "[Other]\nk=v\n\n[Notification Messages]\nasked=true\nno=false\nx=false\n");
    assert_eq!(dontagain::write("", "x", true), "[Notification Messages]\nx=true\n");
    // The short-circuit table:
    assert!(matches!(p_with_config(&["--yesno", "q", "--dontagain", "f:asked"], cfg).action, Action::Nothing(0)));
    assert!(matches!(p_with_config(&["--yesno", "q", "--dontagain", "f:no"], cfg).action, Action::Nothing(1)));
    assert!(matches!(p_with_config(&["--warningcontinuecancel", "q", "--dontagain", "f:no"], cfg).action, Action::Nothing(0)));
    assert!(matches!(p_with_config(&["--warningcontinuecancel", "q", "--dontagain", "f:asked"], cfg).action, Action::Show(_)));
    assert!(matches!(p_with_config(&["--yesno", "q", "--dontagain", "nocolon"], cfg).action, Action::Show(_)));
}
```
(`p_with_config` is a test helper: parse takes the config text through a reader function so tests need no file. Shape it as you see fit; the cases are the requirement.) Add a row for every other mode in the "Other modes" table.

- [ ] **Step 2: Run** — expected: fail to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Check off screen**: `../target/release/rustop-dialog kdialog --yesnocancel 'Save changes?'` then Escape → exit 2; `RUSTOP_DIALOG_BIN=../target/release/rustop-dialog ../dialog/scripts/kdialog --checklist Pick a A on b B off` and click OK → `"a" `; `--getopenfilename "$SCRATCH/files" '*.png|Pictures'`; `--dontagain` with a scratch `HOME`: tick the box, answer Yes, run again → no window, exit 0.
- [ ] **Step 6: Commit** `feat(dialog): the kdialog front-end`.

---

### Task 12: kdialog's progress bar over D-Bus

**Files:**
- Create: `dialog/src/kdialog/progress.rs`
- Modify: `dialog/src/kdialog/mod.rs`, `dialog/src/main.rs`

**Interfaces:**
- Consumes: `Action::Progress`, `Hooks.feed`, `Feeder`, `Update`.
- Produces: `pub fn start(text: &str, title: &str, total: i32) -> i32` (the parent: spawns the helper, waits, prints, returns the exit code) and `pub fn helper(args: &[String]) -> i32` (the detached copy), reached as `rustop-dialog kdialog-progress <title> <total> <text>` from `main.rs`.

Rules (catalogue, kdialog §4): the parent starts the helper with `setsid`-like detachment (`process_group(0)`, stdin, stdout and stderr on `/dev/null`), waits up to 5 s for the name `org.kde.kdialog-<helper pid>` to have an owner, prints `org.kde.kdialog-<pid> /ProgressDialog\n` and exits 0; failure: the reason on stderr, 1. The helper shows a `Kind::Progress` dialog with no buttons (`closable: true`) and serves, at `/ProgressDialog`, the interface `org.kde.kdialog.ProgressDialog`: properties `value` (i, read/write, starts at -1, a value above `maximum` is ignored), `maximum` (i, read/write, `total`), `autoClose` (b, read/write, stored, no effect); methods `setLabelText(s)`, `showCancelButton(b)` (adds or removes a `Cancel` button: `Update::Buttons`), `wasCancelled() → b`, `close()`. zbus provides `org.freedesktop.DBus.Properties` and `Introspectable`. The bar shows `value / maximum`. The helper exits when the window is closed, Cancel is pressed or `close` is called. After Cancel it keeps the name for 2 s answering `wasCancelled` with true, then exits (spec: scripts that test for `true` and scripts that test for "not false" both work; the original exits at once). The initial text is unescaped once.

- [ ] **Step 1: Write the failing test** in `progress.rs` (state only):

```rust
#[test]
fn value_rules() {
    let mut s = State::new(6);
    assert_eq!((s.value, s.maximum), (-1, 6));
    assert_eq!(s.set_value(3), Some(Update::Percent(50.0)));
    assert_eq!(s.set_value(9), None); assert_eq!(s.value, 3);
    assert_eq!(s.set_maximum(12), Some(Update::Percent(25.0)));
    assert_eq!(State::new(0).set_value(0), Some(Update::Percent(0.0)));    // no division by zero
}
```

- [ ] **Step 2: Run** — expected: fails to compile.
- [ ] **Step 3: Implement.** The zbus connection lives on the feeder thread (`Hooks.feed`), which owns the `State` and turns calls into `Update`s.
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Check off screen, on a private bus** (never the live one):

```sh
. $SCRATCH/offscreen.sh
dbus-run-session -- sh -c 'ref=$(../target/release/rustop-dialog kdialog --progressbar "Copying" 4); echo "ref: $ref"; set -- $ref
  busctl --user set-property $1 $2 org.kde.kdialog.ProgressDialog value i 2; busctl --user get-property $1 $2 org.kde.kdialog.ProgressDialog value
  busctl --user call $1 $2 org.kde.kdialog.ProgressDialog setLabelText s "Half way"; sleep 1; grim '"$SCRATCH"'/t12.png
  busctl --user call $1 $2 org.kde.kdialog.ProgressDialog wasCancelled; busctl --user call $1 $2 org.kde.kdialog.ProgressDialog close; sleep 0.5; busctl --user status $1 2>&1 | head -1'
```

Expected: `ref: org.kde.kdialog-<pid> /ProgressDialog` within about 200 ms; `i 2`; the screenshot shows "Half way" and a half-full bar; `b false`; after `close` the name is gone. `$(…)` must not hang (the helper's streams are closed).
- [ ] **Step 6: Commit** `feat(dialog): kdialog's progress bar service`.

---

### Task 13: The app chooser's rows and the request mode's hardening

**Files:**
- Modify: `dialog/src/app/list.rs`, `rustop-common/src/dialog/list.rs`, `dialog/src/main.rs`

**Interfaces:**
- Consumes: `List.pictures` (Task 4), `picture::load` (Task 5), `rustop_common::icons`.
- Produces: with `image_column`, the list draws the picture named in that column (22 px, loaded on a worker thread through `picture::load`, cached by path; a path that fails to load draws nothing) in front of the next column, and does not show the path as text. This serves zenity's `--imagelist` and the portal's app chooser.
- Produces: `rustop-dialog request` ends with exit 1 and a one-line reason on stderr, never a panic, for: empty stdin, JSON that is not a `Dialog`, input over 16 MiB. A SIGTERM closes the window and exits 143 without writing an answer.

- [ ] **Step 1: Write the failing test** in `main.rs`:

```rust
#[test]
fn bad_requests_are_refused() {
    assert!(read_request(&b""[..]).is_err());
    assert!(read_request(&b"{\"title\": 3}"[..]).is_err());
    assert!(read_request(std::io::repeat(b' ').take(17 << 20)).is_err());
    assert!(read_request(&br#"{"title":"x"}"#[..]).is_ok());
}
```

- [ ] **Step 2: Run** — expected: fails to compile (`read_request` not defined).
- [ ] **Step 3: Implement** `fn read_request(input: impl std::io::Read) -> Result<Dialog, String>`, the SIGTERM handling (a `libc::signal` handler that sets an atomic the app checks each frame, with `request_repaint_after(250 ms)` only while a dialog is shown in request mode, or better a self-pipe watched by a thread that sends `Update::Close(How::Closed)` and marks the answer as not to be written), and the picture column.
- [ ] **Step 4: Run** tests and clippy for both crates.
- [ ] **Step 5: Check off screen**: `zenity --list --imagelist --column=I --column=Name <a png> One <an svg> Two`; `kill -TERM` of a `request` dialog ends it with 143.
- [ ] **Step 6: Commit** `feat(dialog): pictures in list rows, and a request mode that refuses bad input`.

---

### Task 14: The portal service

**Files:**
- Create: `dialog/src/portal/mod.rs`, `uri.rs` (re-exports `places::{to_uri, from_uri}` and the byte-array form), `files.rs`, `access.rs`, `apps.rs`, `dialog/assets/rustop-dialog.portal`, `dialog/assets/org.freedesktop.impl.portal.desktop.rustop_dialog.service`
- Modify: `dialog/src/main.rs`

**Interfaces:**
- Consumes: `Dialog`, `Answer` as JSON through `rustop-dialog request`; `places::{mime_globs, to_uri, from_uri}`; `rustop_common::icons::{app_dirs, find_desktop, icon_name, find_app_icon, icon_roots}`.
- Produces: `pub fn main() -> i32` in `portal/mod.rs`: owns `org.freedesktop.impl.portal.desktop.rustop_dialog` on the session bus (exit 1 with the reason if the name is taken), serves `/org/freedesktop/portal/desktop`, runs until killed.
- Produces pure functions, tested:
  ```rust
  // files.rs
  pub fn open_request(title: &str, options: &Options, globs2: &str) -> Dialog;       // OpenFile
  pub fn save_request(title: &str, options: &Options, globs2: &str) -> Dialog;       // SaveFile
  pub fn save_files_request(title: &str, options: &Options) -> Dialog;               // SaveFiles: a folder
  /// (response, results): 0 with `uris` (and `current_filter` when filters were given), 1 cancelled, 2 other.
  pub fn files_reply(answer: &Answer, options: &Options, save_files: bool) -> (u32, Results);
  // access.rs
  pub fn access_request(title: &str, subtitle: &str, body: &str, options: &Options) -> Dialog;
  // apps.rs
  pub fn apps_request(choices: &[String], options: &Options, desktop: &dyn Fn(&str) -> Option<(String, Option<std::path::PathBuf>)>) -> Dialog;
  pub fn apps_reply(answer: &Answer) -> (u32, Results);                              // `choice`: the desktop id
  ```
  where `Options` and `Results` are `HashMap<String, zbus::zvariant::OwnedValue>`.

Rules:
- Interface signatures exactly as `/usr/share/dbus-1/interfaces/org.freedesktop.impl.portal.{FileChooser,Access,AppChooser,Request}.xml`.
- Each call: build the `Dialog`, start `std::env::current_exe() request` with the JSON on its stdin, export an `org.freedesktop.impl.portal.Request` object at the call's `handle` whose `Close` kills the child, wait for the child without blocking the connection (a thread per call and a channel the async method awaits), remove the request object, reply. A child that fails or prints no answer: response 2.
- **FileChooser** options: `accept_label` (a `_` mnemonic mark removed), `multiple`, `directory`, `filters` (`a(sa(us))`: kind 0 a glob, kind 1 a MIME type through `mime_globs`), `current_filter`, `current_name`, `current_folder` and `current_file` (byte arrays, NUL-terminated), `files` (SaveFiles: the names, shown in the text). `choices` are ignored and no `choices` are returned. Results: `uris` (`as`), and `current_filter` as the chosen `(sa(us))` in the caller's own form. SaveFiles: the chosen folder joined with each of `files`, as URIs. Title: the caller's, else "Open", "Save As", "Select Folder".
- **Access**: a `Kind::Message` with `Icon::Question` (or `Named(icon)`), title `title`, text `subtitle` then a blank line then `body`, buttons `deny_label` (default "Deny", `How::Cancel`) and `grant_label` (default "Allow", `How::Ok`), default Deny. Response 0 on Allow, else 1. `choices` ignored.
- **AppChooser**: a `Kind::List` (`Select::One`, `image_column`, header hidden) with a row per choice: icon path, the application's name from its desktop file (the id itself when none is found), and the id in a hidden column; `last_choice` preselected; text "Open <filename or content type> with:" from the `filename`, `uri` or `content_type` options, else "Open with:". `UpdateChoices` is accepted and ignored (the list is not changed while open). Result: `choice`.
- `rustop-dialog.portal`:
  ```
  [portal]
  DBusName=org.freedesktop.impl.portal.desktop.rustop_dialog
  Interfaces=org.freedesktop.impl.portal.FileChooser;org.freedesktop.impl.portal.Access;org.freedesktop.impl.portal.AppChooser
  ```
  The service file names `Exec=/home/matt/.local/bin/rustop-dialog portal` (as `notifications/assets/org.freedesktop.Notifications.service` names its path).

- [ ] **Step 1: Write the failing tests** (`files.rs`; helper `opts(&[("multiple", Value::from(true)), …])`):

```rust
#[test]
fn open_file_request() {
    let g = "50:image/png:*.png\n";
    let filters = Value::from(vec![("Pictures".to_string(), vec![(0u32, "*.jpg".to_string()), (1u32, "image/png".to_string())])]);
    let d = open_request("Pick", &opts(&[("multiple", true.into()), ("accept_label", "_Send".into()), ("filters", filters),
        ("current_folder", Value::from(b"/tmp/x\0".to_vec()))]), g);
    assert_eq!(d.title, "Pick");
    assert_eq!(d.buttons.last().unwrap(), &Button { label: "Send".into(), how: How::Ok });
    let Kind::Files(f) = &d.kind else { panic!() };
    assert_eq!((f.mode.clone(), f.folder.clone()), (FilesMode::OpenMany, Some("/tmp/x".into())));
    assert_eq!(f.filters, [Filter { name: "Pictures".into(), patterns: vec!["*.jpg".into(), "*.png".into()] }]);
    assert_eq!(open_request("", &opts(&[("directory", true.into())]), g).title, "Select Folder");
}
#[test]
fn replies() {
    let o = opts(&[]);
    let ok = Answer { how: How::Ok, dont_again: false, value: Value::Files { paths: vec!["/a b".into()], filter: 0 } };
    let (code, r) = files_reply(&ok, &o, false);
    assert_eq!(code, 0);
    assert_eq!(<Vec<String>>::try_from(r["uris"].clone()).unwrap(), ["file:///a%20b"]);
    assert_eq!(files_reply(&Answer { how: How::Cancel, ..ok.clone() }, &o, false).0, 1);
    assert_eq!(files_reply(&Answer { how: How::Closed, ..ok.clone() }, &o, false).0, 1);
    // SaveFiles: the folder joined with each name
    let s = opts(&[("files", Value::from(vec![b"one.txt\0".to_vec(), b"two.txt\0".to_vec()]))]);
    let folder = Answer { value: Value::Files { paths: vec!["/dst".into()], filter: 0 }, ..ok };
    assert_eq!(<Vec<String>>::try_from(files_reply(&folder, &s, true).1["uris"].clone()).unwrap(), ["file:///dst/one.txt", "file:///dst/two.txt"]);
}
```
and in `access.rs` and `apps.rs` one test each for the rules above (buttons and default; rows, the hidden id column, the preselected `last_choice`, and `apps_reply` giving the id).

- [ ] **Step 2: Run** — expected: fail to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** tests and clippy.
- [ ] **Step 5: Check off screen on a private bus**, calling the backend directly:

```sh
. $SCRATCH/offscreen.sh
dbus-run-session -- sh -c '../target/release/rustop-dialog portal & sleep 0.5
  busctl --user call org.freedesktop.impl.portal.desktop.rustop_dialog /org/freedesktop/portal/desktop org.freedesktop.impl.portal.Access AccessDialog osssssa{sv} /org/freedesktop/portal/desktop/request/t/1 app "" "Use the microphone?" "Recorder wants it" "You can change this later." 0 &
  sleep 1; grim '"$SCRATCH"'/t14.png; (cd '"$PWD"' && scripts/headless key 28); wait %2; kill %1'
```

Expected: the screenshot shows the classic alert with Deny and Allow; Enter (key 28) presses the default, Deny, and the call prints `u 1 …`. Then `OpenFile` with a filter and `current_folder` set to a scratch folder: pick a file with a click and Enter, the reply is `u 0` with its `file://` URI. Then `Close` on a request's handle while its dialog is open: the window goes away and the call returns `2`. The idle service uses 0 % CPU and holds no window.
- [ ] **Step 6: Commit** `feat(dialog): the portal backend for file chooser, permission prompt and app chooser`.

---

### Task 15: PATH and the portal switch for what rustop starts

**Files:**
- Create: `rustop-common/src/launch.rs`
- Modify: `rustop-common/src/lib.rs` (`pub mod launch; pub use launch::launch_env;`), `woodhouse/src/actions.rs` (in `spawn`), `statusbar/src/actions.rs` (in `spawn_detached`) and wherever else the bar starts a program (find every `Command::new` in `statusbar/src/` and `woodhouse/src/` that starts a user-facing program, not a tool whose output is read)

**Interfaces:**
- Produces, in `rustop_common`:
  ```rust
  /// `~/.local/bin/rustop` first in `path` (once, and only if that folder exists).
  pub fn shim_path(path: &std::ffi::OsStr, home: &std::path::Path) -> std::ffi::OsString;
  /// For a program rustop starts on the user's behalf: PATH with the shims first, and GTK_USE_PORTAL=1.
  /// `path` is the PATH the caller would have given it.
  pub fn launch_env(cmd: &mut std::process::Command, path: &std::ffi::OsStr, home: &std::path::Path);
  ```

Rules: woodhouse keeps its own `path_dirs` and passes its result through `launch_env`; the bar passes its own `PATH`. Tools rustop runs for itself (`swaymsg`, `fastfetch`, `nmcli`, …) are not touched.

- [ ] **Step 1: Write the failing tests** in `launch.rs` (temp home with and without `.local/bin/rustop`):

```rust
#[test]
fn shims_first_once_and_only_if_there() {
    assert_eq!(shim_path("/usr/bin:/bin".as_ref(), &with), format!("{}/.local/bin/rustop:/usr/bin:/bin", with.display()).as_str());
    let already = format!("/usr/bin:{}/.local/bin/rustop", with.display());
    assert_eq!(shim_path(already.as_ref(), &with), format!("{}/.local/bin/rustop:/usr/bin", with.display()).as_str());
    assert_eq!(shim_path("/usr/bin".as_ref(), &without), "/usr/bin");
    assert_eq!(shim_path("".as_ref(), &with), format!("{}/.local/bin/rustop", with.display()).as_str());
}
#[test]
fn launch_env_sets_both() {
    let mut c = std::process::Command::new("true");
    launch_env(&mut c, "/usr/bin".as_ref(), &with);
    let env: Vec<_> = c.get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect();
    assert!(env.contains(&("GTK_USE_PORTAL".into(), Some("1".into()))));
    assert!(env.iter().any(|(k, v)| k == "PATH" && v.as_ref().unwrap().to_string_lossy().starts_with(&format!("{}/.local/bin/rustop:", with.display()))));
}
```

- [ ] **Step 2: Run** `cargo test -p rustop-common --all-features launch` — expected: fails to compile.
- [ ] **Step 3: Implement**, and use it in woodhouse and the bar. Extend woodhouse's and the bar's own tests where they assert a spawned command's environment.
- [ ] **Step 4: Run** `make test` at the worktree root (a change to `rustop-common` reaches every program) and clippy for the three crates.
- [ ] **Step 5: Commit** `feat: programs started from the bar and the launcher find rustop's dialog shims`.

---

### Task 16: Comparison with the real programs, the manual, and the hand-off list

**Files:**
- Create: `dialog/tests/real.rs`, `dialog/README.md`
- Modify: root `README.md` (contents, products table, "To run, per product" row, the sway rule in "Sway setup", the portal steps beside themed's in "Install", a manual section `## rustop-dialog`, "Development" list of shared code), `themed/portal/sway-portals.conf` (the three lines of the spec, with a comment), `rustop-skill/SKILL.md` (the `rustop-common` table: `dialog::…` (feature `dialogs`) and `launch_env`)

**Interfaces:**
- Consumes: everything.

- [ ] **Step 1: Write `dialog/tests/real.rs`**, every test `#[ignore]`, each refusing to run unless `SWAYSOCK` is under `STATUSBAR_HEADLESS_DIR` and `DBUS_SESSION_BUS_ADDRESS` is not the live bus (so: run as `. $SCRATCH/offscreen.sh; cd ..; dbus-run-session -- cargo test -p rustop-dialog --test real -- --ignored --test-threads=1`). For each case run `/usr/bin/zenity <args>` and `target/release/rustop-dialog zenity <args>` and assert the same stdout bytes and exit code:
  - no window: `--version` is not compared; `[]`, `--bogus`, `--info --entry`, `--info --day=3`, `--info --width=08`, `--list a`, `--progress --auto-close --percentage=100` (stdout and exit code; stderr compared too, except for the cases this plan deliberately changes: the scale and list sanity errors' exit codes);
  - with `--timeout=1`: `--info`, `--entry --entry-text=hi`, `--scale --value=7`, `--calendar --day=3 --month=2 --year=2024`, `--calendar --day=3 --month=2 --year=2024 --date-format=%Y-%m-%d`, `--list --column=A --column=B a b c d`, `--list --column=A --column=B --print-column=2,1 a b`, `--forms --add-entry=E --add-calendar=D --forms-date-format=%Y`, `--password`, `--text-info --editable` with `x` on stdin;
  - the same for `/usr/bin/kdialog` and `rustop-dialog kdialog` where no window opens: `[]` (exit code only), `--bogus`, `--yesno`, `--menu t tag`, `--slider t 1 2`, `--multiple=x --getopenfilename`.
  A difference this plan does not name is a finding: stop and report it, do not adjust either side to pass.
- [ ] **Step 2: Run it** as above. Expected: all pass. Report every difference found, with both outputs.
- [ ] **Step 3: Write the documentation.** `dialog/README.md`: what it is, the three names and the portal, what is handed over, the known limits (spec "Non-goals" and "Not verified"), how to test it. Root `README.md` as listed, including these steps for the reader to run:

  ```sh
  make install-dialog
  install -Dm644 dialog/assets/rustop-dialog.portal ~/.local/share/xdg-desktop-portal/portals/rustop-dialog.portal
  install -Dm644 dialog/assets/org.freedesktop.impl.portal.desktop.rustop_dialog.service ~/.local/share/dbus-1/services/org.freedesktop.impl.portal.desktop.rustop_dialog.service
  # add the three lines to ~/.config/xdg-desktop-portal/sway-portals.conf, then:
  systemctl --user restart xdg-desktop-portal
  ```
  and the sway rule `for_window [app_id="me.olenik.rustop-dialog"] floating enable, move position center`.
- [ ] **Step 4: Run** `make test` and `make build` at the worktree root, and `cargo clippy --workspace --all-targets` — expected: pass, no warnings. Stop the off-screen sway (`. $SCRATCH/offscreen.sh; scripts/headless stop`).
- [ ] **Step 5: Commit** `docs(dialog): the manual, the install steps and comparisons with zenity and kdialog`.
