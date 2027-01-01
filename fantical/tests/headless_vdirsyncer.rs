//! The real vdirsyncer, always between two folders inside the test's world and never
//! against a server. V1–V6 run the tool alone: they test what the code assumes about it.
//! V7–V14 run the app with it. Case ids (V0…) are those of
//! docs/superpowers/specs/2026-12-20-headless-sway-tests-design.md.
//!
//! vdirsyncer is only ever started through `tests/shims/vdirsyncer-real`, linked as the
//! world's `bin/vdirsyncer`: it refuses any config outside the world (V0).

mod headless;

use headless::*;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

const SEC: Duration = Duration::from_secs(1);
const REPO: &str = env!("CARGO_MANIFEST_DIR");

/// Makes the world's `vdirsyncer` the guard in front of the real one.
fn guard(w: &World) -> PathBuf {
    let link = w.dir.join("bin/vdirsyncer");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(Path::new(REPO).join("tests/shims/vdirsyncer-real"), &link).unwrap();
    link
}

/// Runs the world's vdirsyncer to the end, with `stdin` as its answers to prompts.
fn vd_with(w: &World, vars: &[(&str, &Path)], args: &[&str], stdin: &str) -> Output {
    let mut cmd = w.command(&w.dir.join("bin/vdirsyncer"));
    cmd.args(args).envs(vars.iter().copied()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    // A few hundred bytes fit the pipe, so this cannot block.
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    // Shown when the test fails, or with --nocapture: what the tool really did.
    println!("vdirsyncer {}: {}", args.join(" "), said(&out).trim_end());
    out
}

/// Exit code and what it printed, for a failed assertion's message.
fn said(out: &Output) -> String {
    format!("{}\n{}{}", out.status, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// The world's vdirsyncer; empty stdin.
fn vd(w: &World, args: &[&str]) -> Output {
    vd_with(w, &[], args, "")
}

/// `discover`, saying yes to every prompt as the app does.
fn discover(w: &World) -> Output {
    vd_with(w, &[], &["discover"], &"y\n".repeat(100))
}

/// The stand-in for Fastmail: `world/server/<id>/`. Dropping it gives write permission
/// back on every folder, or the world could not be deleted.
struct Server(PathBuf);

impl Server {
    fn cal(&self, id: &str) -> PathBuf {
        self.0.join(id)
    }

    /// A new calendar on the server, with a name and a colour.
    fn add(&self, id: &str, name: &str) {
        std::fs::create_dir_all(self.cal(id)).unwrap();
        std::fs::write(self.cal(id).join("displayname"), name).unwrap();
        std::fs::write(self.cal(id).join("color"), "#89b4fa").unwrap();
    }

    /// From now on the server refuses every change to this calendar.
    fn reject_writes(&self, id: &str) {
        std::fs::set_permissions(self.cal(id), std::fs::Permissions::from_mode(0o555)).unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for dir in std::fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let _ = std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755));
        }
    }
}

/// The local folder of a calendar: what the app reads.
fn local(w: &World, id: &str) -> PathBuf {
    w.dir.join("home/.local/share/calendars/fastmail").join(id)
}

/// Sets the world up like the live machine, but with a folder in place of Fastmail:
/// the config (pair `fastmail_cal`, local folders against `world/server/`), a server
/// calendar per id (its name is the id in capitals), the guard as `vdirsyncer`, and
/// one `discover` so the local folders exist. Nothing is synced yet.
fn real(w: &World, ids: &[&str]) -> Server {
    let server = Server(w.dir.join("server"));
    std::fs::create_dir_all(&server.0).unwrap();
    for id in ids {
        server.add(id, &id.to_uppercase());
    }
    let config = w.dir.join("home/.config/vdirsyncer/config");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let text = format!(
        r#"[general]
status_path = "{world}/status/"

[pair fastmail_cal]
a = "fastmail_local"
b = "fastmail_remote"
collections = ["from b"]
metadata = ["color", "displayname"]
conflict_resolution = "b wins"

[storage fastmail_local]
type = "filesystem"
path = "{world}/home/.local/share/calendars/fastmail/"
fileext = ".ics"

[storage fastmail_remote]
type = "filesystem"
path = "{world}/server/"
fileext = ".ics"
"#,
        world = w.dir.display()
    );
    std::fs::write(config, text).unwrap();
    guard(w);
    let out = discover(w);
    assert!(out.status.success(), "the first discover: {}", said(&out));
    for id in ids {
        assert!(local(w, id).is_dir(), "discover did not make the local folder of {id}: {}", said(&out));
    }
    server
}

