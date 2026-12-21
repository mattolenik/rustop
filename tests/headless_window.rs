//! Window, focus and the two sway scripts, on the private sway of `scripts/test-headless`.
//! Case ids (W1…) are those of docs/superpowers/specs/2026-12-20-headless-sway-tests-design.md.

mod headless;

use headless::*;
use std::path::Path;
use std::time::{Duration, Instant};

const SEC: Duration = Duration::from_secs(1);

/// W1: the popup opens as a floating 380x640 window and takes focus.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w1_opens_floating_and_focused() {
    let w = World::new("w1");
    let started = Instant::now();
    let app = w.open();
    // Polled, not read once: for a few ms after the window appears the tree can show
    // 382x642 (seen in 4 of 15 opens), before the rule's 380x640.
    let want = |win: Option<Win>| win.is_some_and(|w| w.floating && w.focused && (w.width, w.height) == (380, 640));
    assert!(
        eventually((2 * SEC).saturating_sub(started.elapsed()), || want(app.window())),
        "not floating, focused and 380x640 within 2 s: {:?}",
        app.window()
    );
    assert!(!app.stderr().contains("panicked"), "{}", app.stderr());
}

/// W2: `fantical-toggle` closes an open popup, and the next toggle opens one again.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w2_toggle_closes_then_reopens() {
    let w = World::new("w2");
    let app = w.open();
    w.toggle();
    wait_until("window and process gone after the 2nd toggle", 2 * SEC, || app.window().is_none() && !app.alive());
    assert_eq!(windows(), [], "no fantical window should be left");
    // The 3rd toggle; `open` panics if no window comes (the lock was not released).
    let again = w.open();
    assert!(again.window().is_some());
}

/// W3: only one copy runs.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w3_second_copy_exits_at_once() {
    let w = World::new("w3");
    let _app = w.open();
    let mut second = w.command(Path::new(BIN)).spawn().unwrap();
    let in_time = eventually(SEC, || second.try_wait().unwrap().is_some());
    if !in_time {
        let _ = second.kill();
    }
    let status = second.wait().unwrap();
    assert!(in_time && status.success(), "the 2nd copy should exit 0 within 1 s; in time: {in_time}, {status}");
    assert_eq!(windows().len(), 1);
}

/// W4: Escape clears the text first, and closes the popup only when the field is empty.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w4_escape_clears_then_closes() {
    let w = World::new("w4");
    let app = w.open();
    type_text("abc");
    key("escape");
    holds_for("the popup stays open after the 1st Escape", SEC / 2, || app.window().is_some());
    key("escape");
    wait_until("the popup to close after the 2nd Escape", 2 * SEC, || app.window().is_none());
}

/// W5: Escape leaves the details card before anything else.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w5_escape_leaves_the_details_card_first() {
    let w = World::new("w5");
    w.calendar("a", "Home");
    w.event("a", "w5", "Dentist", now().date().and_hms_opt(12, 0, 0).unwrap(), 60);
    let app = w.open();
    // The list is reloaded when the opening sync ends; only then is it at rest.
    wait_until("the opening sync to end", 5 * SEC, || w.calls().first().is_some_and(|c| c.exit.is_some()));
    let plain = list_hash();
    key("down");
    // The baseline is the list with its first row highlighted: that is what Escape goes back to.
    wait_until("the first row to be highlighted", 2 * SEC, || list_hash() != plain);
    let list = list_hash();
    key("enter");
    wait_until("the details card to cover the list", 2 * SEC, || list_hash() != list);
    key("escape");
    wait_until("the list again, in a window that is still open", 2 * SEC, || app.window().is_some() && list_hash() == list);
    holds_for("the popup stays open after that Escape", SEC / 2, || app.window().is_some());
}

/// W6: when sway moves focus on click only, clicking another window closes the popup.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w6_click_elsewhere_closes_with_click_to_focus() {
    let w = World::new("w6");
    w.click_to_focus(true);
    let app = w.open();
    // Without it the case proves nothing: WayVNC's keyboard leaves the seat when a click
    // (or key) call ends, which the app takes for a lost focus wherever the click went.
    let _keyboard = hold_keyboard(&w);
    click(at::FILLER);
    wait_until("the popup to close after a click on the filler", SEC, || app.window().is_none() && !app.alive());
}

