//! Shared helpers for the headless sway tests (`tests/headless_*.rs`).
//!
//! The tests run the real binary on the private sway that `scripts/test-headless`
//! starts. Each test builds a `World`: a throwaway home folder, calendars and lock
//! folder, with stand-in programs first in `PATH`. A passed test removes its world;
//! a failed one keeps it and prints where it is.
//!
//! ```text
//! world/
//!   home/.local/share/calendars/fastmail/<id>/{displayname,color,*.ics}
//!   home/.config/fantical/{hidden,default,readonly}   only when the test writes them
//!   run/                    the app's XDG_RUNTIME_DIR: the single-instance lock
//!   bin/{vdirsyncer,swaymsg,xdg-open}                 links to tests/shims, first in PATH
//!   sway-config             what the swaymsg shim answers to `get_config`
//!   scenario/<subcommand>   what the vdirsyncer stub does
//!   calls.log  opened.log  app-stderr.log  shots/
//! ```
//!
//! What a test looks at, in order of preference: sway's tree (`App::window`,
//! `windows`), files in the world, `World::calls`, the process table (`App::alive`,
//! `children`, `cpu_ticks`), `App::stderr`, and last the three pixel probes.
#![allow(dead_code)]

use chrono::{NaiveDateTime, TimeDelta, Timelike, Utc};
use std::hash::{Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const APP_ID: &str = "me.olenik.fantical";
/// The build under test.
pub const BIN: &str = env!("CARGO_BIN_EXE_fantical");
const REPO: &str = env!("CARGO_MANIFEST_DIR");

/// Click targets, in output pixels. They hold for the floating popup that
/// `scripts/test-headless`'s rule puts at (880, 20), 380x640 on the 1280x800 output.
pub mod at {
    /// Footer, second from the right: sync now.
    pub const SYNC_BUTTON: (i32, i32) = (1191, 631);
    /// Footer, rightmost: the calendar settings.
    pub const GEAR: (i32, i32) = (1231, 631);
    /// Top row, second from the right. Gone once detached.
    pub const DETACH: (i32, i32) = (1191, 48);
    /// Top row, rightmost.
    pub const CLOSE: (i32, i32) = (1231, 48);
    /// The filler window, well clear of the popup.
    pub const FILLER: (i32, i32) = (300, 400);
    /// "‹ Back", top left of the details card and of the settings.
    pub const BACK: (i32, i32) = (913, 43);
    /// The settings checkbox of the `index`th calendar (from 0, in folder-name order).
    pub const fn checkbox(index: i32) -> (i32, i32) {
        (900, 122 + 23 * index)
    }
    /// The settings' "Discover new calendars" button; it sits under the checkboxes,
    /// so its place depends on how many calendars the world has.
    pub const fn discover(calendars: i32) -> (i32, i32) {
        (980, 130 + 23 * calendars)
    }
}

// ---- the desktop -------------------------------------------------------------

/// The private desktop's (XDG_RUNTIME_DIR, WAYLAND_DISPLAY, SWAYSOCK). Panics unless
/// the environment names the desktop `scripts/test-headless` started: this is what
/// keeps a test from ever driving the live session.
fn desktop() -> (String, String, String) {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let live = format!("/run/user/{}", std::fs::metadata("/proc/self").map_or(0, |m| m.uid()));
    let rt = Some(var("FANTICAL_TEST_RUNTIME")).filter(|s| !s.is_empty()).unwrap_or(format!("{live}/ftd"));
    let (display, sock) = (var("WAYLAND_DISPLAY"), var("SWAYSOCK"));
    let inside = |p: &str| p.starts_with(&format!("{rt}/")) && !p.contains("/../");
    let ok = var("FANTICAL_TEST_DESKTOP") == "1"
        && rt != live
        && var("XDG_RUNTIME_DIR") == rt
        // The script's own mark: the live runtime folder never has it.
        && Path::new(&rt).join(".fantical-test").exists()
        && inside(&display)
        && inside(&sock);
    assert!(ok, "run scripts/test-headless: these tests drive a private sway, and the environment does not name one");
    (rt, display, sock)
}

/// A program aimed at the private desktop. Every `swaymsg`, `grim` and
/// `agent-desktop` call goes through here, so each one passes the guard.
fn tool(program: &str) -> Command {
    let (rt, display, sock) = desktop();
    let mut c = Command::new(program);
    c.env("XDG_RUNTIME_DIR", rt).env("WAYLAND_DISPLAY", display).env("SWAYSOCK", sock).stdin(Stdio::null());
    c
}

fn agent_desktop() -> Command {
    let path = std::env::var("AGENT_DESKTOP")
        .unwrap_or_else(|_| format!("{}/agent-desktop/bin/agent-desktop", std::env::var("HOME").unwrap_or_default()));
    tool(&path)
}

/// Runs it to the end and returns its stdout; panics if it fails.
fn run(cmd: &mut Command) -> Vec<u8> {
    let out = cmd.output().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    assert!(out.status.success(), "{cmd:?}: {}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    out.stdout
}

// ---- input ---------------------------------------------------------------------

/// Types into the focused window; a `\n` presses Enter.
pub fn type_text(text: &str) {
    run(agent_desktop().args(["type", "--", text]));
}

/// Presses a key or combo by agent-desktop's names: `escape`, `enter`, `down`, `ctrl+a`.
pub fn key(name: &str) {
    run(agent_desktop().args(["key", name]));
}

/// Left click at output pixels; see `at`. The pointer stays there afterwards.
pub fn click(at: (i32, i32)) {
    run(agent_desktop().args(["click", &at.0.to_string(), &at.1.to_string()]));
}

/// Left clicks 60 ms apart; `kind` is `double-click` or `triple-click`.
pub fn fast_clicks(kind: &str, at: (i32, i32)) {
    run(agent_desktop().args([kind, &at.0.to_string(), &at.1.to_string()]));
}

/// Left button down, `ms` of nothing, and up again. egui takes up to 800 ms for a click.
pub fn slow_click(at: (i32, i32), ms: u32) {
    let (x, y) = at;
    run(agent_desktop().args([
        "actions",
        &format!(r#"[{{"type":"mouse_down","x":{x},"y":{y}}},{{"type":"wait","milliseconds":{ms}}},{{"type":"mouse_up","x":{x},"y":{y}}}]"#),
    ]));
}

// ---- waiting -------------------------------------------------------------------

/// Polls until the condition holds; false if it never does within `timeout`.
pub fn eventually(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Panics, naming `what`, if the condition does not hold within `timeout`.
#[track_caller]
pub fn wait_until(what: &str, timeout: Duration, condition: impl FnMut() -> bool) {
    assert!(eventually(timeout, condition), "timed out after {timeout:?} waiting for: {what}");
}

/// Panics, naming `what`, if the condition turns false at any point during `time`.
#[track_caller]
pub fn holds_for(what: &str, time: Duration, mut condition: impl FnMut() -> bool) {
    assert!(!eventually(time, || !condition()), "did not hold for {time:?}: {what}");
}

// ---- sway's tree ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Win {
    pub floating: bool,
    pub sticky: bool,
    pub focused: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Every fantical window in the tree, with the process that owns it.
fn fantical_windows() -> Vec<(u32, Win)> {
    fn walk(n: &serde_json::Value, out: &mut Vec<(u32, Win)>) {
        if n["app_id"] == APP_ID {
            let r = |k: &str| n["rect"][k].as_i64().unwrap_or(0) as i32;
            let win = Win {
                floating: n["type"] == "floating_con",
                sticky: n["sticky"] == true,
                focused: n["focused"] == true,
                x: r("x"),
                y: r("y"),
                width: r("width"),
                height: r("height"),
            };
            out.push((n["pid"].as_u64().unwrap_or(0) as u32, win));
        }
        for kids in ["nodes", "floating_nodes"] {
            for kid in n[kids].as_array().into_iter().flatten() {
                walk(kid, out);
            }
        }
    }
    let tree = serde_json::from_slice(&run(tool("/usr/bin/swaymsg").args(["-t", "get_tree"]))).expect("sway's tree");
    let mut out = Vec::new();
    walk(&tree, &mut out);
    out
}

/// Every fantical window on the desktop, whoever started it.
pub fn windows() -> Vec<Win> {
    fantical_windows().into_iter().map(|(_, w)| w).collect()
}

// ---- time ----------------------------------------------------------------------

/// The machine's zone, found the way the app finds it (`/etc/localtime`; the app's
/// environment has no `TZ`).
pub fn local_tz() -> chrono_tz::Tz {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str()?.split_once("zoneinfo/")?.1.parse().ok())
        .unwrap_or(chrono_tz::UTC)
}

/// The wall clock the app sees. Fixture dates are computed from this.
pub fn now() -> NaiveDateTime {
    Utc::now().with_timezone(&local_tz()).naive_local()
}

// ---- the world -----------------------------------------------------------------

pub struct World {
    pub dir: PathBuf,
}

/// One logged call of the stand-in (or guarded real) vdirsyncer.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// The subcommand first: `["sync", "fastmail_cal/a"]`.
    pub args: Vec<String>,
    /// None while it is still running.
    pub exit: Option<i32>,
    /// `y` lines it was sent on stdin (counted by the stub only).
    pub yes_lines: usize,
}

impl World {
    /// A fresh world: shims in `bin/`, the stub as `vdirsyncer`, no calendars, and a
    /// sway config without the click-to-focus line.
    pub fn new(name: &str) -> World {
        desktop();
        // Fixture dates are relative to today; do not let a test straddle the day change.
        let to_midnight = 86_400 - now().num_seconds_from_midnight();
        if to_midnight <= 120 {
            eprintln!("{name}: {to_midnight} s to midnight, waiting it out");
            std::thread::sleep(Duration::from_secs(u64::from(to_midnight) + 2));
        }
        let dir = std::env::temp_dir().join(format!("fantical-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["home/.local/share/calendars/fastmail", "run", "bin", "scenario", "shots"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        for (name, shim) in [("vdirsyncer", "vdirsyncer-stub"), ("swaymsg", "swaymsg"), ("xdg-open", "xdg-open")] {
            std::os::unix::fs::symlink(Path::new(REPO).join("tests/shims").join(shim), dir.join("bin").join(name)).unwrap();
        }
        let world = World { dir };
        world.click_to_focus(false);
        world
    }

    fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    /// A local calendar folder with its `displayname` and a green `color`.
    pub fn calendar(&self, id: &str, display_name: &str) -> PathBuf {
        let dir = self.home().join(".local/share/calendars/fastmail").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("displayname"), display_name).unwrap();
        std::fs::write(dir.join("color"), "#a6e3a1").unwrap();
        dir
    }

    /// Writes `<uid>.ics` into a calendar made with `calendar`: a timed event in the
    /// machine's zone, `start` on the local clock.
    pub fn event(&self, cal_id: &str, uid: &str, summary: &str, start: NaiveDateTime, minutes: i64) -> PathBuf {
        self.event_with(cal_id, uid, summary, start, minutes, "")
    }

    /// `event` with `extra`, whole lines ending in CRLF, before its `END:VEVENT`.
    pub fn event_with(&self, cal_id: &str, uid: &str, summary: &str, start: NaiveDateTime, minutes: i64, extra: &str) -> PathBuf {
        let tz = local_tz().name();
        let at = |t: NaiveDateTime| t.format("%Y%m%dT%H%M%S");
        let ics = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//olenik//fantical-test//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
             DTSTAMP:20260101T000000Z\r\nSUMMARY:{summary}\r\nDTSTART;TZID={tz}:{}\r\nDTEND;TZID={tz}:{}\r\n\
             {extra}END:VEVENT\r\nEND:VCALENDAR\r\n",
            at(start),
            at(start + TimeDelta::minutes(minutes)),
        );
        let path = self.home().join(".local/share/calendars/fastmail").join(cal_id).join(format!("{uid}.ics"));
        std::fs::write(&path, ics).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        path
    }

    /// `home/.config/fantical/<name>` (`hidden`, `default`, `readonly`); the folder is made.
    pub fn fantical_config(&self, name: &str) -> PathBuf {
        let dir = self.home().join(".config/fantical");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    /// What the app reads as sway's config, once, when it starts: with `on`, focus moves
    /// only on click, so a popup that loses focus closes.
    pub fn click_to_focus(&self, on: bool) {
        std::fs::write(self.dir.join("sway-config"), if on { "focus_follows_mouse no\n" } else { "" }).unwrap();
    }

    /// What the stub does on `sync`, `metasync` or `discover`, after logging the call:
    /// plain sh, sourced. It may sleep, print to stderr, change files under `$HOME`
    /// (`$WORLD` is the world's folder), and `exit N` to fail.
    pub fn scenario(&self, subcommand: &str, sh: &str) {
        std::fs::write(self.dir.join("scenario").join(subcommand), sh).unwrap();
    }

    /// Every vdirsyncer call so far, in the order they started.
    pub fn calls(&self) -> Vec<Call> {
        let log = std::fs::read_to_string(self.dir.join("calls.log")).unwrap_or_default();
        let mut calls: Vec<(String, Call)> = Vec::new();
        // Tab-separated: `B pid time arg…` at the start, `E pid time exit y-lines` at the end.
        for line in log.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            match f[..] {
                ["B", pid, _, ..] => {
                    let args = f[3..].iter().map(|s| s.to_string()).collect();
                    calls.push((pid.to_string(), Call { args, exit: None, yes_lines: 0 }));
                }
                ["E", pid, _, exit, yes] => {
                    let open = calls.iter_mut().rev().find(|(p, c)| p == pid && c.exit.is_none());
                    let (_, call) = open.unwrap_or_else(|| panic!("calls.log: end without a start: {line}"));
                    (call.exit, call.yes_lines) = (exit.parse().ok(), yes.parse().unwrap_or(0));
                }
                _ => panic!("calls.log: {line:?}"),
            }
        }
        calls.into_iter().map(|(_, c)| c).collect()
    }

    /// `program` with a cleared environment plus the world's: nothing of the real
    /// session leaks in. Stdin is empty.
    pub fn command(&self, program: &Path) -> Command {
        let (_, display, sock) = desktop();
        let home = self.home();
        let mut c = Command::new(program);
        c.env_clear()
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", self.dir.join("run"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_STATE_HOME", home.join(".local/state"))
            .env("PATH", format!("{}:/usr/bin", self.dir.join("bin").display()))
            // An absolute path: the world's XDG_RUNTIME_DIR is not the desktop's.
            .env("WAYLAND_DISPLAY", display)
            .env("SWAYSOCK", sock)
            .env("VDIRSYNCER_CONFIG", home.join(".config/vdirsyncer/config"))
            .env("FANTICAL_BIN", BIN)
            .env("FANTICAL_DETACH", Path::new(REPO).join("scripts/fantical-detach"))
            .stdin(Stdio::null());
        c
    }

    /// Starts a command that ends up being the app (the toggle script, the binary,
    /// `faketime … fantical`) and waits until its window is there and has the keyboard,
    /// so the test can type at once. Its stderr is appended to `app-stderr.log`.
    pub fn start(&self, mut cmd: Command) -> App {
        let log = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("app-stderr.log")).unwrap();
        let child = cmd.stdout(Stdio::null()).stderr(log).spawn().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
        let app = App { pid: child.id(), child, world: self.dir.clone() };
        wait_until("the popup's window, focused", Duration::from_secs(5), || app.window().is_some_and(|w| w.focused));
        app
    }

    /// Opens the popup the way the bar and `$mod+c` do: `scripts/fantical-toggle`.
    pub fn open(&self) -> App {
        self.start(self.command(&Path::new(REPO).join("scripts/fantical-toggle")))
    }

    /// Runs `scripts/fantical-toggle` while the popup is open, which closes it.
    /// (With no popup the script would become the app: use `open` for that.)
    pub fn toggle(&self) {
        let mut child = self.command(&Path::new(REPO).join("scripts/fantical-toggle")).spawn().unwrap();
        if !eventually(Duration::from_secs(5), || child.try_wait().unwrap().is_some()) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("fantical-toggle did not end: was a popup open?");
        }
    }

    /// Saves the whole output to `shots/<name>.png`, for a human.
    pub fn shot(&self, name: &str) -> PathBuf {
        let path = self.dir.join("shots").join(format!("{name}.png"));
        run(tool("grim").arg(&path));
        path
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("world kept: {}", self.dir.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

// ---- the app -------------------------------------------------------------------

/// A running fantical. Dropping it closes the window and makes sure the process ends,
/// also when the test panicked.
pub struct App {
    pub pid: u32,
    child: Child,
    world: PathBuf,
}

/// The fields of `/proc/<pid>/stat` after the name: `[0]` is the state letter,
/// `[1]` the parent, `[11]` and `[12]` user and system ticks.
fn proc_stat(pid: u32) -> Option<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    Some(stat.rsplit_once(") ")?.1.split_whitespace().map(str::to_string).collect())
}

impl App {
    /// Its window in sway's tree, if it has one.
    pub fn window(&self) -> Option<Win> {
        fantical_windows().into_iter().find(|(pid, _)| *pid == self.pid).map(|(_, w)| w)
    }

    /// The process is running (not gone, not a zombie).
    pub fn alive(&self) -> bool {
        proc_stat(self.pid).is_some_and(|s| s[0] != "Z" && s[0] != "X")
    }

    /// Its direct children: (pid, state letter from `/proc/<pid>/stat`; `Z` is a zombie).
    pub fn children(&self) -> Vec<(u32, char)> {
        let pids = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
        pids.filter_map(|pid| {
            let s = proc_stat(pid)?;
            (s[1] == self.pid.to_string()).then(|| (pid, s[0].chars().next().unwrap_or('?')))
        })
        .collect()
    }

    /// CPU time used so far, all threads: utime + stime, in clock ticks (100 a second).
    pub fn cpu_ticks(&self) -> u64 {
        let s = proc_stat(self.pid).unwrap_or_else(|| panic!("process {} is gone", self.pid));
        s[11].parse::<u64>().unwrap() + s[12].parse::<u64>().unwrap()
    }

    /// Everything the app (and the programs it ran) wrote to stderr in this world.
    pub fn stderr(&self) -> String {
        std::fs::read_to_string(self.world.join("app-stderr.log")).unwrap_or_default()
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // What the screen looked like when the test failed.
            let _ = tool("grim").arg(self.world.join("shots/failed.png")).output();
        }
        if self.alive() {
            let _ = tool("/usr/bin/swaymsg").arg(format!("[pid={}] kill", self.pid)).output();
            if !eventually(Duration::from_secs(2), || !self.alive()) {
                let _ = self.child.kill();
            }
        }
        let _ = self.child.wait();
    }
}

