//! Syncing, quick add and the settings, with the stand-in vdirsyncer, on the private sway
//! of `scripts/test-headless`.
//! Case ids (S1…) are those of docs/superpowers/specs/2026-12-20-headless-sway-tests-design.md.

mod headless;

use base64::Engine;
use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use headless::*;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SEC: Duration = Duration::from_secs(1);
/// The quick-add field. Clicking it changes nothing, so it is where a test parks the
/// pointer (a pointer left on a button brings up a tooltip over the list) and where it
/// clicks to give the popup the focus back.
const FIELD: (i32, i32) = (950, 48);

// ---- helpers -------------------------------------------------------------------

/// Each vdirsyncer call so far as one line: `sync fastmail_cal/a`.
fn lines(w: &World) -> Vec<String> {
    w.calls().iter().map(|c| c.args.join(" ")).collect()
}

/// Waits until vdirsyncer has been called `n` times and every call has ended.
#[track_caller]
fn calls_done(w: &World, n: usize) -> Vec<Call> {
    let done = eventually(10 * SEC, || w.calls().len() >= n && w.calls().iter().all(|c| c.exit.is_some()));
    let calls = w.calls();
    assert!(done && calls.len() == n, "wanted {n} finished vdirsyncer calls, got {calls:?}");
    calls
}

fn exits(calls: &[Call]) -> Vec<i32> {
    calls.iter().map(|c| c.exit.unwrap_or(-1)).collect()
}

fn cal_dir(w: &World, id: &str) -> PathBuf {
    w.dir.join("home/.local/share/calendars/fastmail").join(id)
}

/// The text of every event file in a calendar.
fn events_in(w: &World, id: &str) -> Vec<String> {
    let files = std::fs::read_dir(cal_dir(w, id)).into_iter().flatten().flatten().map(|e| e.path());
    files.filter(|p| p.extension().is_some_and(|x| x == "ics")).filter_map(|p| std::fs::read_to_string(p).ok()).collect()
}

fn today() -> NaiveDate {
    now().date()
}

fn noon() -> NaiveDateTime {
    today().and_hms_opt(12, 0, 0).unwrap()
}

/// True if the event starts at `hms` ("150000") on `day`.
fn starts(ics: &str, day: NaiveDate, hms: &str) -> bool {
    ics.lines().any(|l| l.starts_with("DTSTART") && l.ends_with(&format!(":{}T{hms}", day.format("%Y%m%d"))))
}

/// The list's hash once it has not changed for 300 ms: the first frames after opening
/// show "Loading…".
fn steady_list() -> u64 {
    for _ in 0..15 {
        let hash = list_hash();
        if !eventually(Duration::from_millis(300), || list_hash() != hash) {
            return hash;
        }
    }
    panic!("the list never stopped changing");
}

// ---- S1–S6: the sync and its red icon ------------------------------------------------

/// S1: opening runs one event sync, and no metasync.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s1_opening_syncs_once() {
    let w = World::new("s1");
    w.calendar("a", "A");
    let started = Instant::now();
    let _app = w.open();
    wait_until("exactly one `sync` within 2 s of starting", (2 * SEC).saturating_sub(started.elapsed()), || lines(&w) == ["sync"]);
    holds_for("no other call follows the opening sync", SEC, || lines(&w) == ["sync"]);
}

/// S2: a failed sync shows; a good one clears it.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s2_failed_sync_shows_and_a_good_one_clears_it() {
    let w = World::new("s2");
    w.calendar("a", "A");
    w.scenario("sync", "exit 1");
    let _app = w.open();
    wait_until("the refresh icon to turn red after the failed opening sync", 3 * SEC, footer_is_red);
    w.scenario("sync", "exit 0");
    click(at::SYNC_BUTTON);
    let calls = calls_done(&w, 3);
    assert_eq!(lines(&w), ["sync", "sync", "metasync"]);
    assert_eq!(exits(&calls), [1, 0, 0]);
    wait_until("the red to clear after a good sync", 3 * SEC, || !footer_is_red());
}

