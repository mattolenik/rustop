//! Writing new events (Draft -> .ics text -> file in the calendar dir), replacing a file whose
//! reminders were edited (`edit`), and running vdirsyncer.
//! Hand-written ICS (not calcard's builder): the output is tiny and fixed-shape,
//! and escaping + folding is ~20 lines versus the builder's nested component types.
use crate::events::{self, Calendar};
use crate::permissions;
use crate::quickadd::{Draft, Repeat, When};
use chrono::{DateTime, NaiveDateTime, TimeDelta, TimeZone, Utc};
use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\r', "").replace('\n', "\\n")
}

/// Append one content line, folded at 75 octets on char boundaries.
pub(crate) fn push_line(out: &mut String, line: &str) {
    let (mut len, mut first) = (0, true);
    for ch in line.chars() {
        let limit = if first { 75 } else { 74 };
        if len + ch.len_utf8() > limit {
            out.push_str("\r\n ");
            (len, first) = (0, false);
        }
        out.push(ch);
        len += ch.len_utf8();
    }
    out.push_str("\r\n");
}

/// A reminder's lines, unfolded: a new event's and one added to a file later.
pub fn alarm_lines(title: &str, before: TimeDelta) -> [String; 5] {
    [
        "BEGIN:VALARM".into(),
        "ACTION:DISPLAY".into(),
        format!("DESCRIPTION:{}", escape(title)),
        format!("TRIGGER:-PT{}M", before.num_minutes()),
        "END:VALARM".into(),
    ]
}

pub fn to_ics(d: &Draft, uid: &str, local: chrono_tz::Tz, now_utc: DateTime<Utc>) -> String {
    let fmt = |t: NaiveDateTime| t.format("%Y%m%dT%H%M%S").to_string();
    let mut l = vec![
        "BEGIN:VCALENDAR".into(),
        "VERSION:2.0".into(),
        "PRODID:-//olenik//fantical//EN".into(),
        "BEGIN:VEVENT".into(),
        format!("UID:{}", escape(uid)),
        format!("DTSTAMP:{}Z", fmt(now_utc.naive_utc())),
        format!("SUMMARY:{}", escape(&d.title)),
    ];
    let all_day = matches!(d.when, When::AllDay { .. });
    match d.when {
        When::Timed { start, end } => {
            l.push(format!("DTSTART;TZID={}:{}", local.name(), fmt(start)));
            l.push(format!("DTEND;TZID={}:{}", local.name(), fmt(end)));
        }
        When::AllDay { first, last } => {
            l.push(format!("DTSTART;VALUE=DATE:{}", first.format("%Y%m%d")));
            l.push(format!("DTEND;VALUE=DATE:{}", (last + TimeDelta::days(1)).format("%Y%m%d")));
        }
    }
    for (k, v) in [("LOCATION", &d.location), ("DESCRIPTION", &d.notes)] {
        if let Some(v) = v {
            l.push(format!("{k}:{}", escape(v)));
        }
    }
    if let Some(r) = d.repeat {
        let freq = match r {
            Repeat::Daily => "DAILY",
            Repeat::Weekly => "WEEKLY",
            Repeat::Monthly => "MONTHLY",
            Repeat::Yearly => "YEARLY",
        };
        let mut rule = format!("RRULE:FREQ={freq}");
        if let Some(u) = d.until {
            if all_day {
                rule += &format!(";UNTIL={}", u.format("%Y%m%d"));
            } else {
                let end = u.and_hms_opt(23, 59, 59).unwrap();
                // Nonexistent local time (DST gap) is impossible at 23:59:59; fall back to naive-as-UTC.
                let utc = local.from_local_datetime(&end).earliest().map_or(end, |t| t.naive_utc());
                rule += &format!(";UNTIL={}Z", fmt(utc));
            }
        }
        l.push(rule);
    }
    match d.alarm {
        Some(a) => l.extend(alarm_lines(&d.title, a)),
        // Fastmail's own marker: the server adds the calendar's default reminders, as set in
        // its settings, to what it stores. Our file keeps only this line; other servers ignore it.
        None => l.push("X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:TRUE".into()),
    }
    l.extend(["END:VEVENT".into(), "END:VCALENDAR".into()]);
    let mut out = String::new();
    for line in &l {
        push_line(&mut out, line);
    }
    out
}

