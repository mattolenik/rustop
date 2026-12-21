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
