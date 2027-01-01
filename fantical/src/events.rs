//! Load the khal/vdirsyncer calendar tree and expand it into concrete occurrences.

use crate::reminders;
use calcard::common::timezone::Tz;
use calcard::icalendar::dates::TimeOrDelta;
use calcard::icalendar::utils::strip_mailto_scheme;
use calcard::icalendar::{
    ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarFrequency,
    ICalendarParameterName, ICalendarProperty, ICalendarValue,
};
use chrono::{NaiveDate, NaiveDateTime};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

// shortcut: per-file occurrence cap from DTSTART onward; raise if an old daily event stops showing
const EXPAND_LIMIT: usize = 20_000;

// shortcut: yearly/monthly rules never need thousands of occurrences (open-ended birthdays were 80% of
// the expansion time); 2000 covers ~160 years of monthly. Raise if an old monthly event stops showing.
const SLOW_RULE_LIMIT: usize = 2_000;

fn limit_for(ical: &ICalendar) -> usize {
    let slow = ical.components.iter().all(|c| {
        c.property(&ICalendarProperty::Rrule).is_none_or(|e| {
            matches!(e.values.first(), Some(ICalendarValue::RecurrenceRule(r)) if matches!(r.freq, ICalendarFrequency::Yearly | ICalendarFrequency::Monthly))
        })
    });
    if slow { SLOW_RULE_LIMIT } else { EXPAND_LIMIT }
}

/// Read-only by name: what holds before the first discover has asked the server, and
/// Contacts, which the server calls writable but Fastmail fills from the address book.
pub const READ_ONLY: [&str; 2] = ["Contacts", "Holidays in United States"];

pub struct Calendar {
    pub name: String,
    pub color: Option<[u8; 3]>,
    pub dir: PathBuf,
    pub read_only: bool,
    /// Unchecked in settings: listed there, but not loaded, shown, synced or written to.
    pub hidden: bool,
}

impl Calendar {
    /// The directory name, which is also vdirsyncer's collection name.
    pub fn id(&self) -> String {
        self.dir.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
}

pub struct Occurrence {
    pub cal: usize,
    pub uid: String,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub tz: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub rrule: Option<String>,
    pub organizer: Option<String>,
    pub attendees: Vec<String>,
    pub file: PathBuf,
    /// Its block's reminders; None if the file's text could not be made sense of.
    pub event: Option<reminders::Event>,
}

pub struct Store {
    pub calendars: Vec<Calendar>,
    files: Vec<File>,
}

struct File {
    cal: usize,
    path: PathBuf,
    ical: ICalendar,
    /// One per VEVENT, in file order.
    events: Option<Vec<reminders::Event>>,
}

fn vevents(components: &[ICalendarComponent]) -> usize {
    components.iter().filter(|c| c.component_type == ICalendarComponentType::VEvent).count()
}

pub fn data_root() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".local/share/calendars/fastmail")
}

pub fn local_tz() -> chrono_tz::Tz {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str()?.split_once("zoneinfo/")?.1.parse().ok())
        .or_else(|| std::env::var("TZ").ok()?.parse().ok())
        .unwrap_or(chrono_tz::UTC)
}

