//! `rustop-dialog` beside the installed zenity and kdialog: the same arguments and stdin, the same
//! stdout and exit code. How to run it is in the README, "Testing"; the real programs must never
//! see the live session, so nothing is started without `off_screen`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// What decides whether a real program may be started.
struct Session {
    headless_dir: Option<String>,
    swaysock: Option<String>,
    wayland_display: Option<String>,
    runtime_dir: Option<String>,
    bus: Option<String>,
    home: Option<String>,
}

/// Why this is not the off-screen sway with a bus and a home folder of its own.
fn refusal(s: &Session, uid: u32, real_home: &Path) -> Option<&'static str> {
    // By its parts: `<dir>/../wayland-1` is not under `<dir>`.
    let under = |path: &Path, dir: &Path| path.starts_with(dir) && !path.components().any(|c| c == std::path::Component::ParentDir);
    let Some(dir) = s.headless_dir.as_deref().map(Path::new).filter(|d| d.is_absolute()) else {
        return Some("STATUSBAR_HEADLESS_DIR names no folder");
    };
    // The live sockets are in it.
    if Path::new(&format!("/run/user/{uid}")).starts_with(dir) {
        return Some("STATUSBAR_HEADLESS_DIR holds the live session");
    }
    if !s.swaysock.as_deref().is_some_and(|sock| under(Path::new(sock), dir)) {
        return Some("SWAYSOCK is not the off-screen sway's");
    }
    // A name is relative to XDG_RUNTIME_DIR; joining an absolute path gives that path.
    let display = s.wayland_display.as_deref().filter(|d| !d.is_empty()).map(|d| Path::new(s.runtime_dir.as_deref().unwrap_or("")).join(d));
    if !display.is_some_and(|d| under(&d, dir)) {
        return Some("WAYLAND_DISPLAY is not the off-screen sway's");
    }
    let live = format!("/run/user/{uid}/bus");
    if !s.bus.as_deref().is_some_and(|bus| !bus.is_empty() && !bus.contains(&live)) {
        return Some("DBUS_SESSION_BUS_ADDRESS is unset or the live session's");
    }
    if !s.home.as_deref().map(Path::new).is_some_and(|home| home.is_absolute() && home.components().ne(real_home.components())) {
        return Some("HOME is unset or the real one");
    }
    None
}

#[test]
fn only_the_off_screen_session_will_do() {
    let good = || Session {
        headless_dir: Some("/run/user/7/test".into()),
        swaysock: Some("/run/user/7/test/run/sway.sock".into()),
        wayland_display: Some("/run/user/7/test/run/wayland-1".into()),
        runtime_dir: Some("/run/user/7/test/run".into()),
        bus: Some("unix:path=/tmp/dbus-x,guid=1".into()),
        home: Some("/scratch/home".into()),
    };
    let refused = |change: fn(&mut Session)| {
        let mut session = good();
        change(&mut session);
        refusal(&session, 7, Path::new("/home/me")).is_some()
    };
    assert!(!refused(|_| ()));
    assert!(!refused(|s| s.wayland_display = Some("wayland-1".into())));
    assert!(refused(|s| s.headless_dir = None));
    assert!(refused(|s| s.headless_dir = Some("test".into())));
    for dir in ["/", "/run", "/run/user", "/run/user/7", "/run/user/7/"] {
        let session = Session { headless_dir: Some(dir.into()), ..good() };
        assert_eq!(refusal(&session, 7, Path::new("/home/me")), Some("STATUSBAR_HEADLESS_DIR holds the live session"), "{dir}");
    }
    assert!(refused(|s| s.swaysock = None));
    assert!(refused(|s| s.swaysock = Some("/run/user/7/sway.sock".into())));
    assert!(refused(|s| s.swaysock = Some("/run/user/7/test-2/sway.sock".into())));
    assert!(refused(|s| s.swaysock = Some("/run/user/7/test/../sway.sock".into())));
    assert!(refused(|s| s.wayland_display = None));
    assert!(refused(|s| s.wayland_display = Some("/run/user/7/wayland-1".into())));
    assert!(refused(|s| {
        s.wayland_display = Some("wayland-1".into());
        s.runtime_dir = Some("/run/user/7".into());
    }));
    assert!(refused(|s| s.bus = None));
    assert!(refused(|s| s.bus = Some("unix:path=/run/user/7/bus".into())));
    assert!(refused(|s| s.home = None));
    assert!(refused(|s| s.home = Some("/home/me/".into())));
}