// ---- pixels --------------------------------------------------------------------
// The list and the grid are painted by hand, so nothing can be read as text. These
// four probes are the only pixel checks; all rectangles are inside the popup's window.

/// The default scheme's red (gruvbox-dark-medium): the failed-sync icon and today's circle.
const RED: [u8; 3] = [0xfb, 0x49, 0x34];
/// Its yellow: the error lines. Nothing else in a details card has it, unless the calendar does.
const WARN: [u8; 3] = [0xfa, 0xbd, 0x2f];
/// The footer strip, from the top of its two icon buttons to the window's bottom edge.
const FOOTER_H: usize = 44;
/// Top of the month grid's first row of cells, and the cells' height; valid while the
/// quick-add field is empty (a preview line under it pushes the grid down).
const GRID_TOP: usize = 116;
const CELL_H: usize = 30;
/// The list area: from under the line below the grid (row 302) to the line above the
/// footer, which is this far from the window's bottom edge.
const LIST_TOP: usize = 303;
const LIST_BOTTOM: usize = 51;
/// From the window's edge to the grid: sway's 1 px border and the panel's 12 px margin.
const EDGE: usize = 13;

/// The pixels of the one fantical window: RGB, row by row.
struct Shot {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Shot {
    fn take() -> Shot {
        let wins = windows();
        assert_eq!(wins.len(), 1, "the pixel probes need exactly one fantical window");
        let geometry = format!("{},{} {}x{}", wins[0].x, wins[0].y, wins[0].width, wins[0].height);
        let ppm = run(tool("grim").args(["-t", "ppm", "-g", &geometry, "-"]));
        // "P6\n<width> <height>\n255\n", then the bytes.
        let mut header = ppm.splitn(4, |&b| b == b'\n' || b == b' ');
        let mut field = || String::from_utf8_lossy(header.next().unwrap_or_default()).into_owned();
        let (magic, w, h) = (field(), field().parse().unwrap_or(0), field().parse().unwrap_or(0));
        let rgb = ppm[ppm.len().saturating_sub(w * h * 3)..].to_vec();
        assert!(magic == "P6" && rgb.len() == w * h * 3 && w * h > 0, "grim did not give a PPM of the window");
        Shot { w, h, rgb }
    }

