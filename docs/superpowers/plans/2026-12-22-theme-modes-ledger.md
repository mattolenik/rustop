# SDD ledger — plan: /home/matt/widgets/rustop/docs/superpowers/plans/2026-12-22-theme-modes.md

Spec: /home/matt/widgets/rustop/docs/superpowers/specs/2026-12-22-theme-modes-design.md (builds on 2026-12-22-theme-system-design.md, milestone 1, merged)
Worktree: /home/matt/widgets/rustop/.worktrees/theme-modes (branch theme-modes, base a9ade69 = main at start)
Workspace files: constraints.md, implementer-contract.md, reviewer-contract.md, rereview-contract.md, final-reviewer-contract.md
Skill dir: /home/matt/.claude/plugins/cache/claude-plugins-official/superpowers/7.0.2/skills/subagent-driven-development
Mode: subagent-driven (Matt, 2026-12-22). No push, no merge without asking. Milestone 1's ledger: /home/matt/widgets/rustop/docs/superpowers/plans/2026-12-22-theme-system-ledger.md

## Setup rulings
- Ruling: worktree + branch as the plan says; the main checkout is shared with another session — none.
- Ruling: spec and plan stay untracked in the main checkout, as in milestone 1.

## Pre-flight scan
| Pair / task | Produces vs consumes | Finding |
|---|---|---|
| T1→T5,T7,T8 | where the .portal file goes; working config text; fall-through | agree; T1's report file is the hand-over |
| T2→T3 | group, DEFAULT_LIGHT_ID, Scheme | agree |
| T2→T6 | themes, Theme | agree |
| T3→T4 | Choice, effective, the daemon's state | the brief never names the one function that puts a scheme into effect → ruling R1 |
| T3→T6 | proto Request::Choose, State | agree (the picker's own Mode enum maps to proto's strings) |
| T4→T5 | "publish from where the saved file is written" | covered by R1 |
| T3 self | tests vs code | agree; day_by_clock is a stand-in T4 replaces |
| T4 self | fake weatherd "sunset three seconds away" vs weatherd's minute-resolution local times | → ruling R2 |
| T5 self | spawned themed would run the real gsettings | → ruling R3 (in constraints.md) |
| T6 self | model tests vs view | agree |
| T7 self | sunset 20 s away | R2 applies |
| T2, T8 self | | agree |

- Ruling R1: Task 3 gives the daemon one internal function that puts the effective scheme into effect (saves the choice, rewrites the saved-choice file, later publishes); requests, Task 4's scheduler and Task 5's publish all go through it — one place — none.
- Ruling R2: a fake weatherd expresses "sunset N seconds from now" through `utc_offset_seconds`: sunrise/sunset strings are whole minutes, and unix = local − offset, so the offset absorbs the seconds — tests stay fast and exact — none.
- Ruling R3: every spawned or hand-run themed has a stub `gsettings` first on PATH and a private or nonexistent bus address — the real settings and the real bus name must never be reached — none.

