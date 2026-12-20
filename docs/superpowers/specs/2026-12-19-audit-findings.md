# Audit findings (2026-12-19, after the dmenu removal)

Load assumed: one person, weeks of uptime, two sway sessions at once (`wayland-1`, `wayland-2`)
each with its own daemon, sharing `~/.local/state/woodhouse`. Each finding: what breaks, for whom.

## Must fix
1. **Bad ini line resets everything** (`config.rs:64-69`): one line without `=` makes rust-ini fail; every
   setting and snippet goes back to defaults, and `clipboard_days = 365` falling back to 30 deletes
   older clipboard entries at startup. An unreadable file does the same.
2. **Two daemons erase each other's history** (`history.rs:179-199`, `main.rs:55`): each rewrites all four
   history files from its own memory after every launch; same `*.tmp` names.
3. **Enter opens the wrong file** (`daemon.rs:267-270`): after typing, row 0 is a stale hit; when the new
   reply arrives the selection follows that stale row's key down the list.
4. **`clipboard_max_items = 0` keeps old entries** (`clipboard.rs:147-152`): `load` applies only the age
   limit; the count limit runs only when recording, which 0 turns off.

## Should fix
5. **Client-started daemon tied to the terminal** (`ctl.rs:45-49`): inherits its stderr, env, cwd and
   process group; Ctrl+C or closing it kills or breaks the daemon; apps get the terminal's PATH.
6. **Ctrl+V uncapped, no timeout** (`wl/keyboard.rs:44-46`, `wl/mod.rs:535-549`): a 50 MB paste freezes the
   launcher; a hung clipboard owner leaves a stuck thread and `wl-paste` per press.
7. **Alt+Tab hole on the wrong monitor** (`ui.rs:194-196`): the overlay maps on the pointer's output but
   the hole is checked against sway's focused output.
8. **`~/.` browses the wrong folder** (`files.rs:44-45`): `Path::file_name` drops a trailing `.`.
9. **Full tree fetch per sway event** (`sway/worker.rs:33-42`): bursts and title spam are processed one by
   one; falling behind may drop the connection, which exits the daemon.
10. **Unused usage keys grow forever** (`daemon.rs:473-507`, `history.rs`): `cmd:`/`snip:`/`sys:` are
    bumped but never read; nothing is ever dropped from `history.tsv`.
11. **Startup deletion untested** (`clipboard.rs:138-152`): dropping the pin or lock check passes all tests.
12. **Capture pool reallocates per live frame** (`wl/capture.rs:126-131`): idle buffers of other sizes
    are freed on every miss; windows of mixed sizes miss every frame.

## Nice to have
13. **A decode thread per image row passed** (`wl/mod.rs:290-297`).
14. **Every show uploads every cached thumbnail** (`wl/thumbs.rs:156-160`); the launcher draws one.
15. **Icon loading uncapped; app_id `/path` read as a file** (`ui.rs:61`, `icons.rs:46-47, 74-86`).
16. **Clipboard send threads can block forever** (`wl/clip.rs:290-296`).
17. **Control socket reads unbounded lines** (`ctl.rs:93`); idle connections keep a thread forever.
18. **Future timestamps freeze clipboard ages** (`clipboard.rs:147, 216`) after a clock correction.
19. **rust-ini** pulls 7 crates for ~20 lines of parsing, and its all-or-nothing error causes 1.
20. **Dead code:** `Effect::Show` payload, `Win.size`, `Conn::read_event`, `offer_mimes`/`kind_mimes`
    duplicate, stale `--` comment at `daemon.rs:476`.

Left-out minors, fixed alongside: tests leave files in `/tmp` (`watch.rs:250-255`, `lock.rs:35`); `fit`'s
"at most a quarter of the window" rule that `gl.rs:272-277` relies on has no test.