/// W7: when focus follows the pointer, losing focus leaves the popup open.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w7_click_elsewhere_keeps_it_without_click_to_focus() {
    let w = World::new("w7");
    w.click_to_focus(false);
    let app = w.open();
    click(at::FILLER);
    // Without this the case would pass on a click that moved no focus at all.
    wait_until("the popup to lose focus", SEC, || app.window().is_some_and(|w| !w.focused));
    holds_for("the popup stays open, unfocused", SEC, || app.window().is_some_and(|w| !w.focused));
}

/// W8: a focus blip shorter than the 150 ms grace (`sway_focus::BLUR_GRACE`) does not close the popup.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w8_a_focus_blip_does_not_close() {
    let w = World::new("w8");
    w.click_to_focus(true);
    let mut cmd = w.command(Path::new(BIN));
    // libwayland then logs every event the app is sent to its stderr: the only way to
    // see, from outside, that it was told about the blip.
    cmd.env("WAYLAND_DEBUG", "1");
    let app = w.start(cmd);
    let _keyboard = hold_keyboard(&w);
    let told = |event: &str| app.stderr().lines().filter(|l| l.contains("wl_keyboard") && l.contains(event)).count();
    // A frame drawn after the enter: from here on the app knows it has focus, so a loss counts.
    wait_until("the app to draw a frame with the keyboard", 5 * SEC, || {
        let log = app.stderr();
        let lines: Vec<&str> = log.lines().collect();
        let enter = lines.iter().rposition(|l| l.contains("wl_keyboard") && l.contains(".enter("));
        enter.is_some_and(|i| lines[i..].iter().any(|l| l.contains(".commit()")))
    });
    let (away, back) = ("[app_id=\"Alacritty\"] focus", format!("[app_id=\"{APP_ID}\"] focus"));
    let open_and_focused = || app.window().is_some_and(|w| w.focused);

    // One sway command list: the app is sent the leave and the enter in the same instant.
    let leaves = told(".leave(");
    swaymsg(&w, &[&format!("{away}; {back}")]);
    wait_until("the app to be told it lost the keyboard", SEC, || told(".leave(") > leaves);
    holds_for("the popup stays open after a blip of no length", SEC, open_and_focused);

    // Two commands: focus is away for as long as starting the second swaymsg takes
    // (about 1 ms), and the app draws a frame without it.
    let leaves = told(".leave(");
    let started = Instant::now();
    swaymsg(&w, &[away]);
    swaymsg(&w, &[&back]);
    let blip = started.elapsed();
    assert!(blip < SEC / 10, "the desktop was too slow to make a blip: focus was away for up to {blip:?}");
    wait_until("the app to be told it lost the keyboard again", SEC, || told(".leave(") > leaves);
    holds_for("the popup stays open after a short blip", SEC, open_and_focused);
}

/// W9: detach turns the popup into the rightmost tiled column, 380 wide.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w9_detach_makes_the_right_column() {
    let w = World::new("w9");
    let app = w.open();
    let win = detach(&app, at::DETACH);
    assert!(!win.sticky, "still sticky: {win:?}");
    let columns = columns(&w);
    assert!(columns.len() > 1 && columns.last().unwrap() == &[APP_ID], "not the last column on its own: {columns:?}");
}

/// W10: a popup in the left half detaches to the left edge.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w10_detach_from_the_left_half_makes_the_left_column() {
    let w = World::new("w10");
    let app = w.open();
    let was = app.window().unwrap();
    swaymsg(&w, &[&format!("[app_id=\"{APP_ID}\"] move position 20 20")]);
    wait_until("the popup at x=20", 2 * SEC, || app.window().is_some_and(|w| w.x == 20));
    let win = detach(&app, (at::DETACH.0 - was.x + 20, at::DETACH.1));
    assert!(!win.sticky, "still sticky: {win:?}");
    let columns = columns(&w);
    assert!(columns.len() > 1 && columns[0] == [APP_ID], "not the first column on its own: {columns:?}");
}