/// Beside `dest`, not ending in `.ics` so the loader and vdirsyncer skip it; the pid keeps two copies apart.
fn temp_path(dest: &Path) -> PathBuf {
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    dest.with_file_name(format!(".{name}.{}.tmp", std::process::id()))
}

/// Puts `contents` at `dest` in one step, on disk and readable by us only, as vdirsyncer keeps events.
/// `wanted` is asked once they are on disk, just before the rename; Ok(false) from it leaves `dest` alone.
fn replace(dest: &Path, contents: &str, wanted: impl FnOnce() -> std::io::Result<bool>) -> std::io::Result<bool> {
    let tmp = temp_path(dest);
    // A crash's leftover would keep its own mode; `create_new` insists on a new file.
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::File::options().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(contents.as_bytes())
        .and_then(|()| f.sync_all())
        .and_then(|()| wanted())
        .and_then(|go| if go { std::fs::rename(&tmp, dest).map(|()| true) } else { std::fs::remove_file(&tmp).map(|()| false) })
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// Write `<uid>.ics`; never overwrites an existing event.
pub fn save(dir: &Path, uid: &str, ics: &str) -> std::io::Result<PathBuf> {
    let dest = dir.join(format!("{uid}.ics"));
    if dest.exists() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    replace(&dest, ics, || Ok(true))?;
    Ok(dest)
}

/// Reads the file again, applies `change` and replaces it. Ok(false), nothing written:
/// the file is gone or changes while this runs, or `change` no longer finds what it was to change.
pub fn edit(path: &Path, change: impl FnOnce(&str) -> Option<String>) -> std::io::Result<bool> {
    // Strict, unlike the loader: lossily decoded text must never be written back.
    let old = match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        read => read?,
    };
    let Some(new) = change(&old) else { return Ok(false) };
    // The fsync takes as long as the disk does, and a pull may land in it: look again.
    // shortcut: a pull between this second read and the rename is overwritten, here and then on the server too; lock against vdirsyncer if that ever shows
    replace(path, &new, || match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        now => Ok(now? == old.as_bytes()),
    })
}

// shortcut: the pair name is the one in Matt's vdirsyncer config, read it from there if it changes
pub const PAIR: &str = "fastmail_cal";

/// What to pass `vdirsyncer sync` so it skips the hidden calendars: nothing when none
/// is hidden, and None (don't sync) when all are, since no arguments means everything.
/// The calendars are the ones vdirsyncer knows (`known`), not the `local` folders: one
/// name it has no collection for (the folder of a calendar since deleted on the server)
/// and it refuses the whole run. The folders stand in only when `known` is empty: its
/// cache could not be read, or lists nothing.
fn sync_args(known: &[String], local: &[String], hidden: &BTreeSet<String>) -> Option<Vec<String>> {
    let ids = if known.is_empty() { local } else { known };
    let (skip, shown): (Vec<_>, Vec<_>) = ids.iter().partition(|id| hidden.contains(*id));
    if skip.is_empty() {
        return Some(Vec::new());
    }
    (!shown.is_empty()).then(|| shown.iter().map(|id| format!("{PAIR}/{id}")).collect())
}

/// `vdirsyncer sync` or `vdirsyncer metasync`, limited to the shown calendars.
fn vdirsyncer(sub: &str) -> Option<std::process::Command> {
    use std::process::{Command, Stdio};
    let local: Vec<String> = events::calendar_dirs(&events::data_root())
        .iter()
        .filter_map(|d| Some(d.file_name()?.to_string_lossy().into_owned()))
        .collect();
    let mut cmd = Command::new("vdirsyncer");
    cmd.arg(sub).args(sync_args(&permissions::known(), &local, &events::read_hidden())?);
    // stderr is inherited: why a sync failed lands in the launcher's log.
    cmd.stdin(Stdio::null()).stdout(Stdio::null());
    Some(cmd)
}

/// Runs it and waits; true if it succeeded or there was nothing to sync (every
/// calendar vdirsyncer knows is hidden), false offline or if vdirsyncer is missing.
fn run(sub: &str) -> bool {
    vdirsyncer(sub).is_none_or(|mut cmd| cmd.status().is_ok_and(|s| s.success()))
}

/// Events.
pub fn sync_now() -> bool {
    run("sync")
}

/// Calendar names and colours, which `sync` leaves alone.
pub fn metasync_now() -> bool {
    run("metasync")
}