fn parse_color(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().strip_prefix('#')?;
    if !(h.len() == 6 || h.len() == 8) || !h.is_ascii() {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

fn config_path(name: &str) -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config/fantical").join(name)
}

fn write_config(name: &str, text: &str) -> std::io::Result<()> {
    rustop_common::write_atomic(&config_path(name), text)
}

/// A set of calendar ids kept in `~/.config/fantical/<name>`, one per line.
fn read_ids(name: &str) -> BTreeSet<String> {
    std::fs::read_to_string(config_path(name)).unwrap_or_default().lines().map(str::to_string).collect()
}

fn write_ids(name: &str, ids: &BTreeSet<String>) -> std::io::Result<()> {
    write_config(name, &ids.iter().map(|id| format!("{id}\n")).collect::<String>())
}

/// Ids of the calendars unchecked in settings; a new calendar is shown.
pub fn read_hidden() -> BTreeSet<String> {
    read_ids("hidden")
}

pub fn write_hidden(hidden: &BTreeSet<String>) -> std::io::Result<()> {
    write_ids("hidden", hidden)
}

/// Ids of the calendars the server lets us only read, as the last discover found them.
pub fn read_readonly() -> BTreeSet<String> {
    read_ids("readonly")
}

pub fn write_readonly(ids: &BTreeSet<String>) -> std::io::Result<()> {
    write_ids("readonly", ids)
}

/// Id of the calendar chosen in settings for a quick add without a `#tag`; empty if none.
pub fn read_default() -> String {
    std::fs::read_to_string(config_path("default")).unwrap_or_default().trim().to_string()
}

pub fn write_default(id: &str) -> std::io::Result<()> {
    write_config("default", id)
}

pub fn calendar_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

pub fn load(root: &Path, hidden: &BTreeSet<String>, readonly: &BTreeSet<String>) -> Store {
    let dirs = calendar_dirs(root);
    let mut cals: Vec<(Calendar, Vec<(PathBuf, String)>)> = dirs
        .into_iter()
        .map(|dir| {
            let id = dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
            let name = read("displayname")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or(id.clone());
            let color = read("color").and_then(|s| parse_color(&s));
            let is_hidden = hidden.contains(&id);
            let texts = std::fs::read_dir(&dir)
                .into_iter()
                .filter(|_| !is_hidden) // a hidden calendar's events are never read
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "ics"))
                .filter_map(|p| {
                    let bytes = std::fs::read(&p).ok()?;
                    Some((p, String::from_utf8_lossy(&bytes).into_owned()))
                })
                .collect();
            let read_only = READ_ONLY.contains(&name.as_str()) || readonly.contains(&id);
            (
                Calendar {
                    name,
                    color,
                    dir,
                    read_only,
                    hidden: is_hidden,
                },
                texts,
            )
        })
        .collect();
    cals.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    let mut calendars = Vec::new();
    let mut files = Vec::new();
    for (i, (cal, texts)) in cals.into_iter().enumerate() {
        calendars.push(cal);
        files.extend(texts.into_iter().map(|(path, text)| (i, path, text)));
    }
    from_texts(calendars, files)
}