/// S3: the metasync runs even when the sync failed, and its success does not hide the failure.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s3_metasync_runs_after_a_failed_sync() {
    let w = World::new("s3");
    w.calendar("a", "A");
    let _app = w.open();
    calls_done(&w, 1);
    holds_for("not red after a good opening sync", SEC / 2, || !footer_is_red());
    w.scenario("sync", "exit 1");
    w.scenario("metasync", "exit 0");
    click(at::SYNC_BUTTON);
    let calls = calls_done(&w, 3);
    assert_eq!(lines(&w), ["sync", "sync", "metasync"]);
    assert_eq!(exits(&calls), [0, 1, 0]);
    wait_until("the refresh icon to turn red", 3 * SEC, footer_is_red);
}

/// S4: a failed metasync alone also shows.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s4_failed_metasync_alone_shows() {
    let w = World::new("s4");
    w.calendar("a", "A");
    w.scenario("metasync", "exit 1");
    let _app = w.open();
    calls_done(&w, 1);
    holds_for("not red after a good opening sync", SEC / 2, || !footer_is_red());
    click(at::SYNC_BUTTON);
    assert_eq!(exits(&calls_done(&w, 3)), [0, 0, 1]);
    wait_until("the refresh icon to turn red", 3 * SEC, footer_is_red);
}

/// S5: the list reloads after a failed sync (one bad calendar fails the run, the rest synced).
#[test]
#[ignore = "needs scripts/test-headless"]
fn s5_list_reloads_after_a_failed_sync() {
    let w = World::new("s5");
    w.calendar("a", "A");
    // What the server has: kept outside the calendar until the stub's sync brings it.
    std::fs::rename(w.event("a", "new", "From the server", noon(), 60), w.dir.join("new.ics")).unwrap();
    w.scenario("sync", r#"sleep 2; cp "$WORLD/new.ics" "$HOME/.local/share/calendars/fastmail/a/" || exit 9; exit 1"#);
    click(FIELD); // park the pointer (on the filler: no popup yet)
    let _app = w.open();
    let before = steady_list();
    assert_eq!(w.calls().first().map(|c| c.exit), Some(None), "the sync should still be running: the list was read too late");
    assert_eq!(exits(&calls_done(&w, 1)), [1]);
    wait_until("the list to show the event the failed sync brought", 3 * SEC, || list_hash() != before);
    wait_until("the refresh icon to turn red", 3 * SEC, footer_is_red);
}

/// S6: the icon stays red while a retry runs.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s6_stays_red_while_a_retry_runs() {
    let w = World::new("s6");
    w.calendar("a", "A");
    w.scenario("sync", "exit 1");
    let _app = w.open();
    wait_until("the refresh icon to turn red after the failed opening sync", 3 * SEC, footer_is_red);
    w.scenario("sync", "sleep 3");
    click(at::SYNC_BUTTON);
    holds_for("red for 1 s after the click", SEC, footer_is_red);
    assert_eq!(w.calls().get(1).map(|c| c.exit), Some(None), "the retry should still be running");
    assert_eq!(exits(&calls_done(&w, 3)), [1, 0, 0]);
    wait_until("the red to clear once the retry has ended", 3 * SEC, || !footer_is_red());
}

// ---- S7–S9, S14: quick add ---------------------------------------------------------

/// S7: quick add writes one file, syncs twice (the second brings the default reminders),
/// and leaves no dead process.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s7_quick_add_writes_one_file_and_syncs_twice() {
    let w = World::new("s7");
    w.calendar("a", "A");
    let app = w.open();
    calls_done(&w, 1);
    type_text("Dentist tomorrow 3pm\n");
    wait_until("the new event's file", 2 * SEC, || !events_in(&w, "a").is_empty());
    let files = events_in(&w, "a");
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].contains("SUMMARY:Dentist") && starts(&files[0], today() + TimeDelta::days(1), "150000"), "{}", files[0]);
    calls_done(&w, 3);
    assert_eq!(lines(&w), ["sync", "sync", "sync"]);
    wait_until("the app to have no child process, running or dead", 2 * SEC, || app.children().is_empty());
    // The field was cleared, so there is nothing to add again.
    key("enter");
    holds_for("a second Enter adds nothing", SEC, || events_in(&w, "a").len() == 1 && w.calls().len() == 3);
}

/// S8: bad input writes nothing.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s8_bad_input_writes_nothing() {
    let w = World::new("s8");
    w.calendar("a", "A");
    let _app = w.open();
    calls_done(&w, 1);
    type_text("nothing here\n");
    holds_for("no file and no call", SEC, || events_in(&w, "a").is_empty() && w.calls().len() == 1);
}