/// Today at noon on the local clock: an event then is in the list the popup opens with.
fn noon() -> chrono::NaiveDateTime {
    now().date().and_hms_opt(12, 0, 0).unwrap()
}

/// An event file on the server. (`World::event` joins the calendar id onto the local
/// calendar root; five folders up from there is the world.)
fn server_event(w: &World, cal_id: &str, uid: &str) -> PathBuf {
    w.event(&format!("../../../../../server/{cal_id}"), uid, uid, noon(), 60)
}

/// The names of the event files in a folder, sorted.
fn ics(dir: &Path) -> Vec<String> {
    let names = std::fs::read_dir(dir).unwrap().flatten().filter_map(|e| e.file_name().into_string().ok());
    let mut names: Vec<String> = names.filter(|n| n.ends_with(".ics")).collect();
    names.sort();
    names
}

/// A calendar's name or colour as a folder holds it; empty if it has none.
fn meta(dir: &Path, key: &str) -> String {
    std::fs::read_to_string(dir.join(key)).unwrap_or_default().trim().to_string()
}

/// Waits until vdirsyncer has been called `n` times in this world (the set-up's
/// `discover` is the first, the popup's opening `sync` the second) and every call has
/// ended; returns them.
#[track_caller]
fn calls_ended(w: &World, n: usize) -> Vec<Call> {
    let done = || w.calls().len() >= n && w.calls().iter().all(|c| c.exit.is_some());
    wait_until(&format!("{n} vdirsyncer calls, all ended; got {:?}", w.calls()), 30 * SEC, done);
    w.calls()
}

/// The footer does not turn red. The app paints a sync's result a moment after the
/// call ends, so one look could come too early.
#[track_caller]
fn stays_not_red() {
    holds_for("the refresh icon is not red", SEC / 2, || !footer_is_red());
}

/// V0: the guard refuses every config that is not a filesystem-only file inside the
/// world, and the real tool is not started.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v00_guard_refuses_configs_outside_the_world() {
    let w = World::new("v0");
    guard(&w);
    // Harmless even if the guard let them through: folders that do not exist, a port nobody listens on.
    let config = |b: &str| format!(
        "[general]\nstatus_path = \"/nonexistent/status/\"\n[pair fastmail_cal]\na = \"a\"\nb = \"b\"\ncollections = [\"from b\"]\n\
         [storage a]\ntype = \"filesystem\"\npath = \"/nonexistent/a/\"\nfileext = \".ics\"\n[storage b]\n{b}\n"
    );
    let folders = "type = \"filesystem\"\npath = \"/nonexistent/b/\"\nfileext = \".ics\"";
    let outside_dir = w.dir.with_extension("outside");
    std::fs::create_dir_all(&outside_dir).unwrap();
    let (outside, inside) = (outside_dir.join("config"), w.dir.join("home/.config/vdirsyncer"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::write(&outside, config(folders)).unwrap();
    std::fs::write(inside.join("caldav"), config("type = \"caldav\"\nurl = \"http://127.0.0.1:9/\"")).unwrap();
    std::os::unix::fs::symlink(&outside, inside.join("link")).unwrap();
    std::fs::write(inside.join("strays"), config(folders)).unwrap();

    let cases = [
        ("a config outside the world", outside.clone()),
        ("a config in the world with a storage that is not a filesystem", inside.join("caldav")),
        ("a link in the world to a config outside it", inside.join("link")),
        ("a config in the world whose folders are outside it", inside.join("strays")),
        ("a config that does not exist", inside.join("config")),
        ("no config named at all", PathBuf::new()),
    ];
    for (what, path) in &cases {
        for args in [&["sync"][..], &["discover"], &["metasync"]] {
            let out = vd_with(&w, &[("VDIRSYNCER_CONFIG", path)], args, "");
            assert_eq!(out.status.code(), Some(97), "{what}, {args:?}: {}", said(&out));
            assert!(String::from_utf8_lossy(&out.stderr).contains("vdirsyncer-real: refused"), "{what}: {}", said(&out));
        }
    }
    // The shim logs a call just before it starts the real tool: no log, no start.
    assert_eq!(w.calls(), [], "the real vdirsyncer was started");
    std::fs::remove_dir_all(outside_dir).unwrap();
}

/// V1: one failing calendar makes the run exit non-zero while the others still sync.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v01_one_failing_calendar_fails_the_run_but_the_others_sync() {
    let w = World::new("v1");
    let server = real(&w, &["a", "b"]);
    w.event("b", "local-in-b", "waits in b", noon(), 60);
    server.reject_writes("b");
    server_event(&w, "a", "server-in-a");
    let out = vd(&w, &["sync"]);
    assert_ne!(out.status.code(), Some(0), "the run should fail: {}", said(&out));
    assert_eq!(ics(&local(&w, "a")), ["server-in-a.ics"], "a's event should have arrived: {}", said(&out));
    assert_eq!(ics(&server.cal("b")), [""; 0], "b refuses writes");
}