pub fn from_texts(calendars: Vec<Calendar>, files: Vec<(usize, PathBuf, String)>) -> Store {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    let chunk = files.len().div_ceil(n).max(1);
    let files = std::thread::scope(|sc| {
        let hs: Vec<_> = files
            .chunks(chunk)
            .map(|c| {
                sc.spawn(|| {
                    c.iter()
                        .filter_map(|(cal, path, t)| {
                            // One bad file must not take the whole chunk down.
                            let ical = std::panic::catch_unwind(|| ICalendar::parse(t).ok()).ok()??;
                            // Blocks are matched by place, so a count that differs would put them on the wrong event.
                            let events = std::panic::catch_unwind(|| reminders::read(t))
                                .unwrap_or_default()
                                .filter(|e| e.len() == vevents(&ical.components));
                            Some(File { cal: *cal, path: path.clone(), ical, events })
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    Store { calendars, files }
}

fn text(c: &ICalendarComponent, p: &ICalendarProperty) -> Option<String> {
    c.property(p)?.values.first()?.as_text().map(str::to_string)
}

fn param_text(
    c: &ICalendarComponent,
    p: &ICalendarProperty,
    n: &ICalendarParameterName,
) -> Option<String> {
    use calcard::icalendar::ICalendarParameterValue::Text;
    c.property(p)?
        .params
        .iter()
        .find(|x| &x.name == n)
        .and_then(|x| match &x.value {
            Text(s) => Some(s.clone()),
            _ => None,
        })
}

pub fn occurrences(
    store: &Store,
    from: NaiveDate,
    to: NaiveDate,
    local: chrono_tz::Tz,
) -> Vec<Occurrence> {
    let (lo, hi) = (
        from.and_time(Default::default()),
        to.and_time(Default::default()),
    );
    let expand = |files: Vec<&File>| {
        let mut out = Vec::new();
        for File { cal, path, ical, events } in files {
            let Ok(exp) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                ical.expand_dates(Tz::from(local), limit_for(ical))
            })) else {
                continue;
            };
            for ev in exp.events {
                let Some(c) = ical.component_by_id(ev.comp_id) else {
                    continue;
                };
                if c.component_type != ICalendarComponentType::VEvent {
                    continue;
                }
                let all_day = matches!(
                    c.property(&ICalendarProperty::Dtstart).and_then(|e| e.values.first()),
                    Some(ICalendarValue::PartialDateTime(p)) if p.hour.is_none()
                );
                let start = ev.start.with_timezone(&local).naive_local();
                let end = match ev.end {
                    TimeOrDelta::Time(t) => t.with_timezone(&local).naive_local(),
                    TimeOrDelta::Delta(d) => start + d,
                };
                if !(start < hi && (end > lo || start >= lo)) {
                    continue;
                }
                let tz = param_text(
                    c,
                    &ICalendarProperty::Dtstart,
                    &ICalendarParameterName::Tzid,
                )
                .filter(|z| z != local.name());
                let strip = |s: String| strip_mailto_scheme(&s).to_string();
                out.push(Occurrence {
                    cal: *cal,
                    uid: text(c, &ICalendarProperty::Uid).unwrap_or_default(),
                    title: text(c, &ICalendarProperty::Summary).unwrap_or_default(),
                    start,
                    end,
                    all_day,
                    tz,
                    location: text(c, &ICalendarProperty::Location),
                    description: text(c, &ICalendarProperty::Description),
                    rrule: c.property(&ICalendarProperty::Rrule).and_then(|e| {
                        match e.values.first()? {
                            ICalendarValue::RecurrenceRule(r) => Some(r.to_string()),
                            _ => None,
                        }
                    }),
                    organizer: text(c, &ICalendarProperty::Organizer).map(strip),
                    attendees: c
                        .properties(&ICalendarProperty::Attendee)
                        .filter_map(|e| {
                            e.values
                                .first()?
                                .as_text()
                                .map(|s| strip_mailto_scheme(s).to_string())
                        })
                        .collect(),
                    file: path.clone(),
                    // calcard numbers components in file order.
                    event: events.as_ref().and_then(|all| all.get(vevents(&ical.components[..ev.comp_id as usize]))).cloned(),
                });
            }
        }
        out
    };
    // Expansion dominates (open-ended daily rules), so split the files across threads.
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Stripe rather than chunk: heavy files cluster by calendar.
    let mut out: Vec<Occurrence> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..n)
            .map(|t| sc.spawn(move || expand(store.files.iter().skip(t).step_by(n).collect())))
            .collect();
        hs.into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    out.sort_by(|a, b| (a.start, &a.title).cmp(&(b.start, &b.title)));
    out
}

/// Pick the calendar a `#tag` names. Only writable, shown calendars are candidates.
/// Without a tag: the one with id `default` (set in settings), else Matt's own, else the first.
pub fn resolve<'a>(tag: Option<&str>, calendars: &'a [Calendar], default: &str) -> Result<&'a Calendar, String> {
    let Some(tag) = tag else {
        let pick = |want: &dyn Fn(&Calendar) -> bool| calendars.iter().find(|c| !c.hidden && !c.read_only && want(c));
        return pick(&|c| c.id() == default)
            .or_else(|| pick(&|c| c.name == "Matt Olenik"))
            .or_else(|| pick(&|_| true))
            .ok_or_else(|| "no writable calendars".to_string());
    };
    let t = tag.to_lowercase();
    let rules: [fn(&str, &str) -> bool; 3] = [|n, t| n == t, |n, t| n.starts_with(t), |n, t| n.contains(t)];
    let hits = |ro: bool, rule: fn(&str, &str) -> bool| -> Vec<&'a Calendar> {
        calendars.iter().filter(|c| !c.hidden && c.read_only == ro && rule(&c.name.to_lowercase(), &t)).collect()
    };
    for ro in [false, true] {
        for rule in rules {
            match hits(ro, rule).as_slice() {
                [] => {}
                [c] if ro => return Err(format!("{} is read-only", c.name)),
                [c] => return Ok(c),
                many => {
                    let names: Vec<_> = many.iter().map(|c| c.name.as_str()).collect();
                    return Err(format!("#{tag} is ambiguous: {}", names.join(", ")));
                }
            }
        }
    }
    Err(format!("no calendar matching #{tag}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::America::Los_Angeles as LA;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }
    fn dt(y: i32, m: u32, day: u32, h: u32, mi: u32) -> NaiveDateTime {
        d(y, m, day).and_hms_opt(h, mi, 0).unwrap()
    }
    fn cal(name: &str) -> Calendar {
        Calendar {
            name: name.into(),
            color: None,
            dir: PathBuf::from(name), // so the id is the name
            read_only: false,
            hidden: false,
        }
    }
    fn wrap(body: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\n{body}END:VCALENDAR\r\n")
    }
    fn store(files: &[String]) -> Store {
        from_texts(
            vec![cal("A")],
            files.iter().cloned().map(|f| (0, PathBuf::new(), f)).collect(),
        )
    }

    #[test]
    fn expands_weekly_across_dst() {
        let s = store(&[wrap(
            "BEGIN:VEVENT\r\nUID:w\r\nSUMMARY:Weekly\r\nDTSTART;TZID=America/Los_Angeles:20261022T190000\r\nDTEND;TZID=America/Los_Angeles:20261022T200000\r\nRRULE:FREQ=WEEKLY\r\nEND:VEVENT\r\n",
        )]);
        let o = occurrences(&s, d(2026, 10, 25), d(2026, 11, 10), LA);
        let got: Vec<_> = o.iter().map(|o| (o.start, o.end)).collect();
        assert_eq!(
            got,
            vec![
                (dt(2026, 10, 29, 19, 0), dt(2026, 10, 29, 20, 0)),
                (dt(2026, 11, 5, 19, 0), dt(2026, 11, 5, 20, 0))
            ]
        );
        assert_eq!(o[0].rrule.as_deref(), Some("FREQ=WEEKLY"));
    }

    #[test]
    fn applies_exdate_and_override() {
        let s = store(&[wrap(
            "BEGIN:VEVENT\r\nUID:x\r\nSUMMARY:Daily\r\nDTSTART;TZID=America/Los_Angeles:20261201T090000\r\nDTEND;TZID=America/Los_Angeles:20261201T100000\r\nRRULE:FREQ=DAILY\r\nEXDATE;TZID=America/Los_Angeles:20261202T090000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:x\r\nSUMMARY:Moved\r\nRECURRENCE-ID;TZID=America/Los_Angeles:20261203T090000\r\nDTSTART;TZID=America/Los_Angeles:20261203T150000\r\nDTEND;TZID=America/Los_Angeles:20261203T160000\r\nEND:VEVENT\r\n",
        )]);
        let o = occurrences(&s, d(2026, 12, 1), d(2026, 12, 5), LA);
        let got: Vec<_> = o.iter().map(|o| (o.start, o.title.as_str())).collect();
        assert_eq!(
            got,
            vec![
                (dt(2026, 12, 1, 9, 0), "Daily"),
                (dt(2026, 12, 3, 15, 0), "Moved"),
                (dt(2026, 12, 4, 9, 0), "Daily")
            ]
        );
    }

    #[test]
    fn old_open_ended_rules_still_show() {
        // Daily since 2015 is ~4350 repeats in: past SLOW_RULE_LIMIT, so it needs EXPAND_LIMIT.
        let s = store(&[
            wrap(
                "BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Daily\r\nDTSTART;TZID=America/Los_Angeles:20150101T090000\r\nDTEND;TZID=America/Los_Angeles:20150101T100000\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n",
            ),
            wrap(
                "BEGIN:VEVENT\r\nUID:y\r\nSUMMARY:Birthday\r\nDTSTART;VALUE=DATE:19501202\r\nDTEND;VALUE=DATE:19501203\r\nRRULE:FREQ=YEARLY\r\nEND:VEVENT\r\n",
            ),
        ]);
        let o = occurrences(&s, d(2026, 12, 1), d(2026, 12, 3), LA);
        let got: Vec<_> = o.iter().map(|o| (o.start, o.title.as_str())).collect();
        assert_eq!(
            got,
            vec![
                (dt(2026, 12, 1, 9, 0), "Daily"),
                (dt(2026, 12, 2, 0, 0), "Birthday"),
                (dt(2026, 12, 2, 9, 0), "Daily")
            ]
        );
    }

    /// Pins what the expansion gives for two shapes the UI has no special case for.
    #[test]
    fn events_without_an_end_and_cancelled_events() {
        let s = store(&[
            wrap("BEGIN:VEVENT\r\nUID:n\r\nSUMMARY:NoEnd\r\nDTSTART;TZID=America/Los_Angeles:20261202T100000\r\nEND:VEVENT\r\n"),
            wrap(
                "BEGIN:VEVENT\r\nUID:c\r\nSUMMARY:Cancelled\r\nSTATUS:CANCELLED\r\nDTSTART;TZID=America/Los_Angeles:20261202T120000\r\nDTEND;TZID=America/Los_Angeles:20261202T130000\r\nEND:VEVENT\r\n",
            ),
        ]);
        let o = occurrences(&s, d(2026, 12, 2), d(2026, 12, 3), LA);
        let got: Vec<_> = o.iter().map(|o| (o.title.as_str(), o.start, o.end)).collect();
        assert_eq!(
            got,
            vec![
                // A timed event with no DTEND runs to the last second of its day.
                ("NoEnd", dt(2026, 12, 2, 10, 0), d(2026, 12, 2).and_hms_opt(23, 59, 59).unwrap()),
                // A cancelled event is listed like any other; flip this if they are ever hidden.
                ("Cancelled", dt(2026, 12, 2, 12, 0), dt(2026, 12, 2, 13, 0)),
            ]
        );
    }

    #[test]
    fn all_day_exclusive_end() {
        let s = store(&[wrap(
            "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Trip\r\nDTSTART;VALUE=DATE:20261220\r\nDTEND;VALUE=DATE:20261228\r\nEND:VEVENT\r\n",
        )]);
        let o = occurrences(&s, d(2026, 12, 27), d(2026, 12, 28), LA);
        assert_eq!(o.len(), 1);
        assert!(o[0].all_day);
        assert_eq!(
            (o[0].start, o[0].end),
            (dt(2026, 12, 20, 0, 0), dt(2026, 12, 28, 0, 0))
        );
        assert!(occurrences(&s, d(2026, 12, 28), d(2026, 12, 29), LA).is_empty());
    }

    #[test]
    fn windows_tzid() {
        let s = store(&[wrap(
            "BEGIN:VEVENT\r\nUID:t\r\nSUMMARY:Win\r\nDTSTART;TZID=Pacific Standard Time:20261201T100000\r\nDTEND;TZID=Pacific Standard Time:20261201T110000\r\nEND:VEVENT\r\n",
        )]);
        let o = occurrences(&s, d(2026, 12, 1), d(2026, 12, 2), LA);
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].start, dt(2026, 12, 1, 10, 0));
    }

    #[test]
    fn skips_bad_files() {
        let s = store(&[
            "garbage".into(),
            wrap("BEGIN:VEVENT\r\nUID:n\r\nSUMMARY:NoStart\r\nEND:VEVENT\r\n"),
            wrap(
                "BEGIN:VEVENT\r\nUID:o\r\nSUMMARY:Old\r\nDTSTART:20210101T100000Z\r\nDTEND:20210101T110000Z\r\nRRULE:FREQ=WEEKLY;UNTIL=20200101T000000Z\r\nEND:VEVENT\r\n",
            ),
            wrap(
                "BEGIN:VEVENT\r\nUID:g\r\nSUMMARY:Good\r\nDTSTART;TZID=America/Los_Angeles:20261201T100000\r\nDTEND;TZID=America/Los_Angeles:20261201T110000\r\nEND:VEVENT\r\n",
            ),
        ]);
        let o = occurrences(&s, d(2020, 1, 1), d(2027, 1, 1), LA);
        assert_eq!(
            o.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(),
            vec!["Good"]
        );
    }

    #[test]
    fn load_missing_root() {
        let s = load(Path::new("/nonexistent"), &BTreeSet::new(), &BTreeSet::new());
        assert!(s.calendars.is_empty());
        assert!(occurrences(&s, d(2026, 1, 1), d(2027, 1, 1), LA).is_empty());
    }

    #[test]
    fn color_and_flags() {
        let root = std::env::temp_dir().join(format!("fantical-color-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/displayname"), "Holidays in United States\n").unwrap();
        std::fs::write(root.join("a/color"), "#711A76FF").unwrap();
        let s = load(&root, &BTreeSet::new(), &BTreeSet::new());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(s.calendars.len(), 1);
        assert!(s.calendars[0].read_only);
        assert_eq!(s.calendars[0].color, Some([0x71, 0x1A, 0x76]));
    }

    #[test]
    fn calendars_the_server_only_lets_us_read_are_read_only() {
        let root = std::env::temp_dir().join(format!("fantical-readonly-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for id in ["feed", "mine"] {
            std::fs::create_dir_all(root.join(id)).unwrap();
        }
        let s = load(&root, &BTreeSet::new(), &BTreeSet::from(["feed".to_string()]));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(s.calendars.iter().map(|c| (c.id(), c.read_only)).collect::<Vec<_>>(), [("feed".into(), true), ("mine".into(), false)]);
        // A quick add tagged for it is refused, and it is never the stand-in default.
        assert_eq!(resolve(Some("feed"), &s.calendars, "").map(|c| c.id()), Err("feed is read-only".into()));
        assert_eq!(resolve(None, &s.calendars, "feed").map(|c| c.id()), Ok("mine".into()));
    }

    #[test]
    fn hidden_calendar_is_listed_but_not_loaded() {
        let root = std::env::temp_dir().join(format!("fantical-hidden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ev = |uid: &str| wrap(&format!("BEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:{uid}\r\nDTSTART:20261201T100000Z\r\nEND:VEVENT\r\n"));
        for id in ["a", "b"] {
            std::fs::create_dir_all(root.join(id)).unwrap();
            std::fs::write(root.join(id).join("e.ics"), ev(id)).unwrap();
        }
        let s = load(&root, &BTreeSet::from(["b".to_string()]), &BTreeSet::new());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(s.calendars.iter().map(|c| (c.id(), c.hidden)).collect::<Vec<_>>(), [("a".into(), false), ("b".into(), true)]);
        let o = occurrences(&s, d(2026, 12, 1), d(2026, 12, 2), LA);
        assert_eq!(o.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn occurrences_carry_their_blocks_reminders() {
        let alarm = |t: &str| format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:{t}\r\nEND:VALARM\r\n");
        let text = wrap(&format!(
            "BEGIN:VTIMEZONE\r\nTZID:America/Los_Angeles\r\nBEGIN:STANDARD\r\nDTSTART:19701101T020000\r\nTZOFFSETFROM:-0700\r\nTZOFFSETTO:-0800\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:r\r\nSUMMARY:Daily\r\nDTSTART;TZID=America/Los_Angeles:20261201T090000\r\nDTEND;TZID=America/Los_Angeles:20261201T100000\r\nRRULE:FREQ=DAILY\r\n{}END:VEVENT\r\nBEGIN:VEVENT\r\nUID:r\r\nSUMMARY:Moved\r\nRECURRENCE-ID;TZID=America/Los_Angeles:20261202T090000\r\nDTSTART;TZID=America/Los_Angeles:20261202T150000\r\nDTEND;TZID=America/Los_Angeles:20261202T160000\r\n{}END:VEVENT\r\n",
            alarm("-PT30M"),
            alarm("-PT2H"),
        ));
        let s = from_texts(vec![cal("A")], vec![(0, PathBuf::from("A/r.ics"), text)]);
        let o = occurrences(&s, d(2026, 12, 1), d(2026, 12, 4), LA);
        let got: Vec<_> = o
            .iter()
            .map(|o| {
                assert_eq!(o.file, Path::new("A/r.ics"));
                let e = o.event.as_ref().unwrap();
                (o.title.as_str(), e.index, e.reminders.iter().map(|r| r.trigger.clone()).collect::<Vec<_>>())
            })
            .collect();
        let before = |m: i64| vec![reminders::Trigger::Start(chrono::TimeDelta::minutes(-m))];
        assert_eq!(got, [("Daily", 0, before(30)), ("Moved", 1, before(120)), ("Daily", 0, before(30))]);
    }

    /// read-only, over the real data: `cargo test -- --ignored real_reminders`
    // The data is private: a failure names counts and a file's place in the sorted list, never its text.
    #[test]
    #[ignore]
    fn real_reminders_survive_editing() {
        let mut paths: Vec<PathBuf> = calendar_dirs(&data_root())
            .iter()
            .flat_map(|d| std::fs::read_dir(d).expect("read_dir"))
            .map(|e| e.expect("entry").path())
            .filter(|p| p.extension().is_some_and(|x| x == "ics"))
            .collect();
        paths.sort();
        assert!(!paths.is_empty());
        let (mut count, mut unparsed, mut lossy, mut spent) = (0, 0, 0, std::time::Duration::ZERO);
        let mut failed = Vec::new();
        // A panic's message can quote the file, so it is not printed.
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        for (n, path) in paths.iter().enumerate() {
            let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let bytes = std::fs::read(path).expect("read");
                let text = String::from_utf8_lossy(&bytes);
                lossy += usize::from(matches!(text, std::borrow::Cow::Owned(_)));
                let t0 = std::time::Instant::now();
                let events = reminders::read(&text);
                spent += t0.elapsed();
                // The loader drops what calcard cannot parse.
                let Ok(ical) = ICalendar::parse(&text) else {
                    unparsed += 1;
                    return true;
                };
                let Some(events) = events.filter(|e| e.len() == vevents(&ical.components)) else { return false };
                events.iter().all(|event| {
                    event.reminders.iter().all(|r| {
                        count += 1;
                        reminders::remove(&text, event, &r.raw).is_some_and(|out| removed_only(&text, &out, &events, event, r))
                    })
                })
            }));
            if !checked.unwrap_or(false) {
                failed.push(n);
            }
        }
        std::panic::set_hook(hook);
        println!("files {} / reminders {count} / calcard cannot parse {unparsed} / not UTF-8 {lossy} / read {spent:?}", paths.len());
        assert!(failed.is_empty(), "{} files failed, at sorted positions {failed:?}", failed.len());
    }

    /// `out` is `text` minus the block `gone` and every marker line, and still parses.
    fn removed_only(text: &str, out: &str, events: &[reminders::Event], event: &reminders::Event, gone: &reminders::Reminder) -> bool {
        let mut marker = false;
        let want: Vec<&str> = text
            .split_inclusive('\n')
            .filter(|l| {
                if !l.starts_with([' ', '\t']) {
                    marker = l.to_ascii_uppercase().starts_with("X-JMAP-USEDEFAULTALERTS");
                }
                !marker
            })
            .collect();
        let got: Vec<&str> = out.split_inclusive('\n').collect();
        let cut: Vec<&str> = gone.raw.split_inclusive('\n').collect();
        let one_cut = want.len() == got.len() + cut.len()
            && (0..=got.len()).any(|p| want[..p] == got[..p] && want[p..p + cut.len()] == cut[..] && want[p + cut.len()..] == got[p..]);
        // The block went from this event and no other.
        let mut left = events.to_vec();
        let i = left[event.index].reminders.iter().position(|r| r == gone).unwrap();
        left[event.index].reminders.remove(i);
        left.iter_mut().for_each(|e| e.waiting = false);
        one_cut
            && reminders::read(out).map(|mut e| {
                e.iter_mut().for_each(|e| e.waiting = false);
                e
            }) == Some(left)
            && ICalendar::parse(out).is_ok_and(|c| vevents(&c.components) == events.len())
    }

    /// Compares against `khal list` over the real data: `cargo test -- --ignored matches_khal --nocapture`.
    #[test]
    #[ignore]
    fn matches_khal() {
        use std::collections::BTreeMap;
        let today = chrono::Local::now().date_naive();
        let t0 = std::time::Instant::now();
        let store = load(&data_root(), &read_hidden(), &read_readonly());
        println!("load: {:?}", t0.elapsed());
        let occ = occurrences(&store, today, today + chrono::Days::new(42), local_tz());
        println!(
            "load+expand: {:?} ({} occurrences)",
            t0.elapsed(),
            occ.len()
        );

        // khal's all-day "end" is the inclusive last day (verified against holidays), so +1 day
        // here matches our exclusive end; for single-day all-day events end == start.
        let fmt = |t: NaiveDateTime, all_day: bool| {
            t.format(if all_day {
                "%Y-%m-%d"
            } else {
                "%Y-%m-%d %H:%M"
            })
            .to_string()
        };
        let mut mine = BTreeMap::new();
        for o in &occ {
            let end = if o.all_day {
                fmt(o.end - chrono::Days::new(1), true)
            } else {
                fmt(o.end, false)
            };
            mine.insert(
                (
                    store.calendars[o.cal].name.clone(),
                    o.uid.clone(),
                    fmt(o.start, o.all_day),
                ),
                (o.title.clone(), end, o.all_day),
            );
        }

        // One event per line, fields split by the ASCII unit separator (never in titles).
        let out = std::process::Command::new("khal")
            .args([
                "list",
                "--format",
                "{calendar}\x1f{uid}\x1f{title}\x1f{start}\x1f{end}\x1f{all-day}",
                "--day-format",
                "",
                &today.to_string(),
                "42d",
            ])
            .output()
            .expect("khal");
        let mut theirs = BTreeMap::new();
        for line in String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.is_empty()) {
            let f: Vec<&str> = line.split('\x1f').collect();
            let [cal, uid, title, start, end, all_day] = f[..] else { panic!("bad khal line: {line:?}") };
            theirs.insert(
                (cal.to_string(), uid.to_string(), start.to_string()),
                (title.to_string(), end.to_string(), all_day == "True"),
            );
        }

        let mut diffs = Vec::new();
        for (k, v) in &theirs {
            match mine.get(k) {
                None => diffs.push(format!("only khal: {k:?} {v:?}")),
                Some(m) if m != v => diffs.push(format!("differs: {k:?} khal={v:?} mine={m:?}")),
                _ => {}
            }
        }
        for (k, v) in &mine {
            if !theirs.contains_key(k) {
                diffs.push(format!("only mine: {k:?} {v:?}"));
            }
        }
        for d in &diffs {
            println!("{d}");
        }
        println!(
            "khal {} / mine {} / diffs {}",
            theirs.len(),
            mine.len(),
            diffs.len()
        );
        assert!(diffs.is_empty());
    }

    #[test]
    fn resolve_rules() {
        let cals: Vec<Calendar> = ["Matt Olenik", "Family", "House Stuff", "Calendar", "Contacts", "Holidays in United States", "Tasks"]
            .iter()
            .map(|n| Calendar { read_only: READ_ONLY.contains(n), ..cal(n) })
            .collect();
        let r = |t: Option<&str>| resolve(t, &cals, "").map(|c| c.name.as_str());
        assert_eq!(r(None), Ok("Matt Olenik"));
        assert_eq!(r(Some("fam")), Ok("Family"));
        assert_eq!(r(Some("house")), Ok("House Stuff"));
        assert_eq!(r(Some("cal")), Ok("Calendar"));
        assert_eq!(r(Some("MATT")), Ok("Matt Olenik"));
        assert_eq!(r(Some("hol")), Err("Holidays in United States is read-only".into()));
        assert_eq!(r(Some("con")), Err("Contacts is read-only".into()));
        assert_eq!(r(Some("zzz")), Err("no calendar matching #zzz".into()));
        assert!(r(Some("a")).unwrap_err().starts_with("#a is ambiguous: "));
        assert_eq!(resolve(None, &[], "").map(|c| &c.name), Err("no writable calendars".into()));
        // The default from settings wins, unless it is read-only or gone.
        let d = |id| resolve(None, &cals, id).map(|c| c.name.as_str());
        assert_eq!(d("Family"), Ok("Family"));
        assert_eq!(d("Contacts"), Ok("Matt Olenik"));
        assert_eq!(d("gone"), Ok("Matt Olenik"));
        // Hidden calendars are not candidates, by tag or as the default.
        let mut cals: Vec<Calendar> = ["Matt Olenik", "Family", "Tasks"].iter().map(|n| Calendar { hidden: *n != "Tasks", ..cal(n) }).collect();
        let r = |t: Option<&str>, id| resolve(t, &cals, id).map(|c| c.name.as_str());
        assert_eq!(r(Some("fam"), ""), Err("no calendar matching #fam".into()));
        assert_eq!(r(None, "Family"), Ok("Tasks")); // neither the default nor Matt's is shown: the first that is
        cals[2].hidden = true;
        assert_eq!(resolve(None, &cals, "").map(|c| &c.name), Err("no writable calendars".into()));
    }
}