/// S9: the parser fixes hold end to end: "12-12:30" is noon, and a range of days with a
/// time is refused.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s9_parser_fixes_hold_end_to_end() {
    let w = World::new("s9");
    w.calendar("a", "A");
    let _app = w.open();
    calls_done(&w, 1);
    type_text("Lunch 12-12:30\n");
    wait_until("Lunch's file", 2 * SEC, || !events_in(&w, "a").is_empty());
    let lunch = &events_in(&w, "a")[0];
    assert!(lunch.lines().any(|l| l.starts_with("DTSTART") && l.ends_with("T120000")), "{lunch}");
    calls_done(&w, 3);
    type_text("Trip dec 20 - dec 27 9am\n");
    holds_for("no file for the trip", SEC, || events_in(&w, "a").len() == 1 && w.calls().len() == 3);
}

/// S21: Enter that arrives in the same burst as the last typed character saves the whole
/// text, not the text before that character. Without its last character the first input
/// is no event at all, and the second is one with the wrong title. (Found by S9 failing
/// one run in three: Enter was handled before the field took in the frame's characters.)
#[test]
#[ignore = "needs scripts/test-headless"]
fn s21_enter_right_after_the_last_character_uses_the_whole_text() {
    let w = World::new("s21");
    w.calendar("a", "A");
    let _app = w.open();
    calls_done(&w, 1);
    let titled = |summary: &str| events_in(&w, "a").iter().filter(|e| e.lines().any(|l| l == summary)).count();
    for round in 1..=8 {
        for (text, summary) in [("Lunch 12-12:30", "SUMMARY:Lunch"), ("Call 10am tomorrow", "SUMMARY:Call")] {
            type_text(&format!("{text}\n"));
            wait_until(&format!("\"{text}\" to be saved as typed, round {round}"), 2 * SEC, || titled(summary) == round);
        }
    }
    assert_eq!(events_in(&w, "a").len(), 16, "an event beyond the sixteen typed");
}

/// S14: the default calendar, tags and read-only names route quick adds.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s14_default_tags_and_read_only_route_quick_adds() {
    let w = World::new("s14");
    w.calendar("a", "A");
    w.calendar("b", "B");
    w.calendar("h", "Holidays in United States");
    std::fs::write(w.fantical_config("default"), "b").unwrap();
    let _app = w.open();
    calls_done(&w, 1);
    let counts = || ["a", "b", "h"].map(|id| events_in(&w, id).len());
    type_text("x tomorrow 3pm\n");
    wait_until("x in the default calendar B", 2 * SEC, || counts() == [0, 1, 0]);
    type_text("y tomorrow 3pm #a\n");
    wait_until("y in the tagged calendar A", 2 * SEC, || counts() == [1, 1, 0]);
    type_text("z tomorrow #hol\n");
    holds_for("nothing written for a read-only calendar", SEC, || counts() == [1, 1, 0]);
}

// ---- S10–S13: hidden calendars -----------------------------------------------------

/// S10: with some calendars hidden, only the shown ones are named to vdirsyncer, and the
/// hidden one's events do not show.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s10_hidden_calendars_are_not_synced_or_shown() {
    // The calls, and the list as it ends up, after opening and one click on the sync button.
    let run = |name: &str, with_hidden_b: bool| {
        let w = World::new(name);
        w.calendar("a", "A");
        w.event("a", "ea", "In A", noon(), 60);
        if with_hidden_b {
            w.calendar("b", "B");
            w.event("b", "eb", "In B", noon() + TimeDelta::hours(2), 60);
            std::fs::write(w.fantical_config("hidden"), "b\n").unwrap();
        }
        let _app = w.open();
        calls_done(&w, 1);
        click(at::SYNC_BUTTON);
        calls_done(&w, 3);
        click(FIELD); // off the button, whose tooltip would cover part of the list
        (lines(&w), steady_list())
    };
    let (_, only_a) = run("s10-only-a", false);
    let (calls, b_hidden) = run("s10", true);
    assert_eq!(calls, ["sync fastmail_cal/a", "sync fastmail_cal/a", "metasync fastmail_cal/a"]);
    assert_eq!(b_hidden, only_a, "the list differs from that of a world with calendar A alone: B's event shows");
}