    /// (x, y) of every pixel within `rows` that is close to `color`.
    fn find(&self, rows: std::ops::Range<usize>, color: [u8; 3]) -> Vec<(usize, usize)> {
        let near = |p: &[u8]| p.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 12);
        let mut out = Vec::new();
        for y in rows.start..rows.end.min(self.h) {
            for x in 0..self.w {
                let i = (y * self.w + x) * 3;
                if near(&self.rgb[i..i + 3]) {
                    out.push((x, y));
                }
            }
        }
        out
    }
}

/// The footer's refresh icon is drawn in red: the last sync failed.
pub fn footer_is_red() -> bool {
    let shot = Shot::take();
    shot.find(shot.h - FOOTER_H..shot.h, RED).len() >= 10
}

/// With a details card open: it shows an error line.
pub fn card_warns() -> bool {
    let shot = Shot::take();
    shot.find(0..shot.h, WARN).len() >= 30
}

/// (column, row) of the month grid cell with the filled red circle: today. Columns
/// run 0 (Sunday) to 6, rows 0 to 5. None if the shown month does not hold today.
/// Needs an empty quick-add field: the preview line under a typed text moves the grid.
pub fn today_cell() -> Option<(u32, u32)> {
    let shot = Shot::take();
    let red = shot.find(GRID_TOP..GRID_TOP + 6 * CELL_H, RED);
    // The circle is about 450 pixels less the day number; the selection ring and dots are not red.
    if red.len() < 150 {
        return None;
    }
    let (sx, sy) = red.iter().fold((0, 0), |(sx, sy), (x, y)| (sx + x, sy + y));
    let (cx, cy) = (sx / red.len(), sy / red.len());
    Some((((cx - EDGE) * 7 / (shot.w - 2 * EDGE)) as u32, ((cy - GRID_TOP) / CELL_H) as u32))
}

/// A hash of the list area (between the line under the grid and the line above the footer). It changes when the
/// list's rows change, and also when the details card or the settings cover it, when
/// the pointer hovers a row, and when text in the quick-add field moves the list down:
/// compare two readings only with the pointer and the field as they were.
pub fn list_hash() -> u64 {
    let shot = Shot::take();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    shot.rgb[LIST_TOP * shot.w * 3..(shot.h - LIST_BOTTOM) * shot.w * 3].hash(&mut h);
    h.finish()
}

/// Keeps a keyboard in the desktop's seat for as long as the returned connection lives.
/// agent-desktop's input devices are WayVNC's, and WayVNC has them only while a VNC
/// client is connected: between two input calls the seat has no keyboard at all, and
/// sway tells the app nothing when focus moves. This is a client that just stays.
pub fn hold_keyboard(_guard: &World) -> std::os::unix::net::UnixStream {
    use std::io::{Read, Write};
    let socket = format!("{}/agent-desktop/vnc.sock", std::env::var("XDG_RUNTIME_DIR").unwrap());
    let vnc = std::os::unix::net::UnixStream::connect(&socket).unwrap_or_else(|e| panic!("{socket}: {e}"));
    vnc.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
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