## Tasks
- Task 1: dispatched (BASE a9ade69, implementer opus; no commits expected)
- Task 1: DONE (opus; no commits by design; no code review: nothing to review). Report: task-1-report.md; helper scripts and the stand-in backend in /tmp/claude-1000/s/573654115157/scratchpad/portal/ (may be cleared by a reboot). Controller checked: the real portal processes (pids 1513, 1573, 1611) untouched; nothing of the task left running; worktree clean. Spec updated with a "What the plan's first task proved" section.
- Task 1 facts: rustop.portal goes in ~/.local/share/xdg-desktop-portal/portals/; restart only xdg-desktop-portal; fall-through holds for Read/ReadOne/ReadAll; SettingChanged re-emitted; backend listed-but-absent falls through in ms.
- Ruling R4: themed exports its D-Bus object before requesting the name and answers Read/ReadAll/version from a held value without taking any lock that a slow operation holds — the portal reads `version` at its own start and blocks 25 s on a silent name owner — carried into Task 5.
- Ruling R5: after acquiring the name themed emits SettingChanged for both keys once — the portal announces nothing when a backend appears — carried into Task 5.
- Ruling R6: themed/portal/sway-portals.conf is the full copy of the system file plus the Settings line (works on older portal versions too), although a two-line file suffices on 1.22.2 — carried into Tasks 5 and 8.
- Ruling R7: gtk's own color-scheme signals reaching apps is accepted (themed sets GNOME's key itself, so they agree; a third program changing the key is outside scope).
- Task 1: complete (no commits)
- Task 2: dispatched (BASE a9ade69, implementer sonnet)
- Task 2: implementer DONE_WITH_CONCERNS (ce88da9; 38 passed). Concern (observation): rustop-theme/src/chrome.rs, another session's file, is not rustfmt-clean, so `cargo fmt --check` fails for the crate. Ruling R8: the fmt requirement applies to the files a task touches (rustfmt --check <file>), not to files of other work — none. Review dispatched (sonnet).
- Task 2: minor (deferred): a user scheme name with a bracketed or dashed mode word tidies oddly ("Foo (Dark)" → "Foo ()", "Foo - Dark" → "Foo -"); no built-in affected.
- Task 2: minor (deferred): the user-override test asserts only the count (19); it should pin that both gruvbox-*-medium become single themes, and test a same-kind override staying paired.
- Task 2: complete (commits a9ade69..ce88da9, review clean)
- Task 3: dispatched (BASE ce88da9, implementer sonnet)
- Task 3: implementer DONE (a5f661f; 22 lib + 9 daemon tests, five clean runs). put_into_effect(choice_path, saved, all, &choice, day) in themed/src/daemon.rs is the one path. Notes: a failed saved-file write after the choice file is saved leaves the new choice kept; ensure_valid returns Result<State, String>; start-up always rewrites the saved file. theme-panel does not compile until Task 6 (expected). Controller checked: real themed active, real state untouched. Review dispatched (opus).
- Task 3: review (opus): Approved, no Critical/Important. ⚠️ test runs are report-only; accepted.
- Ruling R9 (Task 3 minor 1, spec conflict): when a pick must be repaired and the default for that pick is itself of the wrong kind (a user file overriding gruvbox-dark-medium with light colours), fall back to the first scheme of the right kind by name; "a pick is always of its kind" wins — done in Task 4's dispatch — costs a few lines.
- Ruling R10 (Task 3 minor 3, plan-mandated): a failed write at start-up is logged once and themed carries on (binds, READY=1) instead of exiting; milestone 1 promised a themed that starts whenever it can — done in Task 4's dispatch — a read-only state folder then gives a themed whose requests fail, not a restart loop.
- Task 3 carry-overs into Task 4: call tzset() before localtime_r (a zone change is otherwise never noticed); publish only on Ok and never treat `get` as proof of what is on screen; replace concurrent_sets_all_succeed with two threads sending different full `choose` requests and a check that the files match one of them; remove or re-aim the dead test get_after_a_bad_hand_edit_reports_the_default.
- Task 3 carry-over into Task 5: set XDG_DATA_HOME on the tests' child environment.
- Task 3: minor (deferred): a failed second write leaves the new choice saved while the client gets an error (tiny window; repaired by the next accepted request or start).
- Task 3: minor (deferred): a picked user scheme whose file is missing or half-saved during any accepted request is permanently replaced by the default; if its colours change kind while in effect, `get` reports the default until the next accepted request.
- Task 3: minor (deferred): a start-up write failure is logged twice (daemon and main).
- Task 3: complete (commits ce88da9..a5f661f, review clean)
- Task 4: dispatched (BASE a5f661f, implementer opus: timer, threads and clock handling)
- Task 4: implementer DONE_WITH_CONCERNS (1325d80 kind-safe repair, be28015 tests, 047ea90 start with unwritable state, 2d89937 auto; 36 lib + 14 daemon tests, five clean runs; idle 0 over 10 s in auto).
- Ruling R11 (Task 4 concern 1): the scheduler keeps the last good weatherd reply and uses it when weatherd is away; the clock fallback only when no kept data covers today; `no place set` clears it — weatherd's reply holds several days, so one missed ask should not move the desktop onto 07:00/19:00 — implementer resumed for one more commit before review.
- Task 4 accepted as they stand: no test sets the machine clock (ClockChanged takes the same path as a wake-up); a failed write at a sunrise/sunset is not retried until the next change or request; the DST-morning hour in the clock fallback (shortcut comment).
- Carry into Task 5: the publish spot at the end of put_into_effect runs with WRITING held, so publishing must hand off without waiting; a start-up whose write failed never reaches it.
- Task 4: R11 done (3afe330; 39 lib + 15 daemon tests, five clean runs). Notes: the clock rule takes over one day before kept data ends (~5 days without weatherd); the kept reply is in memory only. Controller checked: real themed and weatherd active, real state untouched, nothing left running. Review dispatched (opus).
- Task 4: review (opus) → Needs fixes. Important 1: an ok:true weatherd reply with unusable sun times keeps the old reply instead of using the clock (a place moved into polar night keeps the old place's sun for ~5 days); a test asserts the wrong behaviour. No spin, deadlock or unbounded wait found; timerfd handling and time arithmetic checked by hand.
- Ruling R12 (clarifies R11): kept data covers weatherd being away or not ready only; an ok:true reply with unusable sun times clears it, like `no place set`.
- Task 4: minor (deferred): the last kept day is not used (needs a tomorrow entry), so the clock takes over a day early after ~5 days without weatherd.
- Task 4: minor (deferred): a timerfd_create failure stops themed before READY=1 although light and dark need no timer.
- Task 4: minor (deferred): a failed write at sunrise/sunset is not retried (day is updated before the write); restoring the old day on failure would let a later wake-up repair it.
- Task 4: minor (deferred): each queued Day message asks weatherd again; with a hung weatherd several quick `choose`s into auto can exceed the client's 5 s limit (the write still happens).
- Task 4: minor (deferred): one UTC offset for both days in the clock fallback (spring-forward morning switches at 08:00; shortcut comment).
- Task 4: ⚠️ behaviour on a real clock step or suspend verified by reading only.
- Task 4: fix round 1 dispatched to original implementer (FIX_BASE 3afe330)
- Task 4: fix round 1/5 (1 addressed, 0 open — ok:true with unusable sun times clears kept data; commits 3afe330..c6ccc40). 40 lib + 15 daemon tests.
- Task 4: minor (deferred): the doc comment on sun::newest does not say that other ok:false errors keep the kept reply, and no test feeds one in.
- Task 4: complete (commits a5f661f..c6ccc40, review clean after 1 fix round)
- Task 5: dispatched (BASE c6ccc40, implementer opus)
- Task 5: implementer DONE (a693905; 43 lib + 17 daemon + 8 portal tests, five clean runs; no CPU or wake-ups over 17 s with a private bus). zbus adds 61 packages; release binary 1.2 → 4.5 MB. put_into_effect is now a method of Daemon. Controller checked the real desktop afterwards: gsettings still 'prefer-dark', the real portal still answers 1, the rustop name is not on the session bus, real themed active, state untouched, no .portal file under ~/.local/share, real portal processes unchanged (1513, 1573, 1611), nothing left running.
- Task 5 finding for Matt (outside this plan): zbus's default connection starts a `blocking` thread that wakes twice a second for ever; themed avoids it by opening the bus socket itself. notifications and statusbar use zbus too and may wake the same way (not measured, not touched).
- Task 5 notes: a bus that drops later is logged at the next change, not when it drops; themed has no strip = true.
- Task 5: review dispatched (opus)
- Task 5: review (opus) → Needs fixes. Important 1: after a failed start-up write the published value follows the intended scheme, not the saved file the apps read, so the desktop can be told light while apps show dark. D-Bus surface, reply shapes, ordering, the own-socket workaround, test isolation all confirmed sound; no way found to hang the portal or answer emptily.
- Ruling R13: at start, what is published is the scheme the saved-choice file names (resolved as the apps resolve it), not the intended scheme — the anti-goal "never tell the desktop light while showing dark" — none.
- Task 5: minor (deferred): the taken-name and no-bus tests do not check for the one required log line.
- Task 5: minor (deferred): "a gsettings failure is logged once per run" has no test (a stub that exits 1 across two mode changes).
- Task 5: ⚠️ dbus-broker and a real portal in front of the backend not exercised → Task 7 covers a real portal on a private dbus-daemon; dbus-broker remains unverified until Matt installs.
- Task 5: fix round 1 dispatched to original implementer (FIX_BASE a693905)
- Task 5: fix round 1/5 (1 addressed, 0 open — start-up publish follows the saved file; commits a693905..b8743f9). 43 lib + 18 daemon + 8 portal tests. Controller re-checked the real desktop: untouched.
- Task 5: minor (deferred): the two read-only-folder tests have no guard for running as root (one fails loudly there, the older one may pass without testing the failure).
- Task 5: minor (deferred): the saved-id resolution rule exists in both rustop-theme (palette_for, private) and themed (drive); a change to one must be made in the other.
- Task 5: complete (commits c6ccc40..b8743f9, review clean after 1 fix round)
- Task 6: dispatched (BASE b8743f9, implementer opus)
- Task 6: implementer DONE (602b00b; 21 tests; clippy/rustfmt clean; every requested view captured; idle 0 over 10 s; size still 400x640 with 9 px chips). Model additions beyond the brief: Model::new accepts None, mode(), lose(), aim(). Notes: the accent outline is muted in schemes with a greyish blue; nothing on screen says a strip is clickable (README, Task 8); a request timeout while themed keeps running leaves the picker offline until the saved file changes or it is reopened. Controller viewed 06-mixed-dark.png: switch, three groups, two half checks with outlined strips, dock and close buttons all present. Real themed and state untouched. Review dispatched (opus).
- Task 6: review (opus): Approved, no Critical/Important. Ordering, Escape, offline, refusal, detached, keyboard reach and repaint paths traced through the picker, themed and egui 0.38.1.
- Ruling R14: four of the review's minors are fixed in Task 7's dispatch, since they are cheap and Matt will meet them at once: (1) Space, L and D act on a key press only, not on key repeat, and (2) not with a modifier held; (3) the keyboard highlight gets a mark that the hover fill does not hide or outrank; (4) a strip shows it can be clicked on its own (pointing-hand cursor on hover) — small UI changes — none.
- Task 6: minor (deferred): any I/O error, a timeout included, shows "themed isn't running" and drops the known state until recovery.
- Task 6: minor (deferred, Matt's call on looks): the accent outline on a picked strip is muted in greyish-blue schemes.
- Task 6: ⚠️ screen-reader labels and close-on-click-away not exercised; idle CPU figure is the implementer's.
- Task 6: complete (commits b8743f9..602b00b, review clean)
- Task 7: dispatched (BASE 602b00b, implementer opus)
- Task 7: implementer DONE_WITH_CONCERNS (8badaa6 picker rulings R14; no themed fixes needed). End to end on a private stack with the real themed: portal reads correct in both start orders (portal start 33–36 ms); themed stopped → gtk answers in 3 ms, font-name keeps answering; started again → used at once, SettingChanged for both keys; automatic switch with no input 0.8 ms after the fake sunset (portal 2→1, dark accent, both signals, gsettings stub, bar/popup/picker repainted); mixed pick switch works; no themed thread ran in 15 s idle; Part A verified on screen. make -k build / test exit 0: 1046 passed, 0 failed, 68 ignored.
- Task 7 concern 1, investigated by the controller: Matt's real ~/.local/state/rustop/theme was rewritten at 18:28:24 with the same content. Evidence it was not this work: the real folder holds no `choice` file (a worktree themed writing there would create one), the real themed is the milestone 1 binary (pid 418457, up since 16:08) which rewrites on any `set`, and the worktree's picker only sends `choose`, which that binary refuses. So a milestone 1 client sent `set atelier-cave` to the real socket: Matt's installed picker or another session. Cause unproven; tell Matt.
- Task 7 concern 2: the agent ran one read-only `busctl --user status` on the real session bus after teardown, against the rule; it changed nothing.
- Task 7: minor (deferred): Enter still acts on key repeats (only matters in a detached picker with a row focused by Tab).
- Task 7: not run: dbus-broker, suspend, a real GTK or Qt app listening.
- Task 7: review dispatched (sonnet; the diff is the picker commit only)
- Task 7: review (sonnet): Approved, no Critical/Important. ⚠️ stated without shown output: Space held on a Tab-focused row and the Escape result on screen (covered by the unit test and egui's source), clippy/rustfmt, some teardown claims. Reviewer re-totalled the test log: 62 suites, 1046 passed, 0 failed, 68 ignored.
- Task 7: minor (deferred): a held Enter on a Tab-focused row in the detached picker sends a `choose` per repeat (same content each time); dropping repeated Enter in take_picks would fix it.
- Task 7: complete (commits 602b00b..8badaa6, review clean)
- Task 8: dispatched (BASE 8badaa6, implementer sonnet)
- Task 8: implementer DONE (ce6b8f5: four documents + screenshot). Docs follow the code where it differs from the spec: only Space/L/D act once when held; the 30 s retries happen only if themed starts in auto; a changed watched place is picked up at the next wake-up. themed/README's run-by-hand command now sets a dead bus address and GSETTINGS_BACKEND=memory. Controller viewed the published screenshot. Review dispatched (sonnet).
- Task 8: review (sonnet) → Needs fixes. Important: the README caption under the screenshot says "by day … by night" although the picture has Dark selected. Technical content, install steps and the run-by-hand command confirmed against the code.
- Task 8: three factual doc corrections folded into the same round (documentation accuracy, each a sentence): a user file can pair with a built-in (built-ins count towards "exactly two"); leaving and re-choosing auto also refreshes the sun times; `make test` needs dbus-daemon.
- Task 8: ⚠️ that libadwaita apps and browsers follow the settings is untested (the docs say so); portal behaviour rests on dbus-daemon.
- Task 8: fix round 1 dispatched to original implementer (FIX_BASE ce6b8f5)
- Task 8: fix round 1/5 (4 addressed, 0 open — caption, pairing with built-ins, forcing a sun refresh, dbus-daemon for tests; commits ce6b8f5..2bd168f)
- Task 8: complete (commits 8badaa6..2bd168f, review clean after 1 fix round)
- All 8 tasks complete. Final whole-branch review next.
- Final review (fable, a9ade69..2bd168f): READY TO MERGE, no must-fix. Should-fix: I1 README portal install block warns after the overwriting command and does not mention that restarting the portal ends a screen share or file dialog; I2 a new picker against the old daemon (between install and restart) says "themed isn't running"; I3 a failed gsettings run is not retried until the next light/dark flip. Minors: DST-morning sentence should cover weatherd's times too; docs say a repaired pick is "read as" its default but it is written back; zbus = "5" should be "5.19". Would reverse no ruling; asks Matt to confirm R11/R12 (kept sun data, a departure from the spec's text) and R6 (full-copy portal config shadows future system changes). Triage of deferred minors: none must be fixed; two covered by I2 and the repair sentence; "start-up failure logged twice" is stale (already fixed).
- Ruling R15 (final review I2): the picker shows "themed needs a restart" when themed answered with a reply it cannot read, and keeps "themed isn't running" for connect failures and timeouts; plus a README sentence — the first thing Matt will see after upgrading — small code change in proto.rs and the picker.
- Ruling R16 (final review I3): GNOME's setting is recorded as done only when gsettings succeeded, so the next publish retries; still logged once — departs from the spec's literal "logged once and ignored" — a failing gsettings is run on every publish.
- Final fix wave: dispatched (FIX_BASE 2bd168f, one implementer, opus): I1–I3, M1–M3 in final-fix-list.md
- Final fix wave: implementer DONE (37dffa3 themed, 6756c67 theme-panel, f69db69 docs): I1–I3, M1–M3 all done; install --backup=numbered used instead of -b; a connection closed with no reply stays "themed isn't running"; make -k test 1051 passed, 0 failed, 68 ignored; no Cargo.lock change. Controller re-checked the real desktop: untouched. Scoped re-review dispatched (opus).
- Final fix wave: scoped re-review (opus): all items ADDRESSED, no new Critical/Important breakage. Reviewer verified the install command's backup behaviour on dummy files in scratch and that zbus 5.19 is the true minimum (changelog + 5.16 source). No second wave.
- Final wave: minor (parked for Matt): in themed/tests/daemon.rs the doc comment "What `client` reads from the portal backend." now sits on the new test instead of on fn portal_value.
- Final wave: note: the sentence that a portal restart ends a running screen share or file dialog is a cautious warning, not verified on sway's backend; nobody has looked at the picker's "themed needs a restart" line on screen.
- Controller final verification: running make -k build and make -k test in the worktree with scratch XDG dirs and a dead bus address.
- Controller final verification on f69db69: make -k build exit 0, make -k test exit 0: 1051 passed, 0 failed, 68 ignored; no warnings. Real desktop untouched.