/// S11: with none hidden, the calls have no arguments.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s11_nothing_hidden_syncs_everything() {
    let w = World::new("s11");
    w.calendar("a", "A");
    w.calendar("b", "B");
    let _app = w.open();
    calls_done(&w, 1);
    click(at::SYNC_BUTTON);
    calls_done(&w, 3);
    assert_eq!(lines(&w), ["sync", "sync", "metasync"]);
}

/// S12: with all hidden, nothing runs and nothing turns red.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s12_all_hidden_runs_nothing() {
    let w = World::new("s12");
    w.calendar("a", "A");
    w.calendar("b", "B");
    std::fs::write(w.fantical_config("hidden"), "a\nb\n").unwrap();
    let _app = w.open();
    click(at::SYNC_BUTTON);
    holds_for("no vdirsyncer call and no red", SEC, || w.calls().is_empty() && !footer_is_red());
}

/// S13: unchecking a calendar in settings writes the file, and the next sync skips it.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s13_unchecking_a_calendar_hides_it() {
    let w = World::new("s13");
    w.calendar("a", "A");
    w.calendar("b", "B");
    let _app = w.open();
    calls_done(&w, 1);
    click(at::GEAR);
    click(at::checkbox(1));
    let hidden = w.fantical_config("hidden");
    wait_until("`hidden` to hold b", 2 * SEC, || std::fs::read_to_string(&hidden).is_ok_and(|s| s == "b\n"));
    click(at::BACK);
    click(at::SYNC_BUTTON);
    calls_done(&w, 3);
    assert_eq!(lines(&w), ["sync", "sync fastmail_cal/a", "metasync fastmail_cal/a"]);
}

// ---- S15–S17: focus, stderr, closing -------------------------------------------------

/// S15: regaining focus syncs again only after 30 s. Slow: about 35 s.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s15_regaining_focus_syncs_only_after_30_s() {
    let w = World::new("s15"); // focus follows the pointer for the app: a blur does not close it
    w.calendar("a", "A");
    // Without it the app is told it lost the keyboard after every input call and got it
    // back on the next one, wherever sway's focus is.
    let _keyboard = hold_keyboard(&w);
    let app = w.open();
    let opened = Instant::now(); // the app counts from its start, a little earlier
    calls_done(&w, 1);
    let focused = |want: bool| app.window().is_some_and(|win| win.focused == want);
    let blur_and_back = || {
        let calls = w.calls().len();
        click(at::FILLER);
        wait_until("the popup to lose focus", 2 * SEC, || focused(false));
        holds_for("no sync on losing focus", SEC / 2, || w.calls().len() == calls);
        click(FIELD);
        wait_until("the popup to have focus again", 2 * SEC, || focused(true));
    };
    blur_and_back();
    holds_for("no sync on regaining focus soon after one", SEC, || w.calls().len() == 1);
    holds_for("no sync while nothing happens", (31 * SEC).saturating_sub(opened.elapsed()), || w.calls().len() == 1);
    blur_and_back();
    calls_done(&w, 2);
    holds_for("exactly one more sync, and no metasync", SEC, || lines(&w) == ["sync", "sync"]);
}

/// S16: vdirsyncer's error text reaches the launcher's log.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s16_vdirsyncer_stderr_reaches_the_log() {
    let w = World::new("s16");
    w.calendar("a", "A");
    w.scenario("sync", "echo 'error: S16-MARKER from vdirsyncer' >&2; exit 1");
    let app = w.open();
    wait_until("the marker in app-stderr.log", 3 * SEC, || app.stderr().contains("S16-MARKER"));
}

/// S17: a sync still finishes when the popup closes under it.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s17_sync_outlives_the_popup() {
    let w = World::new("s17");
    w.calendar("a", "A");
    w.scenario("sync", "sleep 2");
    let app = w.open();
    wait_until("the opening sync to start", 2 * SEC, || w.calls().len() == 1);
    key("escape");
    wait_until("the popup to close", 2 * SEC, || !app.alive());
    assert_eq!(w.calls()[0].exit, None, "the sync should still be running when the popup has gone");
    wait_until("the sync's end line", 5 * SEC, || w.calls()[0].exit == Some(0));
}

// ---- S18, S20: Discover ------------------------------------------------------------