/// Fails the test unless the session is off screen. `real` and `ours` call it, so nothing can be
/// started without it.
fn off_screen() {
    let var = |name| std::env::var(name).ok();
    let session = Session {
        headless_dir: var("STATUSBAR_HEADLESS_DIR"),
        swaysock: var("SWAYSOCK"),
        wayland_display: var("WAYLAND_DISPLAY"),
        runtime_dir: var("XDG_RUNTIME_DIR"),
        bus: var("DBUS_SESSION_BUS_ADDRESS"),
        home: var("HOME"),
    };
    // SAFETY: it only answers a number.
    let uid = unsafe { libc::getuid() };
    if let Some(why) = refusal(&session, uid, Path::new("/home/matt")) {
        panic!("refusing to start the real programs: {why}");
    }
}

#[derive(PartialEq)]
struct Ran {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    code: Option<i32>,
}

impl std::fmt::Debug for Ran {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let [stdout, stderr] = [&self.stdout, &self.stderr].map(|b| String::from_utf8_lossy(b));
        write!(f, "exit {:?}, stdout {stdout:?}, stderr {stderr:?}", self.code)
    }
}

const LIMIT: Duration = Duration::from_secs(10);

/// Runs it to its end; `meanwhile` gets its pid. Killed, and the test failed, after `LIMIT`.
fn run(mut command: Command, stdin: &str, meanwhile: impl FnOnce(u32)) -> Ran {
    // With no X server and no session manager there is no way back to the live desktop.
    for name in ["DISPLAY", "SESSION_MANAGER"] {
        command.env_remove(name);
    }
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let pid = child.id();
    // Less than a pipe holds. A program that ends without reading it closes the pipe.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || done.send(child.wait_with_output()));
    meanwhile(pid);
    let Ok(output) = ended.recv_timeout(LIMIT) else {
        // SAFETY: a signal to our own child, which has not been waited for.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        panic!("still running after {LIMIT:?}: {command:?}");
    };
    let output = output.unwrap();
    Ran { stdout: output.stdout, stderr: output.stderr, code: output.status.code() }
}

fn real(name: &str, args: &[&str]) -> Command {
    off_screen();
    let mut command = Command::new(Path::new("/usr/bin").join(name));
    command.args(args);
    command
}

fn ours(name: &str, args: &[&str]) -> Command {
    off_screen();
    let mut command = Command::new(env!("CARGO_BIN_EXE_rustop-dialog"));
    // Without a window it would hand over to the real program, and compare that with itself.
    command.arg(name).args(args).env("RUSTOP_DIALOG_HANDED_OVER", "1");
    command
}

fn both(name: &str, args: &[&str], stdin: &str) -> [Ran; 2] {
    [real(name, args), ours(name, args)].map(|command| run(command, stdin, |_| ()))
}

/// Compares every row before failing, so that one run shows all the differences.
fn same(name: &str, rows: &[(&[&str], &str)], stderr: bool) {
    let mut different = String::new();
    for (args, stdin) in rows {
        let [real, ours] = both(name, args, stdin);
        if (&real.stdout, real.code) != (&ours.stdout, ours.code) || stderr && real.stderr != ours.stderr {
            different += &format!("\n{name} {args:?}, stdin {stdin:?}\n  real: {real:?}\n  ours: {ours:?}");
        }
    }
    assert!(different.is_empty(), "{different}");
}