/// W11: a detached window ignores Escape and blur; its close button works.
#[test]
#[ignore = "needs scripts/test-headless"]
fn w11_detached_ignores_escape_and_blur_but_closes_from_its_button() {
    let w = World::new("w11");
    w.click_to_focus(true);
    let app = w.open();
    let was = app.window().unwrap();
    let win = detach(&app, at::DETACH);
    // The script ends with the window focused, so the key goes to it.
    wait_until("the detached window to have the keyboard", 2 * SEC, || app.window().is_some_and(|w| w.focused));
    key("escape");
    holds_for("it stays open after Escape", SEC, || app.window().is_some());
    click(at::FILLER);
    wait_until("the detached window to lose focus", SEC, || app.window().is_some_and(|w| !w.focused));
    holds_for("it stays open, unfocused", SEC, || app.window().is_some_and(|w| !w.focused));
    // The close button keeps its place relative to the window's top right corner.
    click((win.x + win.width - (was.x + was.width - at::CLOSE.0), win.y + at::CLOSE.1 - was.y));
    wait_until("it to close from its close button", 2 * SEC, || app.window().is_none() && !app.alive());
}

// ---- helpers of this file --------------------------------------------------------

/// Clicks the popup's detach button and waits for `scripts/fantical-detach` to finish:
/// tiled and 380 wide (for a moment before its last resize the window is tiled but wider).
#[track_caller]
fn detach(app: &App, button: (i32, i32)) -> Win {
    click(button);
    let done = |w: Option<Win>| w.is_some_and(|w| !w.floating && w.width == 380);
    assert!(eventually(5 * SEC, || done(app.window())), "not tiled and 380 wide within 5 s of the detach click: {:?}", app.window());
    app.window().unwrap()
}

/// Keeps a keyboard in the desktop's seat for as long as the returned connection lives.
/// agent-desktop's input devices are WayVNC's, and WayVNC has them only while a VNC
/// client is connected: between two input calls the seat has no keyboard at all, and
/// sway tells the app nothing when focus moves. This is a client that just stays.
fn hold_keyboard(_guard: &World) -> std::os::unix::net::UnixStream {
    use std::io::{Read, Write};
    let socket = format!("{}/agent-desktop/vnc.sock", std::env::var("XDG_RUNTIME_DIR").unwrap());
    let vnc = std::os::unix::net::UnixStream::connect(&socket).unwrap_or_else(|e| panic!("{socket}: {e}"));
    vnc.set_read_timeout(Some(5 * SEC)).unwrap();
    let read = |n: usize| {
        let mut bytes = vec![0; n];
        (&vnc).read_exact(&mut bytes).expect("WayVNC's side of the handshake");
        bytes
    };
    // RFB 3.8: versions, security type 1 (none), a shared session, then the server's init and name.
    read(12);
    (&vnc).write_all(b"RFB 003.008\n").unwrap();
    let types = read(1)[0];
    read(types.into());
    (&vnc).write_all(&[1]).unwrap();
    assert_eq!(read(4), [0; 4], "WayVNC refused the connection");
    (&vnc).write_all(&[1]).unwrap();
    let init = read(24);
    read(u32::from_be_bytes(init[20..24].try_into().unwrap()) as usize);
    vnc
}

/// One sway command on the private desktop. It takes a `World` because `World::new`
/// is the guard: the environment has been checked to name that desktop.
fn swaymsg(_guard: &World, args: &[&str]) -> Vec<u8> {
    let out = std::process::Command::new("/usr/bin/swaymsg").args(args).output().unwrap();
    assert!(out.status.success(), "swaymsg {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

/// The columns (top-level nodes) of the workspace that holds the popup, left to right,
/// each as the app ids of the windows in it.
fn columns(w: &World) -> Vec<Vec<String>> {
    fn find<'a>(n: &'a serde_json::Value, keep: &dyn Fn(&serde_json::Value) -> bool, out: &mut Vec<&'a serde_json::Value>) {
        if keep(n) {
            out.push(n);
        }
        for kid in n["nodes"].as_array().into_iter().flatten() {
            find(kid, keep, out);
        }
    }
    let leaves = |n: &serde_json::Value| {
        let mut out = Vec::new();
        find(n, &|n| n["app_id"].is_string(), &mut out);
        out.iter().map(|n| n["app_id"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    let tree: serde_json::Value = serde_json::from_slice(&swaymsg(w, &["-t", "get_tree"])).expect("sway's tree");
    let mut workspaces = Vec::new();
    find(&tree, &|n| n["type"] == "workspace", &mut workspaces);
    let ours = workspaces.into_iter().find(|ws| leaves(ws).iter().any(|id| id == APP_ID));
    ours.map(|ws| ws["nodes"].as_array().unwrap().iter().map(leaves).collect()).unwrap_or_default()
}