/// S18: Discover says yes, then syncs events, names and colours; the new calendar can be used.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s18_discover_says_yes_then_syncs() {
    let w = World::new("s18");
    w.calendar("a", "A");
    w.calendar("b", "B");
    w.scenario("discover", r##"d="$HOME/.local/share/calendars/fastmail/c"; mkdir "$d" && printf Gamma >"$d/displayname" && printf '#89b4fa' >"$d/color" || exit 9"##);
    let app = w.open();
    calls_done(&w, 1);
    click(at::GEAR);
    click(at::discover(2));
    let calls = calls_done(&w, 4);
    assert_eq!(lines(&w), ["sync", "discover", "sync", "metasync"]);
    assert_eq!(exits(&calls), [0, 0, 0, 0]);
    assert!(calls[1].yes_lines > 0, "discover got no `y` on stdin");
    // The last step of Discover, the question to the server, fails here (no vdirsyncer
    // config in this world) and says so; the reload follows it.
    wait_until("Discover to finish", 3 * SEC, || app.stderr().contains("calendar permissions"));
    click(at::BACK);
    type_text("x tomorrow 3pm #gamma\n");
    wait_until("x's file in the discovered calendar", 2 * SEC, || events_in(&w, "c").len() == 1);
    assert!(events_in(&w, "a").is_empty() && events_in(&w, "b").is_empty());
}

/// A stand-in CalDAV server on a free local port: answers every request with `status`
/// and `body`, and hands over what it was sent. Dropping it stops it.
struct Server {
    port: u16,
    requests: mpsc::Receiver<String>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn serve(status: &'static str, body: String) -> Server {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap(); // so the thread can see `stop`
    let port = listener.local_addr().unwrap().port();
    let (tx, requests) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let thread = std::thread::spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(2 * SEC));
            let (mut got, mut buf) = (Vec::new(), [0; 4096]);
            // The request is complete once its body (the app's question) has arrived.
            while !String::from_utf8_lossy(&got).ends_with("</d:propfind>") {
                match stream.read(&mut buf) {
                    Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = tx.send(String::from_utf8_lossy(&got).into_owned());
        }
    });
    Server { port, requests, stop, thread: Some(thread) }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

const LOGIN: &str = "me@x.org:s3cret";

/// The world's vdirsyncer config and cached collection list, as `src/permissions.rs`
/// reads them: an account whose calendars `a` and `b` live under `/dav/` on the stand-in
/// server.
fn caldav_account(w: &World, port: u16) {
    let status = w.dir.join("status");
    let (user, password) = LOGIN.split_once(':').unwrap();
    let config = format!(
        "[general]\nstatus_path = \"{}\"\n\n[pair fastmail_cal]\na = \"l\"\nb = \"r\"\ncollections = [\"from b\"]\n\n\
         [storage l]\ntype = \"filesystem\"\n\n[storage r]\ntype = \"caldav\"\nusername = \"{user}\"\npassword = \"{password}\"\n",
        status.display()
    );
    let entry = |id: &str| serde_json::json!([id, [{"collection": id}, {"collection": id, "url": format!("http://127.0.0.1:{port}/dav/{id}/")}]]);
    let cache = serde_json::json!({"collections": [entry("a"), entry("b")]});
    let config_dir = w.dir.join("home/.config/vdirsyncer");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&status).unwrap();
    std::fs::write(config_dir.join("config"), config).unwrap();
    std::fs::write(status.join("fastmail_cal.collections"), cache.to_string()).unwrap();
}