#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_without_a_window() {
    let rows: &[&[&str]] = &[
        &[],
        &["--bogus"],
        &["--info", "--entry"],
        &["--info", "--day=3"],
        &["--info", "--width=08"],
        &["--entry", "--column=A"],
        &["--info", "--multiple"],
        &["--calendar", "--day=x"],
        &["--info", "--text"],
        &["--info", "--cancel-label=x"],
        &["--info", "--editable"],
        &["--info", "--filename=x"],
        &["--info", "--separator=x"],
        &["--progress", "--auto-close", "--percentage=100"],
    ];
    same("zenity", &rows.iter().map(|args| (*args, "")).collect::<Vec<_>>(), true);
}

#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_progress_closes_itself() {
    same(
        "zenity",
        &[
            (&["--progress", "--auto-close"], "10\n# half way\n50\n100\n"),
            (&["--progress", "--auto-close", "--no-cancel"], "100\n"),
            (&["--progress", "--auto-close", "--pulsate"], "10\n"),
            (&["--progress", "--timeout=1"], "10\n"),
        ],
        false,
    );
}

#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_timeouts() {
    let file = std::env::temp_dir().join(format!("rustop-dialog-real-{}", std::process::id()));
    std::fs::write(&file, "one\ntwo").unwrap();
    let filename = format!("--filename={}", file.display());
    let rows: &[(&[&str], &str)] = &[
        (&["--info"], ""),
        (&["--question", "--text=a"], ""),
        (&["--entry", "--entry-text=hi"], ""),
        (&["--entry"], ""),
        (&["--entry", "one", "two"], ""),
        (&["--entry", "--entry-text=hi", "one", "two"], ""),
        (&["--entry", "--hide-text", "--entry-text=hi"], ""),
        (&["--scale", "--value=7"], ""),
        (&["--scale", "--value=7", "--print-partial"], ""),
        (&["--scale", "--min-value=-5", "--value=-3", "--step=2"], ""),
        (&["--calendar", "--day=3", "--month=2", "--year=2024"], ""),
        (&["--calendar", "--day=3", "--month=2", "--year=2024", "--date-format=%Y-%m-%d"], ""),
        (&["--calendar", "--day=3", "--month=2", "--year=2024", "--date-format=%A %d %B %y, %j"], ""),
        (&["--password"], ""),
        (&["--password", "--username"], ""),
        (&["--color-selection", "--color=#102030"], ""),
        (&["--text-info", "--editable"], "x"),
        (&["--text-info"], "x\n"),
        (&["--text-info", "--editable"], "x\ny\n"),
        (&["--text-info", &filename], ""),
        (&["--text-info", "--editable", &filename], ""),
    ];
    let result = std::panic::catch_unwind(|| timed(rows));
    let _ = std::fs::remove_file(file);
    result.unwrap();
}

/// `same`, each row ended by `--timeout=1`.
fn timed(rows: &[(&[&str], &str)]) {
    let rows: Vec<(Vec<&str>, &str)> = rows.iter().map(|(args, stdin)| ([&["--timeout=1"], *args].concat(), *stdin)).collect();
    same("zenity", &rows.iter().map(|(args, stdin)| (&args[..], *stdin)).collect::<Vec<_>>(), false);
}

