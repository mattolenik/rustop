# SDD ledger — plan: /home/matt/widgets/rustop/docs/superpowers/plans/2026-12-22-theme-system.md

Spec: /home/matt/widgets/rustop/docs/superpowers/specs/2026-12-22-theme-system-design.md
Worktree: /home/matt/widgets/rustop/.worktrees/theme-system  (branch theme-system, base c7e656e)
Workspace files: constraints.md, implementer-contract.md, reviewer-contract.md (shared by every dispatch)
Skill dir: /home/matt/.claude/plugins/cache/claude-plugins-official/superpowers/7.0.2/skills/subagent-driven-development
Mode: subagent-driven (Matt chose it 2026-12-22). No push, no merge without asking.

## Setup rulings
- Ruling: build in a manual git worktree (.worktrees/theme-system, ignored via .git/info/exclude), not on a branch in the main checkout — another session is editing and committing woodhouse on main in that checkout — costs a cold-ish build; target dirs were reflink-copied.
- Ruling: spec, plan and research docs stay untracked in the main checkout (Matt has not asked to commit them); agents read them by absolute path.
- Note: main is moving (woodhouse theme.rs/wl/mod.rs being edited by the other session). Tasks 11 and 15 will conflict at merge time; merging is Matt's call at the end.

## Pre-flight scan
| Pair / task | Produces vs consumes | Finding |
|---|---|---|
| T1→T2 | Scheme, parse, BUILTIN | agree |
| T1,T2→T3 | find, DEFAULT_ID, Palette::from_scheme | agree |
| T3→T4 | cur, watch | agree |
| T4→T5,T7 | init, cur | agree |
| T4,T2→T8 | fonts, follow, contrast | agree; helpers reading cur() make fixed-value tests depend on the user's saved theme → ruling R4 |
| T3,T4→T9,T10,T11 | apply, watch, cur | agree |
| T1,T3→T12 | schemes, find, read_id, write_id, state_file, DEFAULT_ID | root re-export unstated for T2–T4 → ruling R2 |
| T12→T13 | themed::proto::{request, Request, Reply} | agree |
| T6→T8 | eframe 0.38 before migration | agree (order) |
| T6,T15 → sway-widget/SKILL.md | line numbers 25/37/59/159 | may have drifted → ruling R5 |
| T1 self | Step 1 says "dispatch a subagent"; implementer contract forbids it | → ruling R1 |
| T2 self | hopeless_scheme_terminates "no assertion"; print_adjustments asserts nothing | → ruling R3 |
| T3 self | survives_folder_removal races write vs re-added watch | → ruling R6 |
| T4 self | tests vs code | agree |
| T5 self | #282828 / #fdf6e3 are base00 of gruvbox-dark-medium / solarized-light | agree (confirm when files are fetched) |
| T6, T7, T9, T10, T11 self | files vs steps | agree |
| T12 self | notify_ready() vs test's notify_ready_to(path) | both exist; fine |
| T13 self | model tests vs ui step | agree |
| T14, T15 self | checks vs steps | agree |

- Ruling R1: the controller dispatches the scheme-fetch agent before Task 1's implementer (Matt asked for an agent to do the extraction) — implementer starts at Step 2 with the 33 files present — none.
- Ruling R2: every public item of rustop-theme is re-exported from the crate root — in constraints.md — none.
- Ruling R3: hopeless_scheme_terminates also asserts something concrete about the returned palette (bg equals the grey); print_adjustments stays an #[ignore] diagnostic because the spec asks for the printed list — a reviewer may still flag it; adjudicate then.
- Ruling R4: colour helpers in apps take the palette as a parameter where they are unit-tested, or tests compare against cur() itself; no test may assert fixed colours through cur() — tell T8.
- Ruling R5: briefs' line numbers are hints; find by content — in constraints.md.
- Ruling R6: after the watcher re-creates the folder and re-adds the watch it calls on_change once, so a write that raced the re-add is not lost — tell T3.