/// V2: `sync` and `metasync` accept `pair/collection`, and then touch only that one.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v02_sync_and_metasync_take_one_collection() {
    let w = World::new("v2");
    let server = real(&w, &["a", "b"]);
    for id in ["a", "b"] {
        server_event(&w, id, &format!("server-in-{id}"));
        std::fs::write(server.cal(id).join("displayname"), format!("{id} renamed")).unwrap();
    }
    w.event("b", "local-in-b", "waits in b", noon(), 60);
    for sub in ["sync", "metasync"] {
        let out = vd(&w, &[sub, "fastmail_cal/a"]);
        assert_eq!(out.status.code(), Some(0), "{sub} fastmail_cal/a: {}", said(&out));
    }
    assert_eq!(ics(&local(&w, "a")), ["server-in-a.ics"]);
    assert_eq!(meta(&local(&w, "a"), "displayname"), "a renamed");
    assert_eq!(ics(&local(&w, "b")), ["local-in-b.ics"], "b's server event should not have come down");
    assert_eq!(ics(&server.cal("b")), ["server-in-b.ics"], "b's local event should not have gone up");
    assert_eq!(meta(&local(&w, "b"), "displayname"), "", "b's name should not have come down");
}

/// V3: naming a folder the server does not have fails the whole run.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v03_a_folder_the_server_lacks_fails_the_whole_run() {
    let w = World::new("v3");
    let _server = real(&w, &["a"]);
    std::fs::create_dir(local(&w, "s")).unwrap();
    server_event(&w, "a", "server-in-a");
    let out = vd(&w, &["sync", "fastmail_cal/a", "fastmail_cal/s"]);
    assert_ne!(out.status.code(), Some(0), "the run should fail: {}", said(&out));
    assert_eq!(ics(&local(&w, "a")), [""; 0], "a should not have synced: {}", said(&out));
}

/// V4: two syncs at once do no harm.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v04_two_syncs_at_once_do_no_harm() {
    let w = World::new("v4");
    let server = real(&w, &["a"]);
    let mut written = Vec::new();
    for round in 0..10 {
        let path = w.event("a", &format!("round-{round}"), "added locally", noon(), 60);
        written.push((path.clone(), std::fs::read(&path).unwrap()));
        let start = || {
            let mut cmd = w.command(&w.dir.join("bin/vdirsyncer"));
            cmd.arg("sync").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
        };
        for out in [start(), start()].map(|child| child.wait_with_output().unwrap()) {
            // Not asserted: the table asks only that no harm is done.
            println!("round {round}: {}", said(&out).trim_end());
        }
    }
    let want: Vec<String> = (0..10).map(|round| format!("round-{round}.ics")).collect();
    assert_eq!(ics(&server.cal("a")), want, "the server should hold one copy of each");
    assert_eq!(ics(&local(&w, "a")), want);
    for (path, bytes) in &written {
        assert_eq!(&std::fs::read(path).unwrap(), bytes, "{} changed", path.display());
        let on_server = std::fs::read(server.cal("a").join(path.file_name().unwrap())).unwrap();
        assert_eq!(&on_server, bytes, "the server's copy of {} differs", path.display());
    }
    let out = vd(&w, &["sync"]);
    assert_eq!(out.status.code(), Some(0), "a single sync afterwards: {}", said(&out));
}

/// V5: saying yes to `discover` only ever creates local folders.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v05_discover_creates_local_folders_only() {
    let w = World::new("v5");
    let server = real(&w, &["a"]);
    server.add("c", "C");
    std::fs::create_dir(local(&w, "s")).unwrap();
    let out = discover(&w);
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert!(local(&w, "c").is_dir(), "c should exist locally: {}", said(&out));
    assert!(!server.cal("s").exists(), "s must not be created on the server: {}", said(&out));
}

