# SDD ledger — plan: dialog/docs/superpowers/plans/2026-12-28-rustop-dialog.md

Worktree /home/matt/widgets/rustop/.worktrees/dialog, branch `dialog`, base b2d6753 (main). Docs commit 6a5c7bc.
Spec: dialog/docs/superpowers/specs/2026-12-28-rustop-dialog-design.md. Catalogue: dialog/docs/superpowers/research/2026-12-28-cli-contracts.md.
Matt: build all of it autonomously, subagent-driven, assumptions allowed. No push, no merge, no install without him (install/wiring is the controller's last step, after the final review).
Baseline: `make test` at the worktree root passed before Task 1.
Models: implementers sonnet (parsers, pure code) or opus (egui views, portal); task reviewers sonnet; final review fable.

## Pre-flight scan

| Tasks | Produces / consumes | Found |
|---|---|---|
| 1 → 2,3 | `markup`, `frame`, `close_button` / app window and message view | agree. `frame::Icon` and `request::Icon` are two enums; Task 3 maps |
| 2 → 3,4,5,10 | `View`, `Event`, `Hooks`, `Feeder` / every view | agree after the plan fix (dont_again, wants_escape, Feeder::for_test in Task 2) |
| 2 → 4 | `request::Select` / `list::Select` | two enums on purpose (common has no serde); Task 4's view maps |
| 2 → 9,10 | `request::{Files, Filter, FilesMode}` / `files::{Mode, Filter}` | two sets on purpose; Task 10's view maps |
| 4 → 13 | `List::pictures` flag / drawing of the picture column | Task 4 declares the builder, Task 13 draws. Ruling below |
| 5 → 7,12 | `Update::{Percent,Label,Pulsate,Buttons,Done,Close}` / stdin feed, D-Bus service | agree; `Buttons` handled in app/mod.rs (Task 5 modifies it) |
| 6 → 7,8,10 | args table, `Invocation`, `Out`, `Stdin`, `Action` / more modes | agree; `Stdin` enum created in Task 6, readers in Task 7 |
| 6 → 11 | `Fail` in request.rs, `text::qt_date` / kdialog | agree |
| 8 → 11 | `handover::exec` / kdialog `--geticon` and no-window fallback | agree |
| 9 → 10,11,14 | `Model`, `places::{mime_globs,to_uri,from_uri}` / view, kdialog filters and URLs, portal | agree |
| 13 → 14 | picture column, `read_request` / app chooser, request children | agree |
| 15 | `launch_env` / woodhouse, statusbar | touches two other programs: `make test` at root required (in the task) |

Per task, own text against itself: 1 ok. 2 ok. 3 ok (test constructors define the view structs' fields). 4 ok. 5 ok. 6 ok (table rows checked against the rules: `--scale` range error 255, env atoi). 7 ok. 8 ok. 9 ok (fixture sizes fixed in the plan). 10 ok. 11 ok (bad `--slider=x` line removed, temp home for `~`). 12 ok. 13: SIGTERM handling is more than the spec needs. 14 ok. 15 ok. 16 ok.

Ruling: Task 4 only stores the `pictures` flag and keeps column 0 as text; Task 13 draws — the plan splits it so — nothing if wrong.
Ruling: Task 13 drops the SIGTERM handler and exit 143; the default signal action already ends a dialog and the portal's `Close` kills the child — YAGNI, a handler adds a wake-up timer or a pipe for no visible gain — if wrong, a killed child leaves no trace to tell apart from a crash (the portal answers 2 either way).

## Tasks
base=6a5c7bc935527acd039a7460d12209d18b01ad59
Ruling: commit trailers name the model that wrote the commit (the subagent's own attribution rule), not Fable — accurate attribution — nothing if wrong.
Task 1: complete (commits 6a5c7bc..975d3c8, review clean)
Task 1: cannot-verify: on-screen painting of icons, title row, button row, label, link click — covered by Task 2 step 5 and Task 3 step 5 (carried into those dispatches).
Task 1: minor (deferred): markup.rs paragraph break can give two blank lines (`<p>a</p>\nmore`)
Task 1: minor (deferred): markup.rs `<br>` right after `</p>` loses its blank line
Task 1: minor (deferred): markup.rs `scale` unbounded under nested `<big>`; clamp to 0.5..=4.0 (untrusted input)
Task 1: minor (deferred): markup.rs link click opens any URL with no hover text showing the destination
Task 1: minor (deferred): frame.rs default button's `Button::stroke` replaces hover/focus outline; check on screen
Task 1: minor (deferred): frame.rs `title_row`/`button_row` untested (reversed iteration index, disabled clicks)
Task 1: note: `use image as _;` in rustop-common/src/dialog/mod.rs silences the unused-dependency warning; remove in Task 5
Task 2: fix round 1/5 (1 addressed, 0 open — NUL in title panicked; commits 1ffeee1..cf78bc3)
Task 2: complete (commits 975d3c8..cf78bc3, review clean)
Task 2: cannot-verify: off-screen results rest on the report; controller looked at big.png (title, close, buttons as the mockup). Resolved.
Task 2: minor (deferred): `View` doc comment should say a view is built twice when its size is measured (side effects/slow loading belong in ui() or a thread)
Task 2: minor (deferred): button rows wider than the window (900) run off the left edge; wrap or scroll
Task 2: minor (deferred): Tab order of the button row is reversed (right-to-left layout)
Task 2: minor (deferred): no automated test of which answer Enter/Escape/Accept-with-disabled-default/timeout give
Task 2: minor (deferred): a NUL in a label with a screen reader running (AccessKit over D-Bus) untested
Task 3: fix round 1/5 (1 addressed, 0 open — arrows on a slider moved the focus; closed combo had the same fault, fixed; commits db65f41..26d73ee)
Task 3: complete (commits cf78bc3..26d73ee, review clean)
Task 3: cannot-verify: a long message on an output shorter than 800 px — not a gap: the cap is Task 2's MAX.y and the one machine's output is 1440 high (README "Built for one machine").
Task 3: minor (deferred): fixed combo never returns Accept and gets no initial focus (Enter reopens the list)
Task 3: minor (deferred): "Do not ask again" sits inside the scrolling body on a long message, not at the window's bottom left
Task 3: minor (deferred): combo, number box, entry field and slider have no accessible name (labelled_by, as the password rows)
Task 3: minor (deferred): closed combo with duplicate choices: Down sticks on the second duplicate (position finds the first)
Task 3: minor (deferred): free combo: Up/Down on the dropdown button replaces a typed value not in the list with the first choice
Task 3: minor (deferred): closed combo locks horizontal arrows too; Left from a free combo's button no longer returns to the field
Task 3: note: `Icon::Named` loads svg and png only (`shortcut:` comment); Task 5 switches it to `picture::load`
Task 3: note: number entry ignores non-numeric text and answers the last valid number (egui DragValue)
Ruling: plan tests for 20 000 rows expected 11 matches of "1999"; there are 12 (1999, 11999, 19990-19999). Plan fixed for Task 9 too — arithmetic — nothing if wrong.
Ruling: offscreen.sh's `grep -q rustop-dialog` matched the test folder's own name, so the floating rule was never added; now greps `me.olenik.rustop-dialog` (plan and common.md). Tasks 2-3 were checked without the rule: their windows were not resizable and floated by min=max size, so their results stand.
Task 4: fix round 1/5 (2 addressed, 0 open — Space after Escape in check/radio lists; copied `outline` helper moved to frame.rs; commits 4a37a5f..22ef13f)
Task 4: complete (commits 26d73ee..22ef13f, review clean)
Ruling: typing a filter in a One list selects the first match when the selected row is filtered out (beyond the brief) — accepted: type, then Enter, is what the filter is for — a preselected row is replaced once filtered out and Escape does not bring it back.
Task 4: cannot-verify: off-screen look checked by the controller (l-all.png matches the mockup). The sway rule for Matt is in Task 16's README steps; the grep fix is in common.md and the plan (4a37a5f). Mouse wheel, real double click and streamed rows not seen on screen: streamed rows are Task 7's step 5; wheel and double click go to the final hand-off list.
Task 4: minor (deferred): a streamed Radio row marked true clears a mark the user already set (list.rs push)
Task 4: minor (deferred): a streamed row re-filters while a cell is being edited under a filter; the field can vanish mid-typing
Task 4: minor (deferred): hover text lays out the whole cell; use `start(..)` as the row does
Task 4: note for Task 5: a form must limit a list field's size and wrap each list in `ui.push_id`; `List` has `wants_escape()` and `entered()` beyond the brief; in an editable list a double click and F2 edit the cell
Task 5: implemented 22ef13f..50eea3b; review: 1 Important (picture.rs skips the image crate's memory limit; a 69-byte PNG aborts the process).
Ruling: the text view lays out only visible lines (own monospace wrapping, show_rows), keeps at most 64 MiB, and edits only up to 256 KiB (longer: read-only with "Too long to edit here", returned unchanged) — the implementer measured 558 MB for 2.2 MB of text with egui's TextEdit; Review Focus 3 and 5 — cost if wrong: a large editable text cannot be edited.
Ruling: dialog/Cargo.toml adds `egui` with `monochrome_emoji_fonts` as signal-panel and woodhouse do — emoji in scripts' text and on egui's own colour-picker button drew as empty boxes — a few hundred kB of font in the binary.
Ruling: a form's list starts with nothing selected (zenity 4.2.2 printed an empty field for a list after other fields); `Color.palette` has no effect; svg opens as a square — accepted as they are.
Ruling: `View::update` returns `Event` and `Event::Answer(How)` exists (beyond the plan) — the reviewer confirmed it is needed for auto-close while the window is hidden; later tasks' dispatches carry it.
Task 5: fix round 1 dispatched (picture limit, text view memory, emoji).
Task 5: minor (deferred): `Changed`/`Accept` returned from `View::update` is silently dropped; say so in the trait comment
Task 5: minor (deferred): ColorView never returns Accept; Enter with focus on a picker control does not press OK
Task 5: minor (deferred): a named icon is decoded on the UI thread and again in the measuring pass (simple.rs:154-159)
Task 5: minor (deferred): an svg is drawn into a max_side square (8x8 svg opens 600x600); only lowercase `.svg` counts as svg
Task 5: fix round 1/5 (3 addressed, 0 open — picture memory limit; text view draws only visible lines; emoji feature; commits 50eea3b..e177cea)
Task 5: complete (commits 22ef13f..e177cea, review clean)
Task 5: cannot-verify: live progress updates, auto-close while hidden, following appended text in a real window — Task 7 step 5 (carried into its dispatch). Commit body names fantical unchanged (checked).
Ruling: the 64 MiB rule skips editable texts, so Task 7's stdin reader must stop feeding an editable text view at 64 MiB (stderr warning) — otherwise `yes | zenity --text-info --editable` grows without bound.
Task 5: minor (deferred): read-only text view has no select-all and loses a selection that scrolls out of view; make Ctrl+A/Ctrl+C with no selection copy the whole text
Task 5: note: text view files: dialog/src/app/lines.rs (wrapping, cache), more.rs
Task 6: implemented e177cea..ceca157 (review pending)
Ruling: arguments reach the front-ends as `Vec<String>` (lossy) today; Task 10 changes `zenity::main`/`parse` to take `&[OsString]` so `--filename` keeps a non-UTF-8 path, and Task 11's `kdialog::parse` takes `&[OsString]` from the start — the global rule "file names are OsString end to end" — test helpers convert from &str, so little churn.
Ruling: the qarma name gets zenity's default titles and texts (real qarma: empty text, its own name as title) — one look for all, and no script sees a default text — nothing if wrong.
Ruling: a wrong-mode `--no-wrap`/`--ellipsize` names the option where zenity prints `--(null)` — the original's text is a bug; same exit code.
Task 6: fix round 1/5 (3 addressed, 0 open — options compared by address in a const table; --general-icon-name alias; qarma --help name; commits ceca157..ce9dc78)
Task 6: complete (commits e177cea..ce9dc78, review clean)
Task 6: cannot-verify: `--auto-close --percentage=100` must print its own message with 255 once --progress exists — carried into Task 7's dispatch. Off-screen results rest on the report.
Task 6: minor (deferred): text.rs `%D`/`%U` print a date where zenity prints `(null)`, `%Z` prints an offset; add a comment recording the difference
Task 6: note: --color does not read X11 numbered names (grey50) or hsl(); extra file dialog/src/zenity/colour.rs
Task 7: implemented ce9dc78..1ddc44c (review pending)
INCIDENT (tell Matt): Task 7's implementer ran a "no notification server" test under dbus-run-session with the LIVE WAYLAND_DISPLAY in the environment; the private bus tried to D-Bus-activate the installed notification daemon (~/.local/bin/notifications). It timed out after 120 s, left no process; the live daemon (pid 93274) kept running. Whether anything flashed on the live desktop is unknown. common.md now says dbus-run-session only inside the off-screen env.
Ruling: Task 7 interface changes accepted: `Stdin::Text { editable }`, `Stdin::Notify` removed (listen needs no window), `Action::Notify` has `timeout`, feeder back-pressure in app/mod.rs (waits at 1024 queued updates; 8 ms of updates per frame), Cancel disabled after EOF in a progress dialog (catalogue §4).
Task 7: review: 3 Important (NUL/U+2029 end a stdin line in zenity; a partial last stdin row printed missing cells; a click on a --timeout notification never gave OK). Fix round 1 dispatched.
Ruling: the notification click is fixed, not recorded as a limit (plan-mandated `send` signature had no actions) — exit code contract, catalogue §3 — a few more lines of zbus.
Task 7: minor (deferred): feed.rs:119 comment "this reads no more" is wrong at end of input (a terminal may need Ctrl-D twice)
Task 7: minor (deferred): `--forms-date-format` wins over `--date-format` in calendar mode too; choose by mode (print.rs:29)
Task 7: minor (deferred): qarma `--entry-value` is dropped for a multiline entry without a warning (build.rs:281)
Task 7: minor (deferred): qarma `--notification` with neither --text nor --listen exits 1; real qarma appears to exit 0
Task 7: minor (deferred): list cells that are not UTF-8 print U+FFFD; a list fed by an endless stdin grows without limit; qarma --hint/hints: not passed on
Task 7: fix round 1/5 (3 addressed, 0 open — zenity line ends at NUL/U+2029; short rows answered at their real length (`List::given`); click on a --timeout notification gives OK; commits 1ddc44c..065e12a)
Task 7: complete (commits ce9dc78..065e12a, review clean)
Task 7: cannot-verify: responsiveness under `yes`/`seq` and the D-Bus runs rest on the report (timings given). `--filename` bytes: Task 10 per the earlier ruling. A click on a notification shown by the real daemon: hand-off list for Matt.
Task 7: minor (deferred): feed.rs: on a line over the 1 MiB cap a closing U+2029 is lost with the overflow
Task 7: note: cells a short row was not given are not editable in an editable list
Task 8: implemented 065e12a..77bf0e4 (review pending). `handover::exec(name, &[OsString])` (not &[String]): Task 11 calls it that way.
Ruling: whether eframe returns Err or panics when the GPU libraries fail to load (the Steam case the no-window hand-over exists for) is unchecked; Task 13 checks it off screen (`__EGL_VENDOR_LIBRARY_DIRS=/nonexistent`, a bogus LD_LIBRARY_PATH) and wraps `app::run` so a panic before the window exists becomes Err — the hand-over is worthless if the failure it is for skips it.
Task 8: complete (commits 065e12a..77bf0e4, review clean)
Task 8: cannot-verify: eframe panic vs Err on a GPU library failure — Task 13 (ruling above).
Ruling: Task 13 also adds a backstop against an exec loop in handover (an environment marker set before exec; refuse to hand over twice) — a loop of execs spins a core for ever and two plausible setups reach it (RUSTOP_DIALOG_BIN with a dev shim folder on PATH; a user's own wrapper named zenity) — one env var.
Task 8: minor (deferred): `--text-info --filename=/dev/stdin` drains stdin before the window; a later hand-over gives the real program an empty stdin
Task 8: minor (deferred): handover tests do not really cover the empty-PATH-entry rule or the skip list `exec` builds
Task 9: implemented 77bf0e4..1362516 (review pending). For Task 10: Model has getters filters/filter/typed/sort/can_back/is_selected; select(name, true) toggles; Open never answers a folder (the view must `go` into it); `complete` reads a folder synchronously (call it on the worker); never rewrite a bookmarks file that was read lossily or failed to read.
Task 9: complete (commits 77bf0e4..1362516, review clean)
Task 9: cannot-verify (for Task 10, carried into its dispatch): read /proc/self/mountinfo lossily; never write a bookmarks file that failed to read as UTF-8; call `Model::complete` on the worker thread.
Task 9: minor (carried into Task 10): `matches` lowercases every pattern for every file on every keystroke; precompute per filter. No getter for `show_hidden`.
Task 9: minor (deferred): `completion` test's `all(..)` also passes on an empty list; assert non-empty
Task 10: implemented 1362516..1aad764. Controller looked at t10-b2.png and t10-d1.png: the picker matches the chosen mockup (open and save).
Task 10: review: 1 Critical (a double click accepted the wrong file while a message was shown, reproduced), 4 Important (Save with a non-UTF-8 picked name saved under the old name; accept before the listing arrived answered the parent folder; overwrite check stat on the UI thread; a non-UTF-8 preset name changed — plan-mandated `name: Option<String>`). Fix round 1 dispatched with all five plus the dangling bookmarks link.
Ruling: `request::Files.name` becomes `Option<OsString>` and `Picker::new` takes it — the plan's `String` contradicted the global rule that file names are OsString end to end — Tasks 11 and 14 are not built yet, so the interface is free.
Task 10: additions accepted: `View::accept() -> bool`, `View::footer(ui)`, `Picker::filter_menu`, `request::Files::buttons()`, `files::absolute()`, files under `files/view/` and `files/worker.rs`.
Task 10: minor (deferred): with one worker thread a hung listing holds up the sidebar and every later folder; the user can only cancel (known limit for the README)
Task 10: minor (deferred): Save mode shows the filter field as well as New folder (the mockup's save block has only New folder)
Task 10: fix round 1/5 (6 addressed, 1 open — in the folder modes a typed filter with a visible but unselected match still answers the folder shown (Ctrl+H path); commits 1aad764..58b840b). Round 2 dispatched.
Task 10: fix round 2/5 (2 addressed, 0 open — folder modes never answer the folder shown while a filter is typed; stale message cleared; a filter-only selection is dropped when the filter is cleared; commits 58b840b..c1ddbd0)
Task 10: complete (commits 1362516..c1ddbd0, review clean)
Task 10: cannot-verify: mouse wheel, Ctrl/Shift selection, Ctrl+H, Ctrl+D, Alt+Left/Up and the Devices section were not seen on screen (unit-tested except the wheel); a mount that really hangs was not tried — hand-off list for Matt.
Task 10: minor (deferred): Save mode: with filter text matching a folder, changing the file type or Ctrl+H reselects that folder, so Save goes into it instead of saving (toolbar.rs:201, view.rs:540); in Save mode those callers should only clear the message
Task 10: minor (deferred): `select_first` replaces the user's own selection when typed text hides it and matches something else (click `sub`, type text matching only `other`, Escape, Open answers the folder shown)
Task 10: minor (deferred): two file calls on the UI thread remain, both on the program's own `last-folder` state file
Task 11: implemented c1ddbd0..4fdbe0d (review pending).
Ruling: kdialog's message boxes put the affirmative button last like every other dialog ([Cancel, No, Yes]; [Cancel, Continue]) — the plan's test listed `[Continue, Cancel]`, a plan defect against the design ("buttons at the bottom right, the default one last") and Matt's chosen layout — goes into Task 11's fix round, together with which button is the default per box (KMessageBox's own rule, from kdialog's source and the KF6 header).
Ruling: accepted departures measured against real Qt: `--slider` starts at 0 when the range includes 0; the `*url` modes encode only what QUrl encodes. `Kind::TextView` gained `prompt`; `zenity::colour` is pub; `text::qt_parse` added; `kdialog::parse` takes an `Env` (cwd, home, config folder, today, open, is_dir).
Task 11: review approved (no Critical/Important). Fix round 1 dispatched for the controller's ruling (affirmative button last) plus: assert the default per message mode, empty details shows no Details button, duplicate slider syntax check; and the off-screen file-picker-through-kdialog check the review could not do.
Ruling: kdialog's default button stays the affirmative one in every message box — the reviewer reproduced kdialog's own createKMessageBox call against the installed KF6: Enter always chose Yes/Continue/OK.
Task 11: minor (deferred): slightly malformed rich text (unclosed tag, bare `&` as in `<b>AT&T</b>`) shows its raw tags; a fix belongs in markup.rs (be lenient with a bare `&`)
Task 11: minor (deferred): dontagain: a 0600 config file is briefly readable by others between write_atomic's rename and the permission restore
Task 11: note: not copied from kdialog: some stderr warnings, --getcolor's start colour from the clipboard, MIME type descriptions
Task 11: fix round 1/5 (4 addressed, 0 open — affirmative button last; default asserted per mode; empty details; slider check once; commits 4fdbe0d..e544d03)
Task 11: complete (commits c1ddbd0..e544d03, review clean)
Task 11: cannot-verify resolved: files accepted through kdialog's arguments off screen for all five calls (t11-f1..f6), --yesnocancel, --password, --inputbox, --geometry seen (t11-fix1.png). Not seen on screen: --newpassword, --imginputbox, Ctrl+click — hand-off list.
Task 12: implemented e544d03..36153e5 (review pending).
Ruling: kdialog's progress dialog shows Cancel from the start and `showCancelButton false` hides it — kdialog's ProgressDialog is a QProgressDialog whose default has a Cancel button and its constructor does not hide it (progressdialog.cpp:8-19, read by the controller); the plan said "no buttons" — goes into Task 12's fix round.
Ruling: with a maximum of 0 the bar pulses (Qt shows a busy bar for range 0..0) — same source — same round.
Task 12: fix round 1/5 (3 addressed, 0 open — helper exit before the name is an error; Cancel shown from the start; maximum 0 pulses; commits 36153e5..c6f6d45)
Task 12: complete (commits e544d03..c6f6d45, review clean)
Task 12: cannot-verify: the 5 s limit with the real program, the window's close button, qdbus/qdbus6 — hand-off list (busctl introspection and calls were checked off screen).
Task 12: minor (deferred, plan-mandated): kdialog unescapes the progress text twice (kdialog and helper); ours once; only doubled backslashes differ
Task 13: implemented c6f6d45..872e8b3 (review pending). Start-up failures (no EGL vendor, unloadable libwayland-egl/libxkbcommon, no display, dead socket) now end in the hand-over; a hand-over loop ends in ~12 ms with exit 1.
Ruling: a dynamic-linker failure before main (a broken libgcc_s on LD_LIBRARY_PATH: exit 127) is not handled — the shim would have to stop using `exec`, which breaks --auto-kill's parent, or probe the binary on every call — known limit for the README; Steam's real runtime is on Matt's hand-check list.
Task 13: minor (deferred): `--width=1` (or a request width <= 1) on a fixed-size dialog is a Wayland protocol error, so no window opens; clamp to 2 in `app::size`
Task 13: complete (commits c6f6d45..872e8b3, review clean)
Task 13: cannot-verify: the start-up failure table and loop timings rest on the implementer's raw output; the reviewer re-ran four out-of-range requests with normal sizes (all answered, no panic).
Task 13: minor (deferred): the hand-over mark (RUSTOP_DIALOG_HANDED_OVER) is inherited by everything the real program starts; a later call from there that needs the real program (kdialog --geticon) is refused
Task 13: minor (deferred): the before/after-window panic split has no automated test (app/mod.rs:124-131); move the match into a small tested function
Task 13: minor (deferred): the panic hook stays wrapped after `run` (passes everything through once the window exists)
Task 14: implemented 872e8b3..7c52914 (review pending). Beyond the brief: SaveFiles puts the names in the title, answers an existing name as `a (1).png`, refuses names like `../x`; *-symbolic icons in the permission prompt become the question mark; `icons::app_name` added in rustop-common; `without_mnemonic` moved to dialog/src/text.rs. Close answers 2.
Task 14: complete (commits 872e8b3..7c52914, review clean)
Task 14: cannot-verify: the real xdg-desktop-portal in front of the backend, D-Bus activation through the service file, and a dialog opening after the binary was replaced under a running service — after install, with Matt (one Open, one Save, one permission prompt).
Task 14: minor (deferred): apps.rs `bare` strips `.desktop` from ids that end that way themselves (org.telegram.desktop): try the id as given first
Task 14: minor (deferred): introspection shows `_app_id`, `_parent_window`, `_handle`, `_choices` (underscored Rust names); use the XML's names
Task 14: minor (deferred): SaveFiles names come after the caller's title in a one-line title that is cut off
Task 14: minor (deferred): no automated test of the served interface (signatures, request object removal); off-screen script only
Task 15: implemented 7c52914..b071c5b (review pending). Without ~/.local/bin/rustop `launch_env` sets nothing; the bar skips it if PATH or HOME is unset. Programs sway starts directly (key bindings) do not get the shims.
Task 15: complete (commits 7c52914..b071c5b, review clean; trailer present)
Task 15: minor (deferred): woodhouse/src/actions.rs doc comment above `spawn` runs past the wrap width
Task 15: minor (deferred): neither call site of `launch_env` has a test (deleting a call leaves the suite green)
Task 16: implemented b071c5b..5e1de35 (review pending). Comparison suite: 9 pass, 1 fails (a finding, below).
INCIDENT 2 (tell Matt): Task 16's implementer ran the real `zenity --version` once in a plain shell with the live display and bus. It prints a version and exits; no process was left; whether it touched the live bus is unknown. Every later run was isolated.
Ruling: a form's list field starts with row 1 selected for zenity (reverses the Task 5 ruling) — the comparison test shows zenity 4.2.2 printing `x` for a list as the first field, and the 4.4 source always selects row 1; the design says follow 4.4 — qarma keeps no preselection (unknown; Qt's tree has none by default).
Ruling: `cargo clippy --workspace --all-targets` (the plan's Task 16 step 4) is dropped: it fails in wifi-panel (E0050) because --workspace unifies eframe's features across projects (wgpu and glow); per-project clippy, the repo's own way, is clean — a plan defect, not a fault of this branch.
Task 16: review: 1 Important (the portal install steps lack a D-Bus reload after the .service file; this machine's user bus is dbus-broker, which does not watch service folders). Fix round 1 dispatched with it, the form-list ruling, two guard hardenings, and three small documentation and test items.
Task 16: cannot-verify: `make test`/`make build` numbers rest on the report; the install steps and the real portal are untried (hand-off).
Ruling: the form-list preselection follows zenity 4.4 (always row 1) although the installed 4.2.2 preselects only when the list is the first field (a list after an entry prints empty there, `x` here) — the design says follow 4.4 where the two differ; 4.2.2 is an artifact of which widget has the focus — a script written against 4.2.2 that relies on an untouched later list printing empty sees the first row instead; documented under Limits.
Task 16: fix round 1/5 (4 groups addressed, 0 open — form list preselect; ReloadConfig step; guard hardening; small test and doc items; commits 5e1de35..9abe88d)
Task 16: complete (commits b071c5b..9abe88d, review clean)
Task 16: minor (deferred): root README's signal-panel bullet omits "when the bar opened the panel"
Task 16: minor (deferred): signal-panel/src/worker.rs:53 comment still says "zenity shows the portal's"
Task 16: minor (deferred): the notifications install step in the README has the same missing-reload gap as the portal steps had
ALL 16 TASKS COMPLETE. Next: final whole-branch review (fable), one fix wave, one scoped re-review, then finishing-a-development-branch.
FINAL REVIEW (fable) over b2d6753..9abe88d: ready to merge with fixes. 0 Critical; 4 Important (Open With opens with no row selected and Enter then fails the call; kdialog progress service rejects `Properties.Set` with an empty interface name; `--progressbar` not handed over when no window can open; `--width` taken down to 1 px); 3 of 55 deferred lines marked FIX BEFORE MERGE (link hover text; --width=1; `bare` on ids like org.telegram.desktop); 52 LEAVE; 11 Minor. File: final-review.md.
Ruling: the fix wave takes the 4 Important, the 3 deferred FIX lines, the final review's minors 5-12, and its recommendations 1 (the window's decision as a tested table) and 2 (a lenient markup reading for the Qt dialects) — one wave is all there is, and lenient Qt markup is "the most visible difference from the real kdialog" — the wave is larger than strictly required; minors 13-15 and recommendations 3-4 are left (13: folder counts before names on slow mounts; 14: shims first even if the binary is gone; 15 is covered by recommendation 2).
Ruling: the final review's "Declined to judge" list is accepted as it stands: GTK_USE_PORTAL=1 for everything launched, exit 255 for zenity's sanity errors, the rulings made against sources, the untried real portal, eframe's behaviour taken from reports, idle CPU as measured by implementers, qarma without a real qarma, shims for programs not installed, the one-machine paths, accessibility beyond labels — each is a call of the design or needs Matt's live session; they go to him in the final message.
FIX WAVE: items A-P done, commits 9abe88d..35e9713 (14 commits). rustop-dialog 133 tests, rustop-common 174, make test ok.
INCIDENT 3 (tell Matt): the fix-wave implementer re-ran an old scratch script whose no-display case is now handed over to the installed program, so the real /usr/bin/kdialog ran once, on a private bus with no display. It aborted at once; no process is left; one core dump (17:24:36, pid 549230) is in coredumpctl. Whether the live desktop showed a crash notice is unknown.
Ruling: item K's "refuse what is not a regular file" was the controller's error (it broke `zenity --text-info --filename=<(cmd)`, which the real zenity shows); corrected before the re-review to "read at most 64 MiB from whatever the name opens; refuse only a directory" — the anti-goal is a script getting less than the real program gives — an endless source still holds the dialog back before its window opens, as in the originals.
Note: item B grew: the progress helper now answers D-Bus calls by hand, not through zbus's object server (qdbus6 also failed on calls naming no interface and on values sent as strings); about 170 lines more in progress.rs; all forms work with busctl and qdbus6. The re-review looks at it closely.
FIX WAVE re-review (opus) over 9abe88d..71bb93f: A-P and the K correction all ADDRESSED. New in the wave: 1 Important (PropertiesChanged sent with signature `sa{sv}y`, not `sa{sv}as`), Minor 2 (lenient markup reader quadratic on crafted text: 124 KB crafted input 4.6 s), Minor 3 (valueless attributes and HTML comments shown literally).
Ruling: the "no second fix wave" cap is exceeded once, for those three residual items only, by resuming the same fixer, followed by one small scoped re-review — one is a one-line defect the wave itself introduced and one lets a crafted text freeze a dialog on the UI thread; parking them would hand Matt known faults that take minutes to fix — cost: one more short round; anything it finds is parked, not fixed.
Out-of-scope observations from the re-review (left, for Matt's list): with no size given, a list, text view or file picker opens at its fixed size without measuring very long button labels (resizable); kdialog's progress text and setLabelText are shown as plain text though kdialog detects rich text in labels.
RESIDUAL re-review (sonnet) over 71bb93f..2e2856b: all three addressed, no new Critical/Important. `make test` at the worktree root: exit 0 at 2e2856b.
Final: parked — in the lenient reader an unknown tag that is never closed (`press <any key><br>`) makes the whole text show its tags — Ruling: real, deferred; no words are lost, only formatting; if changed later keep such a tag as literal text.
Final: parked — a stray `  ,` in the GetAll row of progress.rs's new test (formatting only).
Final: parked — `Reader::tag` clones the span style, the link string included, on every tag (strict reader has no length limit on an href).