/// Runs `vdirsyncer discover` for every pair and says yes to each "create it?" prompt,
/// so a calendar added on the server gets its local folder. True if it succeeded.
// shortcut: yes is right only while every pair has `collections = ["from b"]`, where the only
// thing to create is a local folder; with "from a" it would create calendars on the server.
pub fn discover_now() -> bool {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("vdirsyncer");
    cmd.arg("discover").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else { return false };
    // More answers than there will be prompts; 200 bytes fit the pipe, so this cannot block.
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all("y\n".repeat(100).as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
}

/// Writes the event's file and returns its uid; the caller starts the sync.
pub fn create(d: &Draft, cal: &Calendar, local: chrono_tz::Tz) -> std::io::Result<String> {
    let uid = uuid::Uuid::new_v4().to_string();
    save(&cal.dir, &uid, &to_ics(d, &uid, local, Utc::now()))?;
    Ok(uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{from_texts, occurrences};
    use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
    use chrono_tz::America::Los_Angeles as LA;
    use std::os::unix::fs::PermissionsExt;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }
    fn dt(y: i32, m: u32, day: u32, h: u32) -> NaiveDateTime {
        d(y, m, day).and_hms_opt(h, 0, 0).unwrap()
    }
    fn draft(title: &str, when: When) -> Draft {
        Draft { title: title.into(), when, repeat: None, until: None, calendar_tag: None, alarm: None, location: None, notes: None }
    }
    fn cal() -> Calendar {
        Calendar { name: "A".into(), color: None, dir: PathBuf::new(), read_only: false, hidden: false }
    }
    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap()
    }
    fn back(ics: String, from: NaiveDate, to: NaiveDate) -> Vec<crate::events::Occurrence> {
        occurrences(&from_texts(vec![cal()], vec![(0, PathBuf::new(), ics)]), from, to, LA)
    }

    #[test]
    fn roundtrip_timed() {
        let mut dr = draft("Birthday party", When::Timed { start: dt(2026, 12, 5, 20), end: dt(2026, 12, 6, 1) });
        dr.location = Some("Alex's place".into());
        dr.notes = Some("bring cake".into());
        dr.alarm = Some(TimeDelta::minutes(15));
        let ics = to_ics(&dr, "u1", LA, now());
        assert!(ics.contains("TRIGGER:-PT15M"), "{ics}");
        // A typed reminder stands instead of the server's defaults; none typed asks for them.
        assert!(!ics.contains("USEDEFAULTALERTS"), "{ics}");
        dr.alarm = None;
        let asks = to_ics(&dr, "u1", LA, now());
        assert!(asks.contains("\r\nX-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:TRUE\r\n") && !asks.contains("VALARM"), "{asks}");
        assert_eq!(back(asks, d(2026, 12, 5), d(2026, 12, 7)).len(), 1);
        let o = back(ics, d(2026, 12, 5), d(2026, 12, 7));
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].title, "Birthday party");
        assert_eq!((o[0].start, o[0].end), (dt(2026, 12, 5, 20), dt(2026, 12, 6, 1)));
        assert_eq!(o[0].location.as_deref(), Some("Alex's place"));
        assert_eq!(o[0].description.as_deref(), Some("bring cake"));
    }

    #[test]
    fn roundtrip_all_day_repeat() {
        let mut dr = draft("Pay rent", When::AllDay { first: d(2026, 12, 1), last: d(2026, 12, 1) });
        dr.repeat = Some(Repeat::Monthly);
        dr.until = Some(d(2027, 6, 1));
        let o = back(to_ics(&dr, "u2", LA, now()), d(2026, 12, 1), d(2027, 7, 1));
        let got: Vec<_> = o.iter().map(|o| o.start.date()).collect();
        let want: Vec<_> = (0..7u32).map(|i| d(2026 + i.div_ceil(12) as i32, (11 + i) % 12 + 1, 1)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn roundtrip_escaping() {
        let title = format!("Café, \"A; B\" \\ 🎉 {}", "x".repeat(60));
        let mut dr = draft(&title, When::Timed { start: dt(2026, 12, 5, 9), end: dt(2026, 12, 5, 10) });
        dr.notes = Some("line1\nline2".into());
        let ics = to_ics(&dr, "u3", LA, now());
        assert!(ics.lines().all(|l| l.len() <= 75), "{ics}");
        let o = back(ics, d(2026, 12, 5), d(2026, 12, 6));
        assert_eq!(o[0].title, title);
        assert_eq!(o[0].description.as_deref(), Some("line1\nline2"));
    }

    /// `sync_args` of ids given as `&str`s, as the text after `sync`.
    fn args(known: &[&str], local: &[&str], hidden: &[&str]) -> Option<String> {
        let ids = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        sync_args(&ids(known), &ids(local), &ids(hidden).into_iter().collect()).map(|args| args.join(" "))
    }

    #[test]
    fn sync_skips_hidden_calendars() {
        let hide = |h: &[&str]| args(&["a", "b"], &["a", "b"], h);
        assert_eq!(hide(&[]).as_deref(), Some(""));
        assert_eq!(hide(&["gone"]).as_deref(), Some("")); // a stale id hides nothing
        assert_eq!(hide(&["b"]).as_deref(), Some("fastmail_cal/a"));
        assert_eq!(hide(&["a", "b"]), None);
    }

    #[test]
    fn sync_names_only_calendars_vdirsyncer_knows() {
        // `s` is a local folder vdirsyncer has no collection for: never named, hidden or not.
        assert_eq!(args(&["a", "b"], &["a", "b", "s"], &["b"]).as_deref(), Some("fastmail_cal/a"));
        assert_eq!(args(&["a", "b"], &["a", "b", "s"], &["b", "s"]).as_deref(), Some("fastmail_cal/a"));
        // Hiding it alone hides nothing vdirsyncer would sync, and it does not count as shown.
        assert_eq!(args(&["a"], &["a", "s"], &["s"]).as_deref(), Some(""));
        assert_eq!(args(&["a", "b"], &["a", "b", "s"], &["a", "b"]), None);
        // A calendar it knows is named even without a folder, as a bare `sync` would take it.
        assert_eq!(args(&["a", "b", "c"], &["a", "b"], &["b"]).as_deref(), Some("fastmail_cal/a fastmail_cal/c"));
        // Its cache could not be read: the local folders, as before.
        assert_eq!(args(&[], &["a", "b", "s"], &["b"]).as_deref(), Some("fastmail_cal/a fastmail_cal/s"));
        assert_eq!(args(&[], &["a", "b"], &["a", "b"]), None);
    }

    /// A fresh folder holding one event file with these bytes.
    fn one_file(name: &str, bytes: &[u8]) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("fantical-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("e.ics");
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }
    fn names(dir: &Path) -> Vec<std::ffi::OsString> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect()
    }

    /// What a crash could leave behind, readable by all; `replace` must neither trip on it nor keep its mode.
    fn leftover(path: &Path) {
        let tmp = temp_path(path);
        assert!(tmp.extension().is_some_and(|x| x != "ics"));
        std::fs::write(&tmp, "half").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn edit_replaces_the_file() {
        let (dir, path) = one_file("edit", b"old");
        leftover(&path);
        assert!(edit(&path, |t| Some(t.replace("old", "new"))).unwrap());
        assert_eq!(mode(&path), 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(names(&dir), ["e.ics"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edit_refuses_a_changed_file() {
        let (dir, path) = one_file("edit-changed", b"old");
        assert!(!edit(&path, |_| None).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert!(!edit(&dir.join("gone.ics"), |_| Some("new".into())).unwrap());
        assert_eq!(names(&dir), ["e.ics"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edit_refuses_a_file_changed_meanwhile() {
        // The closure stands in for a pull landing while the edit is being saved.
        let (dir, path) = one_file("edit-pulled", b"old");
        assert!(!edit(&path, |_| {
            std::fs::write(&path, "pulled").unwrap();
            Some("new".into())
        })
        .unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"pulled");
        assert_eq!(names(&dir), ["e.ics"]);
        assert!(!edit(&path, |_| {
            std::fs::remove_file(&path).unwrap();
            Some("new".into())
        })
        .unwrap());
        assert!(names(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edit_refuses_what_is_not_utf8() {
        let (dir, path) = one_file("edit-latin1", b"caf\xE9");
        assert!(edit(&path, |_| panic!("change called")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"caf\xE9");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_is_atomic() {
        let dir = std::env::temp_dir().join(format!("fantical-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        leftover(&dir.join("abc.ics"));
        let p = save(&dir, "abc", "hello").unwrap();
        assert_eq!(mode(&p), 0o600);
        assert_eq!(p, dir.join("abc.ics"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "hello");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("abc.ics")]);
        assert!(save(&dir, "abc", "other").is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "hello");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