/// The server's answer: our privileges on each collection.
fn multistatus(collections: &[(&str, &[&str])]) -> String {
    let response = |(href, privileges): &(&str, &[&str])| {
        let held: String = privileges.iter().map(|p| format!("<d:privilege><d:{p}/></d:privilege>")).collect();
        format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:current-user-privilege-set>{held}</d:current-user-privilege-set></d:prop></d:propstat></d:response>")
    };
    format!(r#"<d:multistatus xmlns:d="DAV:">{}</d:multistatus>"#, collections.iter().map(response).collect::<String>())
}

/// What Fastmail sends for an ordinary calendar, and for a subscribed feed (no `bind`).
const MINE: &[&str] = &["read", "write", "write-content", "bind", "unbind"];
const FEED: &[&str] = &["read", "read-free-busy", "write-properties-resource", "admin"];

/// S20: Discover asks the server which calendars we may only read, and quick add then
/// refuses them.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s20_discover_asks_the_server_what_is_read_only() {
    let w = World::new("s20");
    w.calendar("a", "A");
    w.calendar("b", "B");
    let server = serve("207 Multi-Status", multistatus(&[("/dav/", MINE), ("/dav/a/", MINE), ("/dav/b/", FEED)]));
    caldav_account(&w, server.port);
    let _app = w.open();
    calls_done(&w, 1);
    click(at::GEAR);
    click(at::discover(2));
    let request = server.requests.recv_timeout(5 * SEC).expect("no request reached the stand-in server").to_lowercase();
    assert!(request.starts_with("propfind /dav/ http/1.1\r\n"), "{request}");
    assert!(request.contains("\r\ndepth: 1\r\n"), "{request}");
    let login = base64::engine::general_purpose::STANDARD.encode(LOGIN).to_lowercase();
    assert!(request.contains(&format!("\r\nauthorization: basic {login}\r\n")), "{request}");
    let readonly = w.fantical_config("readonly");
    wait_until("`readonly` to hold b", 2 * SEC, || std::fs::read_to_string(&readonly).is_ok_and(|s| s == "b\n"));
    click(at::BACK);
    type_text("x tomorrow 3pm #b\n");
    holds_for("nothing is written into the read-only B", SEC, || events_in(&w, "b").is_empty());
    assert!(events_in(&w, "a").is_empty(), "x went into A");
    assert!(server.requests.try_recv().is_err(), "the server was asked more than once");
}

/// S20, second half: when the server refuses (401), the last answer is kept.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s20_a_refusal_keeps_the_last_answer() {
    let w = World::new("s20-401");
    w.calendar("a", "A");
    w.calendar("b", "B");
    let server = serve("401 Unauthorized", String::new());
    caldav_account(&w, server.port);
    let readonly = w.fantical_config("readonly");
    std::fs::write(&readonly, "a\n").unwrap();
    let app = w.open();
    calls_done(&w, 1);
    click(at::GEAR);
    click(at::discover(2));
    server.requests.recv_timeout(5 * SEC).expect("no request reached the stand-in server");
    wait_until("the app to report the refusal", 3 * SEC, || app.stderr().contains("calendar permissions"));
    holds_for("`readonly` is left as it was", SEC / 2, || std::fs::read_to_string(&readonly).is_ok_and(|s| s == "a\n"));
}

// ---- S19: load time -----------------------------------------------------------------

/// S19: 3,300 files (100 of them daily rules) load fast: the list is drawn within 2 s.
#[test]
#[ignore = "needs scripts/test-headless"]
fn s19_3300_files_load_within_2_s() {
    click(FIELD); // park the pointer (on the filler: no popup yet)

    // The "Loading…" frame, from a world whose load never ends: reading a FIFO blocks.
    let loading = {
        let stuck = World::new("s19-loading");
        let fifo = stuck.calendar("a", "A").join("stuck.ics");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let _app = stuck.open();
        steady_list()
    };

    let w = World::new("s19");
    w.calendar("a", "A");
    // 3,200 single events, four a day for 400 days either side of today.
    for i in 0..3200_i64 {
        let day = today() + TimeDelta::days(i % 800 - 400);
        w.event("a", &format!("e{i}"), &format!("Event {i}"), day.and_hms_opt(8 + (i / 800) as u32, 0, 0).unwrap(), 30);
    }
    // 100 that repeat daily, begun a year ago.
    for i in 0..100_i64 {
        let start = (today() - TimeDelta::days(365)).and_hms_opt(0, 5, 0).unwrap() + TimeDelta::minutes(i * 10);
        let path = w.event("a", &format!("d{i}"), &format!("Daily {i}"), start, 5);
        let ics = std::fs::read_to_string(&path).unwrap().replace("END:VEVENT", "RRULE:FREQ=DAILY\r\nEND:VEVENT");
        std::fs::write(&path, ics).unwrap();
    }
    assert_eq!(events_in(&w, "a").len(), 3300);

    // What the drawn list looks like, read with all the time it needs.
    let drawn = {
        let _app = w.open();
        wait_until("the list to be drawn at all", 10 * SEC, || list_hash() != loading);
        steady_list()
    };
    assert_ne!(drawn, loading);

    // Now on the clock. It starts before the app does, which is stricter than "within
    // 2 s of the window appearing".
    let started = Instant::now();
    let _app = w.open();
    let appeared = started.elapsed();
    let in_time = eventually((2 * SEC).saturating_sub(appeared), || list_hash() == drawn);
    assert!(in_time, "the list was not drawn 2 s after starting (the window appeared after {appeared:?})");
}