/// V6: `metasync` brings names and colours down.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v06_metasync_brings_names_and_colours_down() {
    let w = World::new("v6");
    let server = real(&w, &["a"]);
    let synced = |name: &str, color: &str| {
        let out = vd(&w, &["metasync"]);
        assert_eq!(out.status.code(), Some(0), "{}", said(&out));
        let got = (meta(&local(&w, "a"), "displayname"), meta(&local(&w, "a"), "color"));
        assert_eq!(got, (name.to_string(), color.to_string()), "{}", said(&out));
    };
    synced("A", "#89b4fa");
    std::fs::write(server.cal("a").join("displayname"), "Renamed").unwrap();
    std::fs::write(server.cal("a").join("color"), "#f9e2af").unwrap();
    synced("Renamed", "#f9e2af");
}

/// V7: a quick add reaches the server.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v07_quick_add_reaches_the_server() {
    let w = World::new("v7");
    let server = real(&w, &["a"]);
    let _app = w.open();
    calls_ended(&w, 2);
    type_text("Dentist tomorrow 3pm\n");
    let calls = calls_ended(&w, 4); // a quick add syncs twice
    let added = ics(&local(&w, "a"));
    assert_eq!(added.len(), 1, "one new local file: {added:?}");
    assert_eq!(ics(&server.cal("a")), added, "the file should be on the server; calls: {calls:?}");
    let on_server = std::fs::read_to_string(server.cal("a").join(&added[0])).unwrap();
    assert!(on_server.contains("SUMMARY:Dentist"), "{on_server}");
    stays_not_red();
}

/// V8: a server change shows after the sync button.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v08_server_change_shows_after_the_sync_button() {
    let w = World::new("v8");
    let _server = real(&w, &["a"]);
    let _app = w.open();
    calls_ended(&w, 2);
    // A first click with nothing to fetch: both readings of the list are then taken with
    // the pointer resting on the button, and with the calendar's name and colour in place.
    click(at::SYNC_BUTTON);
    calls_ended(&w, 4);
    let before = list_hash();
    holds_for("the list is at rest", SEC, || list_hash() == before);
    server_event(&w, "a", "from-the-server");
    click(at::SYNC_BUTTON);
    calls_ended(&w, 6);
    assert_eq!(ics(&local(&w, "a")), ["from-the-server.ics"]);
    wait_until("the list to show the new event", 5 * SEC, || list_hash() != before);
}

/// V9: a server delete removes the event here.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v09_server_delete_removes_it_here() {
    let w = World::new("v9");
    let server = real(&w, &["a"]);
    // Two events: vdirsyncer refuses to sync a calendar whose every event vanished.
    for uid in ["stays", "goes"] {
        server_event(&w, "a", uid);
    }
    let _app = w.open();
    calls_ended(&w, 2);
    assert_eq!(ics(&local(&w, "a")), ["goes.ics", "stays.ics"], "the opening sync should bring both down");
    std::fs::remove_file(server.cal("a").join("goes.ics")).unwrap();
    click(at::SYNC_BUTTON);
    let calls = calls_ended(&w, 4);
    assert_eq!(ics(&local(&w, "a")), ["stays.ics"], "calls: {calls:?}");
}

/// V10: a calendar that rejects writes: the event stays local, the failure shows, and
/// the other calendars still refresh.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v10_rejected_write_stays_local_shows_and_others_refresh() {
    let w = World::new("v10");
    let server = real(&w, &["a", "p"]);
    let _app = w.open();
    calls_ended(&w, 2);
    server.reject_writes("p");
    server_event(&w, "a", "waits-in-a");
    type_text("x tomorrow 3pm #p\n");
    let calls = calls_ended(&w, 3);
    assert_eq!(ics(&local(&w, "p")).len(), 1, "the event should be in the local p");
    assert_eq!(ics(&server.cal("p")), [""; 0], "p refuses writes");
    assert!(eventually(5 * SEC, footer_is_red), "the failure should show; calls: {calls:?}");
    holds_for("no second sync after a failed one", SEC, || w.calls().len() == 3);
    assert_eq!(ics(&local(&w, "a")), ["waits-in-a.ics"], "a's event should have arrived; calls: {calls:?}");
}

/// V11: a hidden calendar is not synced.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v11_hidden_calendar_is_not_synced() {
    let w = World::new("v11");
    let _server = real(&w, &["a", "b"]);
    std::fs::write(w.fantical_config("hidden"), "b\n").unwrap();
    let _app = w.open();
    calls_ended(&w, 2);
    for id in ["a", "b"] {
        server_event(&w, id, &format!("waits-in-{id}"));
    }
    click(at::SYNC_BUTTON);
    let calls = calls_ended(&w, 4);
    let args: Vec<String> = calls[2..].iter().map(|c| c.args.join(" ")).collect();
    assert_eq!(args, ["sync fastmail_cal/a", "metasync fastmail_cal/a"]);
    assert_eq!(ics(&local(&w, "a")), ["waits-in-a.ics"], "calls: {calls:?}");
    assert_eq!(ics(&local(&w, "b")), [""; 0], "b is hidden: nothing should come down");
}