## Tasks
- Baseline: make -k test in the worktree at c7e656e: exit 0, 892 passed, 0 failed
- Schemes fetched by controller-dispatched agent (R1): 33 files + LICENSE + SOURCE.md in rustop-theme/schemes, upstream commit 6f92e2d, untracked until Task 1 commits them. Layout: name:, palette: indented, quoted #rrggbb, trailing # comments possible.
- Task 1: dispatched (BASE c7e656e, implementer sonnet)
- Task 1: implementer DONE (46a8748); review dispatched
- Task 1: ⚠️ "YAML unmodified" checked by controller: cmp of all 33 + LICENSE against the upstream clone — identical.
- Task 1: minor (deferred): scheme.rs test default_is_builtin_and_dark calls find(), which reads the real ~/.config/rustop/themes; use schemes_in on an empty dir.
- Task 1: minor (deferred): parser does not handle YAML quote escapes in name/author ('' and \").
- Task 1: minor (deferred): unused-dependency warning for egui until Task 2 uses it — confirm gone.
- Task 1: complete (commits c7e656e..46a8748, review clean)
- Task 2: dispatched (BASE 46a8748, implementer sonnet)
- Task 2: implementer DONE (bbea8c9; 45 adjustments, all builtins reach 3:1; text also floored vs bg — no builtin changes); review dispatched
- Task 2: minor (deferred): no test pins which slot feeds surface/subtle/dim; exactness asserts sit inside `if contrast >= FLOOR` (could assert unconditionally for gruvbox-dark-medium); test module redefines `colour` already imported.
- Task 2: complete (commits 46a8748..bbea8c9, review clean)
- Task 3: dispatched (BASE bbea8c9, implementer sonnet)
- Task 3: implementer DONE_WITH_CONCERNS (076f591): concerns are observations — Task 4 must call watch() before apply(); watch added before watch_path returns; removal race handled but not deterministically tested; test temp dirs left behind. Review dispatched (opus: unsafe + threads).
- Task 3: ⚠️ ordering → Ruling R7: every caller starts the watcher before applying visuals (watch, then apply), so a change between the two is not left stale; carried into Tasks 4, 9, 10, 11 — none.
- Task 3: plan-mandated finding (mask lacks IN_DELETE; deleting only the file leaves running apps on the old palette while new ones use the default) → Ruling R8: add IN_DELETE to the mask with a test, because the spec says a missing file means the default and its anti-goal forbids apps differing — done inside Task 4's dispatch — costs one extra reload on a manual rm.
- Task 3: minor (deferred): no deterministic test for "on_change once after re-add" (remove folder, write nothing, expect count == 1).
- Task 3: minor (deferred): lib.rs global RwLock can be poisoned by a panic under load (eprintln! on closed stderr); recover with PoisonError::into_inner.
- Task 3: minor (deferred): reload() parses all schemes under the write lock; cur() blocks meanwhile.
- Task 3: minor (deferred): state tests leave temp folders behind.
- Task 3: complete (commits bbea8c9..076f591, review clean)
- Task 4: dispatched (BASE 076f591, implementer sonnet)
- Task 4: implementer DONE_WITH_CONCERNS (9c35c5d IN_DELETE fix, 4402b51 visuals/init): apply writes both egui theme slots (set_visuals_of) instead of set_visuals; visuals test had no RED run; apply/follow/init/fonts not exercised until Task 5's headless run. Review dispatched (sonnet).
- Task 4: ⚠️ carried forward → Ruling R9: an app that adjusts egui visuals/style after the theme is applied must redo that adjustment whenever the theme changes (each change replaces Visuals in both slots), and no app may call ctx.set_visuals itself afterwards; carried into Tasks 5–11. Live run of init/follow is proven in Task 5 Step 3.
- Task 4: minor (deferred): apply() reads cur() then writes ctx without a lock; a change landing during follow's first apply could leave the older palette until the next change (microseconds).
- Task 4: minor (deferred): each follow/init call starts another watcher thread; doc comment should say "call once".
- Task 4: minor (deferred, process): visuals test had no RED run.
- Task 4: complete (commits 076f591..4402b51, review clean)
- Task 5: dispatched (BASE 4402b51, implementer sonnet)
- Task 5: implementer DONE_WITH_CONCERNS (d2fdbc0). Live switch proven on headless sway in one process: #282828 → #FDF6E3 → #282828 after deleting the saved file; idle CPU 0 over 10 s; nothing left running (controller checked pgrep).
- Task 5: concern (correctness) → Ruling R10: rustop_theme::visuals() sets text_cursor.blink = false for every app — nine apps disable blink themselves for zero idle CPU and each theme change replaces Visuals — costs nothing; apps drop their own blink lines when migrated. Implementer resumed to add it as a second commit with a test. Review of 4402b51..HEAD follows.
- Workspace file crate-api.md written (crate interface + migration rulings R4, R7, R9) for Tasks 5–13 dispatches.
- crate-api.md: R10 — the crate disables text-cursor blink; apps delete their own blink lines.
- Task 5: ⚠️ report-only evidence (install check, idle CPU, pixel values, cleanup): controller confirmed no leftover process; reviewer viewed two captures. Accepted.
- Task 5: minor (deferred): power-button ui.rs:61 uses t.accent for decorative row glyphs where the spec table says blue unless "active/selected" (controller's dispatch told it to); renders identically. crate-api.md now states the distinction for Tasks 7–11.
- Task 5: complete (commits 4402b51..4b0c87f, review clean)
- Task 6: dispatched (BASE 4b0c87f, implementer sonnet)
- Task 6: implementer DONE (7fbfbe2, c87b19a, ff7ee1b): version-only bumps, no source changes; text stack moved (skrifa/harfrust/vello_cpu) so Task 14 must look at text/icons/fantical font fallback in the three apps. Review dispatched (sonnet).
- Task 6: ⚠️ runtime rendering after the text-stack move is unverified → carried to Task 14 (capture the three apps; check glyphs, icons, fantical's font fallback).
- Task 6: minor (deferred): the three upgraded locks resolve eframe/egui 0.38.1 while apps already on 0.38 hold 0.38.0; harmless, apps differ by patch version.
- Task 6: complete (commits 4b0c87f..ff7ee1b, review clean)
- Task 7: dispatched (BASE ff7ee1b, implementer sonnet; six apps in one dispatch as the plan batches them)
- Task 7: implementer DONE_WITH_CONCERNS (414a64b, 4f3dcb3, 4b64871, 0b4d67e, 6a5c820, 998c7fb; tests 21/23/22/38/19/39). Concern (observation): MANTLE and SURFACE0 both map to `surface`, so where an app used the pair to separate two things one must move — maccel's graph grid now uses `raised`. Carried into crate-api.md for Tasks 8–11 and to Task 14's visual pass. Review dispatched (sonnet).
- Task 7: ⚠️ build/test results are report-only → covered by Task 14 Step 3 (whole-repo make -k test/build). Looks under dark/light → Task 14.
- Task 7: design note for Matt: text-field inset (egui extreme_bg_color) was MANTLE, darker than buttons; it is now `surface`, the same fill as buttons (spec table). Task 14 judges whether fields still read as fields.
- Task 7: minor (deferred): blueferry-panel/src/setup.rs pairing code uses t.accent for plain emphasis; ruling would give t.blue. Renders the same.
- Task 7: complete (commits ff7ee1b..998c7fb, review clean)
- Task 8: dispatched (BASE 998c7fb, implementer sonnet)
- Task 8: implementer DONE_WITH_CONCERNS (d04c110, 07abb57, 4666644, 829c870; tests 57/0, 87/52, 120/1, 80/2 unchanged). Concerns are visual/design observations, no correctness blocker → review dispatched (opus).
- OPEN DESIGN QUESTION D1 (decide with Task 14's captures, not blind): base16 has no shade darker than the background, so Catppuccin's MANTLE/CRUST had nowhere to go. Symptoms so far: maccel graph grid moved to `raised`; activity-monitor header/status panels moved to `bg` (only a separator sets them apart); weather night shading (CRUST→surface) is now lighter than bg under dark schemes; text-field insets equal button fill; notifications (Task 10) uses MANTLE too. Candidate fix: one more derived role (`inset`: bg stepped darker, floored against text) in rustop-theme, then remap those uses. Task 14 must capture exactly these spots.
- Task 8 notes for Task 14: `faint` has no contrast floor but is used as text in wifi-panel ("saved") and fantical (out-of-month days); weather MAROON→brown sits close to the AQI orange; fantical tests/headless red-pixel constant now gruvbox red with XDG_STATE_HOME set (compiles, not run).
- Task 8: review (opus) → Needs fixes. Important 1: activity-monitor cpu_text keeps a 50% switch tuned to Mocha; ~2:1 on the default scheme between 51% and 75%.
- Ruling R11: fix it — the spec's 3:1 goal outranks "no behaviour change"; cpu_text picks bg or text ink by contrast against the fill blended over bg — costs a behaviour change in one helper.
- Task 8: minor (deferred): fantical readable_on_dark's cut-off dropped with the new on_color (tag colours ~2.3:1 worst case; comment says "dark input box") — disclosure requested in the fix report; Task 14 to look at fantical #tag colours.
- Task 8: minor (deferred): report lacks line numbers/reasons for some naming decisions.
- Task 8: minor (deferred): weather/src/ui.rs and wifi-panel/src/ui.rs no longer rustfmt-clean (import order, one long line).
- Task 8: minor (deferred): READMEs of wifi-panel, maccel-panel, bluetooth-panel, airdrop-panel, blueferry-panel still say Catppuccin Mocha → Task 15 sweep.
- Task 8: ⚠️ fantical headless tests compiled, not run → Task 14 runs them on the headless sway.
- Task 8: fix round 1 dispatched to original implementer (FIX_BASE 829c870)
- Task 8: fix round 1/5 (1 addressed, 0 open — cpu_text ink by contrast; commits 829c870..c294254)
- Task 8: minor (deferred): leftover println! in activity-monitor/src/theme.rs test (~line 53).
- Task 8 note for Task 14: CPU-bar text still bottoms out at 2.95 (gruvbox, ~75%) and ~2.6 on hovered/selected rows; if it reads badly on screen the fix is the fill's colour/alpha, not the ink.
- Task 8: complete (commits 998c7fb..c294254, review clean after 1 fix round)
- Task 9: dispatched (BASE c294254, implementer sonnet)
- Task 9: implementer DONE (f6439e9; 115 passed, 2 ignored). Headless: bar bg #282828 → #fefbec → #282828; bar menu and a power popup opened after the switch follow the scheme; idle CPU 0 ticks/10 s. Notes: black bg was the GL clear colour in wl/gl.rs (now bg); watch() is called in main.rs; menu border = raised; on the light scheme dim items are faint and the menu separator is barely visible (→ Task 14). Not captured: hover preview, weather with data, notification count (→ Task 14). Review dispatched (opus).
- Task 9: ⚠️ idle CPU is report-only (code adds no timer/polling); hover preview, weather with data, notification count not captured under a light scheme → Task 14. Open popup held across a switch not captured → Task 14.
- Task 9: minor (deferred): statusbar/src/ui.rs MENU_BORDER doc comment still cites sway's child_border #000000; border is now `raised`.
- Task 9: minor (deferred): report summarises TDD/idle-CPU results without raw output.
- Task 9 note for Task 14: menu separator is faint in both schemes.
- Task 9: complete (commits c294254..f6439e9, review clean)
- Task 10: dispatched (BASE f6439e9, implementer sonnet)
- Task 10: controller checks: live notification daemon (pid 1456, ~/.local/bin/notifications) still owns org.freedesktop.Notifications on the session bus; private bus under /tmp was used; nothing left running.
- Task 10: ⚠️ pixel/CPU numbers are report-only; reviewer viewed four captures that agree. Accepted.
- Task 10: minor (deferred): panel action buttons (notifications/src/ui.rs:113) no longer change fill on hover (all `raised`); only egui's outline marks hover → part of D1 / Task 14.
- Task 10: minor (deferred): report says hover shows "outline and expansion"; expansion is 0.0 in egui 0.38.
- Task 10: complete (commits f6439e9..f3ea6b6, review clean)
- Task 11: dispatched (BASE f3ea6b6, implementer sonnet)
- Task 11: implementer DONE (883d4a3; 241 passed, 3 ignored). No Msg::Theme unit test (handler needs a Wayland connection); woodhouse not started; text-field selection now raised/accent; GL clear colour is transparent and unchanged; font-loading lines untouched. Review dispatched (opus).
- Task 11: trial merge of theme-system into main (git merge-tree): one conflict, woodhouse/src/theme.rs (palette lines removed next to main's rewritten font loading). For Matt at finish.
- Task 11: ⚠️ rendered appearance unverified (not started, by instruction) → Task 14 must capture the launcher with a query that has match highlights on the selected row under a light scheme, and selected text in the search field.
- OPEN DESIGN QUESTION D2 (decide with Task 14's captures): hues, dim and subtle are floored against `bg` only, but apps draw them on `raised` (selected/hovered rows). Reviewer's figures for yellow on raised: gruvbox-light-medium 2.20, solarized-light 2.03, tomorrow 2.00, atelier-estuary-light 1.64; many dark Atelier and solarized-dark 2.4–2.8; default gruvbox-dark-medium 5.20. Options: (a) floor foreground roles against raised as well (shifts hues everywhere, incl. gruvbox red on the default scheme); (b) a crate helper that adjusts a colour for the fill it is drawn on, used at those call sites only.
- Task 11: minor (deferred): report shows only the cargo test tail, no release-build output.
- Task 11: complete (commits f3ea6b6..883d4a3, review clean)
- Ruling R13: themed's daemon functions take the user scheme folder as a parameter (ensure_valid(state, user), serve(listener, state, user)) so unit tests never read the real ~/.config; main passes rustop_theme::user_dir() — deviates from the brief's two signatures — none.
- Task 12: dispatched (BASE 883d4a3, implementer sonnet)
- Task 12: implementer DONE_WITH_CONCERNS (0ff4cc5; 12 unit + 3 integration tests, five clean runs; clippy/fmt clean). Concern (observation, spec-mandated): a second instance exits 0 without READY=1, so if a hand-started themed holds the lock the unit's start fails as `protocol` and retries every 5 s (untested). Extras: a mutex serialises concurrent sets; get never writes. Review dispatched (opus).
- Task 12: controller checks: no themed process, unit, socket or lock on the live session; ~/.local/state/rustop and ~/.config/rustop never created.
- Task 12: plan-mandated finding (second instance exits 0 before READY=1 → `protocol` failure and a 5 s restart loop while a hand-started themed holds the lock) → Ruling R14: leave as the spec says (second instance exits 0); it needs a hand-started daemon, the bar still starts, and sending READY from the losing instance is untested under systemd. Flag to Matt in the final summary.
- Task 12: minor (deferred): accept loop retries at once on accept errors (fd exhaustion spins a core and floods stderr; same-user only; weatherd has the same loop) — a short sleep in the Err arm fixes it.
- Task 12: minor (deferred): 5 s receive timeout is per read, not per request; API.md says per request.
- Task 12: minor (deferred): oversized request whose first 4097 bytes are invalid UTF-8 gets "bad request" instead of "request too long".
- Task 12: minor (deferred): bind-then-chmod window (only matters for the /tmp fallback with a loose umask).
- Task 12: minor (deferred): stale-socket test uses a plain file, not a dead socket (reviewer checked the real case by hand: works).
- Task 12: complete (commits 883d4a3..0ff4cc5, review clean)
- Task 13: dispatched (BASE 0ff4cc5, implementer sonnet)
- Task 13: implementer DONE_WITH_CONCERNS (85c8802; 10 tests; clippy/fmt clean; headless steps 1–5 as required; idle CPU 0). Concerns (observations): no sway for_window rule for me.olenik.theme-panel in Matt's config yet (would tile until he adds one; README gives the lines in Task 15: floating, 400x640); close-on-blur and the toggle script not run; popup is 400 px wide (360 cut a name). Review dispatched (opus).
- Task 13: review (opus) → Needs fixes. Important: Escape's restore can be overridden by an arrow press or click in the same or the closing frame (ui.rs logic vs ui order; revert() before a same-frame Down).
- Task 13: ⚠️ close-on-blur, the toggle script and screen-reader labels not exercised (code matches power-button line for line) → Task 14 exercises close-on-blur and the toggle script on headless; README (Task 15) must give the for_window rule (floating, 400x640).
- Task 13: minor (deferred): "themed isn't running" shows for any Err (timeout, malformed reply), not only connect failures.
- Task 13: minor (deferred): Reply::Error is dropped silently (dot snaps back with no message); eprintln would do.
- Task 13: minor (deferred): dot can briefly disagree with the saved file after two quick picks; rarely stick if an outside write restores the previous id within milliseconds.
- Task 13: minor (deferred): closing can hang ~5–10 s if themed accepts but never answers (join in on_exit), lock held meanwhile.
- Task 13: minor (deferred): sync rules (wait for answers, snap back, clear offline) have no unit test.
- Task 13: minor (deferred): step(delta) then apply(sel) picks the same row twice.
- Note for Task 15: the README picker screenshot must be cropped to the picker only — the headless bar shows the real Wi-Fi name. Never commit a capture containing the bar's network item unless nmcli/iw are stubbed.
- Task 13: fix round 1 dispatched to original implementer (FIX_BASE 85c8802)
- Task 13: fix round 1/5 (1 addressed, 0 open — Escape's restore made final via a model flag; commits 85c8802..54f2228)
- Task 13: minor (deferred): model test down_in_the_escape_frame_ends_on_the_original calls frame(true, 1, None), which production never does (it makes two calls); no test covers the logic/ui wiring in ui.rs.
- Task 13: complete (commits 0ff4cc5..54f2228, review clean after 1 fix round)
- Task 14: split by ruling into 14a (capture + findings, no fixes), controller rulings on D1/D2 with the evidence, then 14b (fixes + re-capture + whole-repo check) — the pass is too large for one context and the two design questions need evidence first.
- Task 14a: done (opus; no source changes, no commits). Findings file: task-14a-findings.md (14 findings: 6 app, 4 crate, 4 design). Live switch worked in every app; open bar menu and hover preview repaint; theme-panel close-on-blur, toggle script and Escape work; fantical's 50 ignored headless tests pass; egui 0.38 text/icons look normal in the three upgraded apps. Helper scripts + captures: /tmp/claude-1000/s/573654115157/scratchpad/t14/ (start.sh, env.sh, stop.sh). Cleanup verified by the agent; worktree clean.
- Ruling R15 (closes D1): no "inset" role. Evidence: one darkening step is invisible on dark schemes and too strong on light; only weather's night shading needs a direction and t.dark fixes it; fields get an outline instead (finding 13).
- Ruling R16 (closes D2): a helper at the call sites, `Palette::on(fill, colour)`, stepping toward base07 — a stricter floor everywhere would change 263 of 330 role colours including Gruvbox red and dim on the default — costs a new method and call-site edits in ~8 apps.
- Ruling R17: Palette gains one public role `strong` = base07 (the helper's far end; also egui's strong text, which was stock white/black) — adds a name to the vocabulary Matt approved; it is a plain base16 slot — tell Matt.
- Ruling R18 (finding 5, 6, 3): rustop_theme::visuals sets widget fg strokes, open-widget fills, the text cursor, weak text and the selection stroke from the palette.
- Ruling R19 (finding 9): weather's 301+ AQI band uses `red` like the 151–200 band; base16 brown reads milder than red in Gruvbox — the word names the band — tell Matt.
- Ruling R20 (finding 13): plain unfocused text fields in blueferry, wifi-panel, weather and activity-monitor get fantical's 1 px `raised` outline, since fields and buttons now share a fill.
- Ruling R21 (finding 11): woodhouse SCRIM stays as it is — the spec says it stays a fixed dark veil; it is near-black on every scheme. Ledgered as a note.
- Ruling R22 (finding 14): fantical's user-supplied calendar stripe colours are left alone (pre-existing behaviour).
- Task 14b: dispatched (BASE 54f2228, implementer opus): findings 1–8, 10, 12, 13 + whole-repo check.
- Task 14b: implementer DONE_WITH_CONCERNS (4432bf1, b5b5426, then 13 app commits d2827f9..4c03de5). make -k test: 953 passed, 0 failed, 68 ignored; make -k build exit 0. A–K done; G partly (past night equals coming night on dark schemes). Concerns: (1) weather past-night veil; (2) activity-monitor low CPU on a hovered/selected row shows a bg-coloured box, and the scale jumps on solarized-light/atelier-cave; (3) stock greys remain in hover/active/window outlines (bg_stroke); (4) sway-widget/assets/theme.rs still holds Mocha constants (→ Task 15); (5) pressed buttons, ticked checkboxes, fantical settings/details, dying rows, power-button failed row not seen. Controller viewed activity-monitor gruvbox loadsel capture: fine. Review dispatched (opus).
- Task 14b: review (opus) → Needs fixes. Important 1: activity-monitor dying rows draw the CPU number with t.on(cpu_fill, t.dim), as low as 1.71 on light Gruvbox (on() has no guarantee against a red fill). Important 2: weather past night equals coming night on dark schemes (ruling G's "distinguishable from both").
- Ruling R23 (replaces part of ruling D): the CPU cell blends over the row's own fill, ink and adjustment judged against that, so no bg-coloured box appears on hovered/selected rows — more code in one helper; tested over 33 schemes × 3 fills × 0..=100 × resting/dying.
- Ruling R24 (Important 2 / concern 1): weather past night on dark schemes accepted as is; the now-line and faded curve/grid mark the past — tell Matt.
- Ruling R25 (gap in ruling B): visuals take hovered/active/open bg_stroke and window_stroke from the scheme (dim, strong, raised, raised).
- Task 14b: minor (deferred): activity-monitor tree guides are `raised` and vanish on a selected row (not text).
- Task 14b: ⚠️ fantical's ignored desktop suite not re-run after input_job changed; pressed buttons, power-button failed row, switched-off radio never seen on screen → final review / Matt.
- Task 14b: fix round 1 dispatched to original implementer (FIX_BASE 4c03de5)
- Task 14b: fix round 1/5 (4 addressed, 0 open — dying-row ink, CPU cell over the row fill, outlines from the scheme, on() doc; commits 4c03de5..c529308). make -k test: 952 passed, 0 failed, 68 ignored (two CPU tests merged into one; re-reviewer confirmed nothing unpinned).
- Task 14: complete (commits 54f2228..c529308; 14a findings + 14b fixes; review clean after 1 fix round)
- Task 15: dispatched (BASE c529308, implementer sonnet)
- Task 15: implementer DONE (5982e5c, 16 files). Controller viewed the published screenshot. Review dispatched (sonnet).
- Task 15: ⚠️ template compile rests on the implementer's scratch-crate build; 5 s retry not run; accepted.
- Task 15: minor (deferred): README "Themes > Readability" sentence is slightly stronger than the code (dim is always a blend; surface/raised are adjusted too; guarantee holds on bg/surface/raised only).
- Task 15: minor (deferred): sway-widget/SKILL.md "calls follow instead, or fonts and follow" is unclear; "an app that loads its own fonts calls follow instead of init" is enough.
- Task 15: complete (commits c529308..5982e5c, review clean)
- All 15 tasks complete. Final whole-branch review next (MERGE_BASE c7e656e).
- Final review (fable, c7e656e..5982e5c): ready to merge WITH FIXES; no Critical. Important: I1 live-desktop rule missing from statusbar/AGENTS.md (headless has its own XDG_RUNTIME_DIR but not XDG_STATE_HOME); I2 no size cap on user scheme files read under the palette lock; I3 README lacks "re-apply after editing a scheme"; I4 three roles unpinned by tests. Would reverse no ruling. Merge: one conflict, woodhouse/src/theme.rs (take main's file, delete palette constants and the Visuals block, keep the branch's doc comments, rebuild and test woodhouse).
- Final review triage of deferred minors: must-fix none; should-fix list folded into the fix wave (final-fix-list.md, I1–I4 + M1–M13); "can stay" items listed there under "Not in this pass".
- Ruling R26: delete rustop-theme's unused public `set`, `set_in` and `find` (no caller outside the crate's tests; themed validates and calls write_id itself) — the spec's public surface listed `set`; noted in the spec's build-changes section — costs nothing at run time.
- Ruling R27: woodhouse's theme::apply is not renamed to `fonts` on this branch — it would widen the one merge conflict with main.
- Final fix wave: dispatched (FIX_BASE 5982e5c, one implementer, opus)
- Final fix wave: implementer DONE (b423cfa..28c5515, 9 commits): I1–I4, M1–M13 all done; make -k test 953 passed, 0 failed, 68 ignored; make -k build exit 0. Concern: M5 gave swap_color, notifications_label (statusbar) and hl_job (woodhouse) a &Palette parameter. Scoped re-review dispatched (opus).
- Final fix wave: scoped re-review (opus): all 17 items ADDRESSED, no new breakage; M5's &Palette parameters judged signature-only. No second wave.
- Final wave: minor (parked for Matt): theme-panel on_exit joins the worker but never drains its last answers, so an error reply to the final pick or to Escape's restore is lost while closing.
- Final wave: minor (parked for Matt): statusbar/AGENTS.md's copy-paste command block lacks the two exports the new bullet requires.
- Final wave: minor (parked for Matt): statusbar has 3 clippy warnings on lines this branch did not change (tray.rs:153, ui.rs:425, wl/menu.rs:111).
- Controller final verification: running make -k build and make -k test in the worktree with scratch XDG dirs.
- Controller final verification on 28c5515: make -k build exit 0 (17 projects), make -k test exit 0: 953 passed, 0 failed, 68 ignored; no warnings. Real ~/.local/state/rustop absent; nothing left running.
- Finish note: the main checkout is now on another session's branch signal-panel (2 commits beyond main: a new signal-panel app with its own Catppuccin src/theme.rs, and a statusbar Signal item). Trial merges: with main → 1 conflict (woodhouse/src/theme.rs); with signal-panel → 2 (README.md, woodhouse/src/theme.rs). signal-panel is not on rustop-theme.