#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_list_timeouts() {
    timed(&[
        (&["--list", "--column=A", "--column=B", "a", "b", "c", "d"], ""),
        (&["--list", "--column=A", "--column=B", "--print-column=2,1", "a", "b"], ""),
        (&["--list", "--column=A", "--column=B", "--print-column=ALL", "a", "b"], ""),
        (&["--list", "--column=A", "--column=B", "--print-column=ALL", "--separator=\\n", "a", "b"], ""),
        (&["--list", "--column=A", "--column=B", "--print-column=ALL", "--separator=, ", "a", "b"], ""),
        (&["--list", "--column=A", "--column=B", "--hide-column=1", "a", "b"], ""),
        (&["--list", "--column=A", "--column=B", "--hide-column=2", "--print-column=2", "a", "b"], ""),
        (&["--list", "--column=A", "--multiple", "a", "b"], ""),
        (&["--list", "--column=A", "--hide-header", "a", "b"], ""),
        (&["--list", "--checklist", "--column=S", "--column=A", "TRUE", "a", "FALSE", "b", "TRUE", "c"], ""),
        (&["--list", "--checklist", "--column=S", "--column=A", "--separator=:", "true", "a", "x", "b", "TRUE", "c"], ""),
        (&["--list", "--checklist", "--column=S", "--column=A", "FALSE", "a"], ""),
        (&["--list", "--checklist", "--column=S", "--column=A", "--column=B", "--print-column=ALL", "TRUE", "a", "b", "TRUE", "c", "d"], ""),
        (&["--list", "--radiolist", "--column=S", "--column=A", "FALSE", "a", "TRUE", "b"], ""),
        (&["--list", "--radiolist", "--column=S", "--column=A", "FALSE", "a", "FALSE", "b"], ""),
        (&["--list", "--column=A", "--column=B"], "a\nb\nc\nd\n"),
        (&["--list", "--checklist", "--column=S", "--column=A"], "TRUE\na\nFALSE\nb\n"),
        (&["--list", "--column=A", "--column=B", "--print-column=ALL", "a", "b", "c"], ""),
    ]);
}

#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_forms_timeouts() {
    timed(&[
        // A year alone, so that midnight between the two runs changes nothing.
        (&["--forms", "--add-entry=E", "--add-calendar=D", "--forms-date-format=%Y"], ""),
        (&["--forms", "--add-entry=E", "--add-password=P", "--add-multiline-entry=M", "--separator=,"], ""),
        (&["--forms", "--add-combo=C", "--combo-values=x|y", "--add-entry=E"], ""),
        (&["--forms", "--add-entry=E", "--add-combo=C"], ""),
    ]);
}

#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_forms_list_as_the_first_field() {
    timed(&[
        (&["--forms", "--add-list=L", "--list-values=x|y"], ""),
        (&["--forms", "--add-list=L", "--column-values=A", "--show-header", "--list-values=x|y"], ""),
    ]);
}

/// A list's first row is selected wherever the list is, and its cells have commas between them, as
/// in zenity 4.4's source. The installed 4.2.2 does otherwise: (its stdout, ours).
#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_forms_lists_as_4_4_has_them() {
    let rows: &[(&[&str], &str, &str)] = &[
        // Selected only as the first field.
        (&["--add-entry=E", "--add-list=L", "--list-values=x|y"], "|\n", "|x\n"),
        // No commas in the last field, and one too many in the others.
        (&["--add-list=L", "--column-values=A|B", "--list-values=a|b|c|d"], "ab\n", "a,b\n"),
        (&["--add-list=L", "--column-values=A|B", "--list-values=a|b|c|d", "--add-entry=E"], "a,b,|\n", "a,b|\n"),
    ];
    for (args, zenity, chosen) in rows {
        let said = both("zenity", &[&["--timeout=1", "--forms"], *args].concat(), "").map(|ran| (String::from_utf8(ran.stdout).unwrap(), ran.code));
        assert_eq!(said, [zenity, chosen].map(|stdout| (stdout.to_string(), Some(5))), "{args:?}");
    }
}