/// V12: a stale local folder (one vdirsyncer no longer knows, see V3) plus a hidden
/// calendar: neither is named to vdirsyncer, so the shown calendar still syncs.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v12_stale_folder_with_a_hidden_calendar_still_syncs_the_shown() {
    let w = World::new("v12");
    let _server = real(&w, &["a", "b"]);
    std::fs::create_dir(local(&w, "s")).unwrap();
    std::fs::write(w.fantical_config("hidden"), "b\n").unwrap();
    let _app = w.open();
    calls_ended(&w, 2);
    for id in ["a", "b"] {
        server_event(&w, id, &format!("waits-in-{id}"));
    }
    click(at::SYNC_BUTTON);
    let calls = calls_ended(&w, 4);
    // The opening sync, then the button's two.
    let got: Vec<(String, Option<i32>)> = calls[1..].iter().map(|c| (c.args.join(" "), c.exit)).collect();
    let want = ["sync fastmail_cal/a", "sync fastmail_cal/a", "metasync fastmail_cal/a"].map(|args| (args.to_string(), Some(0)));
    assert_eq!(got, want);
    assert_eq!(ics(&local(&w, "a")), ["waits-in-a.ics"], "calls: {calls:?}");
    assert_eq!(ics(&local(&w, "b")), [""; 0], "b is hidden: nothing should come down");
    stays_not_red();
}

/// V13: the discover button brings in a new server calendar.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v13_discover_button_brings_in_a_new_calendar() {
    let w = World::new("v13");
    let server = real(&w, &["a"]);
    let app = w.open();
    calls_ended(&w, 2);
    server.add("c", "Camping");
    server_event(&w, "c", "tent");
    click(at::GEAR);
    click(at::discover(1));
    let calls = calls_ended(&w, 5);
    let subcommands: Vec<&str> = calls[2..].iter().map(|c| c.args[0].as_str()).collect();
    assert_eq!(subcommands, ["discover", "sync", "metasync"], "{calls:?}");
    assert_eq!(ics(&local(&w, "c")), ["tent.ics"], "calls: {calls:?}\n{}", app.stderr());
    assert_eq!(meta(&local(&w, "c"), "displayname"), "Camping");
}

/// How many events wait on the server in V14: enough that the opening sync is still
/// at work when the quick add starts its own, about 0.55 s later. Between two folders
/// on a tmpfs 2,000 take 0.6 s and 10,000 take 2 s. Not many more: a sync that waits
/// over 5 s for another's lock on the status database is failed by vdirsyncer.
const MANY: usize = 10_000;

/// V14: a quick add during the opening sync is safe.
#[test]
#[ignore = "needs scripts/test-headless"]
fn v14_quick_add_during_the_opening_sync_is_safe() {
    let w = World::new("v14");
    let server = real(&w, &["a"]);
    for i in 0..MANY {
        server_event(&w, "a", &format!("bulk-{i}"));
    }
    let _app = w.open();
    type_text("Dentist tomorrow 3pm\n");
    // The quick add's sync must start while the opening one is still at work, or this
    // case tests nothing.
    let mut overlapped = false;
    wait_until("the quick add's sync to start", 10 * SEC, || {
        let calls = w.calls();
        overlapped = calls.len() >= 3 && calls[1].exit.is_none();
        calls.len() >= 3
    });
    assert!(overlapped, "the opening sync ended before the quick add's began: raise MANY");
    let calls = calls_ended(&w, 4);
    let later = vd(&w, &["sync"]);
    assert_eq!(later.status.code(), Some(0), "a later sync: {}\ncalls: {calls:?}", said(&later));
    let dentists = |dir: &Path| {
        let texts = ics(dir).into_iter().map(|name| std::fs::read_to_string(dir.join(name)).unwrap());
        texts.filter(|text| text.contains("SUMMARY:Dentist")).count()
    };
    assert_eq!(dentists(&server.cal("a")), 1, "the server should hold one copy; calls: {calls:?}");
    assert_eq!(dentists(&local(&w, "a")), 1, "calls: {calls:?}");
    assert_eq!((ics(&server.cal("a")).len(), ics(&local(&w, "a")).len()), (MANY + 1, MANY + 1), "calls: {calls:?}");
    stays_not_red();
}
