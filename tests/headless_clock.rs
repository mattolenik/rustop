//! Time and idle, on the private sway of `scripts/test-headless`.
//! Case ids (T1, T2) are those of docs/superpowers/specs/2026-12-20-headless-sway-tests-design.md.

mod headless;

use headless::*;
use std::path::Path;
use std::time::{Duration, Instant};

const SEC: Duration = Duration::from_secs(1);

/// Waits until the opening sync has ended.
fn opening_sync_done(w: &World) {
    wait_until("the opening sync to end", 5 * SEC, || w.calls().first().is_some_and(|c| c.exit.is_some()));
}

/// Lets the app finish what it is doing (starting up, the reload after the sync, a new
/// size): returns once it has used no CPU for half a second.
fn go_quiet(app: &App) {
    wait_until("the app to go quiet for half a second", 5 * SEC, || {
        let ticks = app.cpu_ticks();
        !eventually(SEC / 2, || app.cpu_ticks() != ticks)
    });
}

/// The CPU ticks (1/100 s) the app uses in 10 s of nothing happening.
fn idle_ticks(app: &App) -> u64 {
    go_quiet(app);
    let before = app.cpu_ticks();
    std::thread::sleep(10 * SEC); // asserting that nothing happens
    app.cpu_ticks() - before
}

/// T1: the popup uses no CPU when idle, with the midnight timer armed; floating and
/// focused, then detached and unfocused.
#[test]
#[ignore = "needs scripts/test-headless"]
fn t1_idle_uses_no_cpu() {
    let w = World::new("t1");
    w.calendar("a", "A");
    w.event("a", "e", "Today", now().date().and_hms_opt(12, 0, 0).unwrap(), 60);
    // Without it the seat has no keyboard between input calls, and the app would count as
    // unfocused in both halves.
    let _keyboard = hold_keyboard(&w);
    click(at::FILLER); // park the pointer: left on one of the popup's buttons it brings up a tooltip
    let app = w.open();
    opening_sync_done(&w);
    let used = idle_ticks(&app);
    assert!(used <= 1, "floating and focused: {used} CPU ticks in 10 s");

    click(at::DETACH);
    wait_until("the window to be tiled", 3 * SEC, || app.window().is_some_and(|win| !win.floating));
    click(at::FILLER);
    wait_until("the window to lose focus", 2 * SEC, || app.window().is_some_and(|win| !win.focused));
    let used = idle_ticks(&app);
    assert!(used <= 1, "detached and unfocused: {used} CPU ticks in 10 s");
}

/// T2: "today" moves at midnight with no input. The app's clock is faked from outside
/// with libfaketime; without it the case is skipped.
#[test]
#[ignore = "needs scripts/test-headless"]
fn t2_today_moves_at_midnight() {
    const LIB: &str = "/usr/lib/faketime/libfaketime.so.1";
    if !Path::new(LIB).exists() {
        println!("skipped: install libfaketime");
        return;
    }
    let w = World::new("t2");
    w.calendar("a", "A");
    // What `faketime -f '@… 23:59:45' fantical` sets, without the wrapper: it forks, so
    // the window would belong to another process than the one started here. The clock
    // starts at that local time and runs on at normal speed.
    click(at::FILLER); // park the pointer off the popup
    let mut cmd = w.command(Path::new(BIN));
    cmd.env("LD_PRELOAD", LIB).env("FAKETIME", format!("@{} 23:59:45", now().date()));
    let app = w.start(cmd);
    let started = Instant::now(); // the app's clock passes midnight 15 s after its start
    opening_sync_done(&w);
    go_quiet(&app); // starting up costs about half a second of CPU
    let (column, row) = today_cell().expect("today's circle in the grid");
    let next = if column == 6 { (0, row + 1) } else { (column + 1, row) };
    let ticks = app.cpu_ticks();
    // Touching nothing: the probe only takes screenshots.
    wait_until("today's circle to move to the next cell within 25 s", (25 * SEC).saturating_sub(started.elapsed()), || {
        today_cell() == Some(next)
    });
    std::thread::sleep((25 * SEC).saturating_sub(started.elapsed())); // asserting no busy loop after midnight either
    let used = app.cpu_ticks() - ticks;
    assert!(used <= 5, "{used} CPU ticks while waiting for midnight");
}