/// Where `rustop-dialog` answers otherwise on purpose: (exit code, stderr) of each.
#[test]
#[ignore = "runs the real zenity: off-screen sway and private bus only"]
fn zenity_chosen_differences() {
    type Said = (i32, &'static str);
    let rows: &[(&[&str], Said, Said)] = &[
        // A script can't tell zenity's 0 here from an answer, so a dialog that can't be shown is
        // an error like the others.
        (&["--list", "a"], (0, "No column titles specified for List dialog.\n"), (255, "No column titles specified for List dialog.\n")),
        (
            &["--scale", "--min-value=5", "--max-value=1"],
            (0, "Maximum value must be greater than minimum value.\n"),
            (255, "Maximum value must be greater than minimum value.\n"),
        ),
        // zenity has no name for the option in its message.
        (&["--entry", "--no-wrap"], (255, "--(null) is not supported for this dialog\n"), (255, "--no-wrap is not supported for this dialog\n")),
    ];
    for (args, zenity, chosen) in rows {
        let said = both("zenity", args, "").map(|ran| (ran.stdout, ran.code, String::from_utf8(ran.stderr).unwrap()));
        assert_eq!(said, [zenity, chosen].map(|(code, stderr)| (Vec::new(), Some(*code), stderr.to_string())), "{args:?}");
    }
}

#[test]
#[ignore = "runs the real kdialog: off-screen sway and private bus only"]
fn kdialog_without_a_window() {
    let rows: &[&[&str]] = &[
        &["--bogus"],
        &["--yesno"],
        &["--menu", "t", "tag"],
        &["--checklist", "t", "tag", "label"],
        &["--radiolist", "t", "tag", "label"],
        &["--slider", "t", "1", "2"],
        &["--multiple=x", "--getopenfilename"],
    ];
    same("kdialog", &rows.iter().map(|args| (*args, "")).collect::<Vec<_>>(), false);
    // Both print their usage, ours a shorter one.
    assert_eq!(both("kdialog", &[], "").map(|ran| (ran.stdout.starts_with(b"Usage: "), ran.code)), [(true, Some(0)); 2]);
}

#[test]
#[ignore = "runs the real kdialog: off-screen sway and private bus only"]
fn kdialog_version() {
    // The numbers differ.
    for ran in both("kdialog", &["--version"], "") {
        let line = String::from_utf8(ran.stdout).unwrap();
        let version = line.strip_prefix("kdialog ").and_then(|v| v.strip_suffix('\n')).unwrap_or_else(|| panic!("{line:?}"));
        assert!(version.split('.').count() == 3 && version.split('.').all(|n| n.parse::<u32>().is_ok()), "{line:?}");
        assert_eq!(ran.code, Some(0));
    }
}

/// Presses Escape once sway has given the window of `pid` the focus.
fn escape(pid: u32) {
    let start = Instant::now();
    let focused = || {
        let tree = Command::new("swaymsg").args(["-t", "get_tree"]).output().unwrap();
        fn find(node: &serde_json::Value, pid: u32) -> bool {
            let children = ["nodes", "floating_nodes"].iter().filter_map(|k| node[k].as_array()).flatten();
            node["pid"] == pid && node["focused"] == true || { children }.any(|n| find(n, pid))
        }
        find(&serde_json::from_slice(&tree.stdout).unwrap(), pid)
    };
    while !focused() {
        if start.elapsed() > LIMIT / 2 {
            return; // `run` kills it and fails.
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // The first frame.
    std::thread::sleep(Duration::from_millis(300));
    let headless = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../statusbar/scripts/headless");
    assert!(Command::new(headless).arg("key").status().unwrap().success());
}

#[test]
#[ignore = "runs the real kdialog: off-screen sway and private bus only"]
fn kdialog_ended_by_escape() {
    let rows: &[&[&str]] = &[
        &["--yesno", "a"],
        &["--yesnocancel", "a"],
        &["--warningyesno", "a"],
        &["--warningyesnocancel", "a"],
        &["--warningcontinuecancel", "a"],
        &["--msgbox", "a"],
        &["--sorry", "a"],
        &["--error", "a"],
        &["--inputbox", "a", "b"],
        &["--menu", "a", "t", "l"],
    ];
    let mut different = String::new();
    for args in rows {
        let [real, ours] = [real("kdialog", args), ours("kdialog", args)].map(|command| run(command, "", escape));
        if (&real.stdout, real.code) != (&ours.stdout, ours.code) {
            different += &format!("\nkdialog {args:?}\n  real: {real:?}\n  ours: {ours:?}");
        }
    }
    assert!(different.is_empty(), "{different}");
}
