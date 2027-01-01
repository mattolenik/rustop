//! An event's reminders (VALARM blocks), read and edited in the file's own text.
//! The files come from Fastmail, Apple, Google and others, so nothing is re-serialised:
//! an edit cuts or inserts whole lines and leaves every other byte as it was.

use crate::write;
use chrono::{NaiveDateTime, TimeDelta};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub enum Trigger {
    /// From the event's start; negative is before it.
    Start(TimeDelta),
    /// From its end (`RELATED=END`).
    End(TimeDelta),
    /// A fixed moment; true if UTC (`…Z`), false if a local clock time.
    At(NaiveDateTime, bool),
    /// Unreadable: the value as written.
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reminder {
    pub trigger: Trigger,
    /// The VALARM block exactly as in the file, BEGIN line through END line: what `remove` looks for.
    pub raw: String,
}

/// One VEVENT of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// Its place among the file's VEVENTs.
    pub index: usize,
    /// Its unfolded RECURRENCE-ID line; checked with `index`, so an edit never lands in another block.
    pub recurrence: Option<String>,
    /// In file order.
    pub reminders: Vec<Reminder>,
    /// fantical asked for the server's defaults and they have not been pulled back yet.
    pub waiting: bool,
}

/// A VEVENT and where its parts lie in the text, as byte ranges.
struct Block<'a> {
    event: Event,
    /// One per reminder.
    alarms: Vec<Range<usize>>,
    markers: Vec<Range<usize>>,
    /// Where its END line starts.
    end: usize,
    eol: &'a str,
}

/// Content lines, unfolded, each with the bytes it takes up in `text`.
fn lines(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out: Vec<(Range<usize>, String)> = Vec::new();
    let mut at = 0;
    for piece in text.split_inclusive('\n') {
        let range = at..at + piece.len();
        at = range.end;
        let body = piece.strip_suffix('\n').unwrap_or(piece);
        let body = body.strip_suffix('\r').unwrap_or(body);
        match (body.strip_prefix([' ', '\t']), out.last_mut()) {
            (Some(rest), Some((whole, line))) => {
                whole.end = range.end;
                line.push_str(rest);
            }
            _ => out.push((range, body.into())),
        }
    }
    out
}

/// A content line's upper-cased name, its parameters (upper-cased) and its value.
fn property(line: &str) -> (String, String, &str) {
    let mut quoted = false;
    let colon = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    });
    let (head, value) = colon.map_or((line, ""), |i| (&line[..i], &line[i + 1..]));
    let (name, params) = head.split_once(';').unwrap_or((head, ""));
    (name.to_ascii_uppercase(), params.to_ascii_uppercase(), value)
}

/// `[+-]P1W` or `[+-]P1DT2H3M4S`; None if it is not that, or too long to hold.
fn duration(value: &str) -> Option<TimeDelta> {
    let (sign, rest) = match value.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, value.strip_prefix('+').unwrap_or(value)),
    };
    let rest = rest.strip_prefix(['P', 'p'])?;
    let (mut seconds, mut number, mut time, mut empty) = (0i64, None::<i64>, false, true);
    for c in rest.chars().map(|c| c.to_ascii_uppercase()) {
        if let Some(digit) = c.to_digit(10) {
            number = Some(number.unwrap_or(0).checked_mul(10)?.checked_add(digit.into())?);
            continue;
        }
        let unit = match (c, time) {
            ('T', false) if number.is_none() => {
                (time, empty) = (true, true);
                continue;
            }
            ('W', false) => 7 * 86_400,
            ('D', false) => 86_400,
            ('H', true) => 3_600,
            ('M', true) => 60,
            ('S', true) => 1,
            _ => return None,
        };
        seconds = seconds.checked_add(number.take()?.checked_mul(unit)?)?;
        empty = false;
    }
    if empty || number.is_some() {
        return None;
    }
    TimeDelta::try_seconds(sign * seconds)
}

fn trigger(params: &str, value: &str) -> Trigger {
    let has = |p: &str| params.split(';').any(|x| x == p);
    let read = if has("VALUE=DATE-TIME") {
        let (clock, utc) = value.strip_suffix('Z').map_or((value, false), |v| (v, true));
        NaiveDateTime::parse_from_str(clock, "%Y%m%dT%H%M%S").ok().map(|t| Trigger::At(t, utc))
    } else {
        duration(value).map(if has("RELATED=END") { Trigger::End } else { Trigger::Start })
    };
    read.unwrap_or_else(|| Trigger::Other(value.into()))
}

/// The file's VEVENTs; None if its BEGIN and END lines do not pair up.
fn scan(text: &str) -> Option<Vec<Block<'_>>> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut open: Vec<String> = Vec::new();
    // Depth of the open VEVENT, and the open VALARM's start and trigger.
    let mut vevent = None;
    let mut alarm: Option<(usize, Option<Trigger>)> = None;
    for (range, line) in lines(text) {
        let (name, params, value) = property(&line);
        let depth = open.len();
        match name.as_str() {
            "BEGIN" => {
                let component = value.trim_end().to_ascii_uppercase();
                if component == "VEVENT" && vevent.is_none() {
                    vevent = Some(depth + 1);
                    let eol = if text[range.clone()].ends_with("\r\n") { "\r\n" } else { "\n" };
                    let event = Event { index: blocks.len(), recurrence: None, reminders: Vec::new(), waiting: false };
                    blocks.push(Block { event, alarms: Vec::new(), markers: Vec::new(), end: 0, eol });
                } else if component == "VALARM" && vevent == Some(depth) {
                    alarm = Some((range.start, None));
                }
                open.push(component);
            }
            "END" => {
                if open.pop()? != value.trim_end().to_ascii_uppercase() {
                    return None;
                }
                let Some(inside) = vevent else { continue };
                if depth == inside {
                    blocks.last_mut()?.end = range.start;
                    vevent = None;
                } else if depth == inside + 1
                    && let Some((start, found)) = alarm.take()
                {
                    let block = blocks.last_mut()?;
                    let trigger = found.unwrap_or_else(|| Trigger::Other(String::new()));
                    block.event.reminders.push(Reminder { trigger, raw: text[start..range.end].into() });
                    block.alarms.push(start..range.end);
                }
            }
            "TRIGGER" => {
                if let Some((_, found)) = &mut alarm
                    && vevent.is_some_and(|inside| depth == inside + 1)
                {
                    *found = Some(trigger(&params, value));
                }
            }
            "RECURRENCE-ID" if vevent == Some(depth) => blocks.last_mut()?.event.recurrence = Some(line),
            "X-JMAP-USEDEFAULTALERTS" if vevent == Some(depth) => {
                let block = blocks.last_mut()?;
                // With an ATAG it is the server's own record of defaults it has already added.
                block.event.waiting |= value.trim().eq_ignore_ascii_case("TRUE") && !params.contains("X-JMAP-ATAG=");
                block.markers.push(range);
            }
            _ => {}
        }
    }
    open.is_empty().then_some(blocks)
}

/// None: unbalanced BEGIN/END.
pub fn read(text: &str) -> Option<Vec<Event>> {
    Some(scan(text)?.into_iter().map(|b| b.event).collect())
}

/// `scan`, if the block at `event.index` is still the one `event` was read from.
fn find<'a>(text: &'a str, event: &Event) -> Option<Vec<Block<'a>>> {
    let blocks = scan(text)?;
    (blocks.get(event.index)?.event.recurrence == event.recurrence).then_some(blocks)
}

/// `text` with `new` in place of `at`, and without any block's default-alerts marker.
fn splice(text: &str, blocks: &[Block], at: Range<usize>, new: &str) -> String {
    let mut cuts: Vec<_> = blocks.iter().flat_map(|b| &b.markers).map(|m| (m.clone(), "")).collect();
    cuts.push((at, new));
    cuts.sort_by_key(|(r, _)| (r.start, r.end));
    let (mut out, mut from) = (String::new(), 0);
    for (range, new) in cuts {
        out.push_str(&text[from..range.start]);
        out.push_str(new);
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

pub fn remove(text: &str, event: &Event, raw: &str) -> Option<String> {
    let blocks = find(text, event)?;
    let block = &blocks[event.index];
    let n = block.event.reminders.iter().position(|r| r.raw == raw)?;
    Some(splice(text, &blocks, block.alarms[n].clone(), ""))
}

pub fn add(text: &str, event: &Event, title: &str, before: TimeDelta) -> Option<String> {
    let blocks = find(text, event)?;
    let block = &blocks[event.index];
    let mut new = String::new();
    for line in write::alarm_lines(title, before) {
        write::push_line(&mut new, &line);
    }
    let new = new.replace("\r\n", block.eol);
    Some(splice(text, &blocks, block.end..block.end, &new))
}

/// "1 hour 30 minutes"; weeks only for a whole number of them.
fn span(secs: u64) -> String {
    let part = |n: u64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    if secs.is_multiple_of(604_800) {
        return part(secs / 604_800, "week");
    }
    [(secs / 86_400, "day"), (secs / 3600 % 24, "hour"), (secs / 60 % 60, "minute"), (secs % 60, "second")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|&(n, unit)| part(n, unit))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A reminder in words. An all-day event starts at midnight, so "before" it is said as a clock time.
pub fn label(t: &Trigger, all_day: bool, local: chrono_tz::Tz) -> String {
    const WHEN: &str = "%b %-d %Y %H:%M";
    let (d, end) = match t {
        Trigger::Start(d) => (*d, ""),
        Trigger::End(d) => (*d, " the end"),
        // `format` on the zoned time does not panic past chrono's range, `naive_local` can.
        Trigger::At(at, true) => return at.and_utc().with_timezone(&local).format(WHEN).to_string(),
        Trigger::At(at, false) => return at.format(WHEN).to_string(),
        Trigger::Other(value) => return value.clone(),
    };
    let (secs, before) = (d.num_seconds().unsigned_abs(), d <= TimeDelta::zero());
    if all_day && before && end.is_empty() {
        let days = secs.div_ceil(86_400);
        let clock = days * 86_400 - secs;
        let clock = format!("{:02}:{:02}", clock / 3600, clock / 60 % 60);
        return match days {
            0 => format!("{clock} on the day"),
            1 => format!("{clock} the day before"),
            n => format!("{clock}, {n} days before"),
        };
    }
    match (secs, before) {
        (0, _) => format!("At the {}", if end.is_empty() { "start" } else { "end" }),
        (_, true) => format!("{} before{end}", span(secs)),
        (_, false) => format!("{} after{end}", span(secs)),
    }
}

/// Nearest to the event first.
pub fn sorted(reminders: &[Reminder]) -> Vec<&Reminder> {
    let mut out: Vec<_> = reminders.iter().collect();
    // Only a distance from the start is comparable; the rest keep file order, after those.
    out.sort_by_key(|r| match r.trigger {
        Trigger::Start(d) => (false, d.abs()),
        _ => (true, TimeDelta::zero()),
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Calendar, from_texts, occurrences};
    use chrono::{NaiveDate, TimeDelta};

    const EOLS: [&str; 2] = ["\n", "\r\n"];

    fn join(lines: &[&str], eol: &str) -> String {
        lines.iter().map(|l| format!("{l}{eol}")).collect()
    }
    fn file(body: &[&str], eol: &str) -> String {
        join(&[&["BEGIN:VCALENDAR", "VERSION:2.0"], body, &["END:VCALENDAR"]].concat(), eol)
    }
    fn one(text: &str) -> Event {
        read(text).unwrap().remove(0)
    }
    fn trigger(line: &str) -> Trigger {
        let text = file(&["BEGIN:VEVENT", "BEGIN:VALARM", line, "END:VALARM", "END:VEVENT"], "\r\n");
        one(&text).reminders.remove(0).trigger
    }

    const MARKER: &[&str] = &["X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN;X-JMAP-ATAG=05cdbd9a8fe090ad2fb5:", " TRUE"];

    #[test]
    fn reads_each_trigger_form() {
        let h = |n| Trigger::Start(TimeDelta::hours(n));
        let m = |n| Trigger::Start(TimeDelta::minutes(n));
        for (value, want) in [
            ("-PT120M", h(-2)),
            ("-PT2H", h(-2)),
            ("-P1D", h(-24)),
            ("-P1W", h(-168)),
            ("-P6DT15H", h(-159)),
            ("-PT7H10M", m(-430)),
            ("PT9H", h(9)),
            ("-PT0M", h(0)),
        ] {
            assert_eq!(trigger(&format!("TRIGGER:{value}")), want, "{value}");
        }
        assert_eq!(trigger("TRIGGER;RELATED=START:-P1D"), h(-24));
        assert_eq!(trigger("TRIGGER;RELATED=END:-PT15M"), Trigger::End(TimeDelta::minutes(-15)));
        let at = NaiveDate::from_ymd_opt(2016, 9, 6).unwrap().and_hms_opt(17, 0, 0).unwrap();
        assert_eq!(trigger("TRIGGER;VALUE=DATE-TIME:20160906T170000Z"), Trigger::At(at, true));
        assert_eq!(trigger("TRIGGER;VALUE=DATE-TIME:20160906T170000"), Trigger::At(at, false));
        for bad in ["-P99999999999999999999D", "-P9223372036854775807W", "-PT9223372036854775807S", "soon", "P", "PT", "-P1DT", "P5", "P1H", ""] {
            assert_eq!(trigger(&format!("TRIGGER:{bad}")), Trigger::Other(bad.into()), "{bad}");
        }
    }

    #[test]
    fn reads_only_alarms_directly_in_a_vevent() {
        let text = file(
            &[
                "BEGIN:VTODO",
                "BEGIN:VALARM",
                "TRIGGER:-PT1M",
                "END:VALARM",
                "END:VTODO",
                "BEGIN:VEVENT",
                "DESCRIPTION:see",
                " BEGIN:VALARM",
                "END:VEVENT",
            ],
            "\r\n",
        );
        let events = read(&text).unwrap();
        assert_eq!(events.len(), 1);
        assert!(events[0].reminders.is_empty());
    }

    fn series(first_alarm: bool, eol: &str) -> String {
        let alarm: &[&str] = if first_alarm { &["BEGIN:VALARM", "TRIGGER:-PT5M", "END:VALARM"] } else { &[] };
        let block = |rid: &'static [&'static str], alarm: &[&'static str]| [&["BEGIN:VEVENT", "UID:s"], rid, alarm, &["END:VEVENT"]].concat();
        let all: &[&str] = &["BEGIN:VALARM", "TRIGGER:-PT5M", "END:VALARM"];
        let body = [
            block(&[], all),
            vec!["BEGIN:VTIMEZONE", "TZID:x", "END:VTIMEZONE"],
            block(&["RECURRENCE-ID:20270102T090000Z"], alarm),
            vec!["BEGIN:VTODO", "END:VTODO"],
            block(&["RECURRENCE-ID;TZID=America/Los_Angeles:", " 20270103T090000"], all),
        ]
        .concat();
        file(&body, eol)
    }

    #[test]
    fn picks_the_block() {
        for eol in EOLS {
            let text = series(true, eol);
            let events = read(&text).unwrap();
            let got: Vec<_> = events.iter().map(|e| (e.index, e.recurrence.as_deref())).collect();
            assert_eq!(
                got,
                [
                    (0, None),
                    (1, Some("RECURRENCE-ID:20270102T090000Z")),
                    (2, Some("RECURRENCE-ID;TZID=America/Los_Angeles:20270103T090000")),
                ]
            );
            let raw = &events[1].reminders[0].raw;
            assert_eq!(remove(&text, &events[1], raw), Some(series(false, eol)));
        }
    }

    #[test]
    fn waiting_is_a_true_marker_without_atag() {
        let waiting = |lines: &[&str]| one(&file(&[&["BEGIN:VEVENT"], lines, &["END:VEVENT"]].concat(), "\r\n")).waiting;
        assert!(waiting(&["X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:TRUE"]));
        assert!(!waiting(MARKER));
        assert!(!waiting(&["X-JMAP-USEDEFAULTALERTS;VALUE=BOOLEAN:FALSE"]));
        assert!(!waiting(&["SUMMARY:x"]));
    }

    const FIRST: &[&str] = &["BEGIN:VALARM", "TRIGGER:-PT5M", "END:VALARM"];
    const FOLDED: &[&str] = &[
        "BEGIN:VALARM",
        "DESCRIPTION:a long",
        "  description",
        "ACKNOWLEDGED:20270101T000000Z",
        "X-JMAP-ID:abc",
        "TRIGGER:-PT10M",
        "END:VALARM",
    ];
    const LAST: &[&str] = &["begin:valarm", "TRIGGER:-PT15M", "end:valarm"];

    #[test]
    fn remove_takes_exactly_that_block() {
        for eol in EOLS {
            let make = |alarms: &[&[&str]]| file(&[&["BEGIN:VEVENT", "UID:r"], &alarms.concat()[..], &["SUMMARY:after", "END:VEVENT"]].concat(), eol);
            let text = make(&[FIRST, FOLDED, LAST]);
            let event = one(&text);
            assert_eq!(event.reminders.len(), 3);
            assert_eq!(event.reminders[1].raw, join(FOLDED, eol));
            for (i, want) in [make(&[FOLDED, LAST]), make(&[FIRST, LAST]), make(&[FIRST, FOLDED])].into_iter().enumerate() {
                assert_eq!(remove(&text, &event, &event.reminders[i].raw), Some(want));
            }
        }
    }

    #[test]
    fn add_goes_before_end_vevent() {
        for eol in EOLS {
            let head = ["BEGIN:VEVENT", "UID:a", "SUMMARY:x"];
            let text = file(&[&head[..], FIRST, &["END:VEVENT"]].concat(), eol);
            let new = ["BEGIN:VALARM", "ACTION:DISPLAY", "DESCRIPTION:Lunch", "TRIGGER:-PT15M", "END:VALARM"];
            let want = file(&[&head[..], FIRST, &new, &["END:VEVENT"]].concat(), eol);
            assert_eq!(add(&text, &one(&text), "Lunch", TimeDelta::minutes(15)), Some(want));

            let title = format!("a, b; c {}", "x".repeat(72));
            let got = add(&text, &one(&text), &title, TimeDelta::minutes(15)).unwrap();
            let long = [&format!("DESCRIPTION:a\\, b\\; c {}", "x".repeat(53)), &format!(" {}", "x".repeat(19))];
            let new = ["BEGIN:VALARM", "ACTION:DISPLAY", long[0], long[1], "TRIGGER:-PT15M", "END:VALARM"];
            assert_eq!(got, file(&[&head[..], FIRST, &new, &["END:VEVENT"]].concat(), eol));
            assert!(got.split(eol).all(|l| l.len() <= 75 && !l.contains(['\r', '\n'])), "{got:?}");
        }
    }

    #[test]
    fn every_edit_drops_the_marker_everywhere() {
        for eol in EOLS {
            let make = |marker: &[&str], alarm: &[&str]| {
                let body = [&["BEGIN:VEVENT"], marker, alarm, &["END:VEVENT", "BEGIN:VEVENT", "RECURRENCE-ID:1"], marker, &["END:VEVENT"]].concat();
                file(&body, eol)
            };
            let text = make(MARKER, FIRST);
            let event = one(&text);
            assert_eq!(remove(&text, &event, &event.reminders[0].raw), Some(make(&[], &[])));
            let new = ["BEGIN:VALARM", "ACTION:DISPLAY", "DESCRIPTION:t", "TRIGGER:-PT1M", "END:VALARM"];
            let want = make(&[], &[FIRST, &new].concat());
            assert_eq!(add(&text, &event, "t", TimeDelta::minutes(1)), Some(want));
        }
    }

    #[test]
    fn a_changed_file_is_refused() {
        let text = series(true, "\r\n");
        let event = read(&text).unwrap().remove(1);
        let raw = event.reminders[0].raw.clone();
        assert_eq!(remove(&text, &event, "BEGIN:VALARM\r\nEND:VALARM\r\n"), None);
        for changed in [Event { index: 3, ..event.clone() }, Event { recurrence: None, ..event.clone() }, Event { index: 2, ..event.clone() }] {
            assert_eq!(remove(&text, &changed, &raw), None);
            assert_eq!(add(&text, &changed, "t", TimeDelta::minutes(1)), None);
        }
    }

    #[test]
    fn broken_files_read_as_none() {
        assert_eq!(read(&join(&["BEGIN:VCALENDAR", "BEGIN:VEVENT", "END:VCALENDAR"], "\r\n")), None);
        assert_eq!(read(&join(&["BEGIN:VCALENDAR", "BEGIN:VEVENT"], "\r\n")), None);
        assert_eq!(read(&file(&["BEGIN:VEVENT", "END:VALARM", "END:VEVENT"], "\r\n")), None);
        assert_eq!(read("END:VALARM"), None);
        assert_eq!(read(""), Some(vec![]));
    }

    #[test]
    fn an_added_reminder_leaves_the_event_as_it_was() {
        let text = file(
            &["BEGIN:VEVENT", "UID:k", "SUMMARY:Keep", "DTSTART:20270105T100000Z", "DTEND:20270105T110000Z", "RRULE:FREQ=WEEKLY", "END:VEVENT"],
            "\r\n",
        );
        let seen = |text: String| {
            let cal = Calendar { name: "A".into(), color: None, dir: Default::default(), read_only: false, hidden: false };
            let day = |d| NaiveDate::from_ymd_opt(2027, 1, d).unwrap();
            let o = occurrences(&from_texts(vec![cal], vec![(0, Default::default(), text)]), day(1), day(20), chrono_tz::UTC);
            o.into_iter().map(|o| (o.title, o.start, o.end, o.rrule)).collect::<Vec<_>>()
        };
        let added = add(&text, &one(&text), "Keep", TimeDelta::minutes(15)).unwrap();
        assert_eq!(seen(text.clone()).len(), 3);
        assert_eq!(seen(added), seen(text));
    }

    #[test]
    fn labels() {
        use Trigger::{At, End, Other, Start};
        let m = TimeDelta::minutes;
        let d = |n: i64| TimeDelta::days(-n);
        let clock = |h| NaiveDate::from_ymd_opt(2016, 9, 6).unwrap().and_hms_opt(h, 0, 0).unwrap();
        // (trigger, timed, all-day)
        for (t, timed, all_day) in [
            (Start(m(-30)), "30 minutes before", "23:30 the day before"),
            (Start(m(-1)), "1 minute before", "23:59 the day before"),
            (Start(m(-90)), "1 hour 30 minutes before", "22:30 the day before"),
            (Start(m(-120)), "2 hours before", "22:00 the day before"),
            (Start(m(-430)), "7 hours 10 minutes before", "16:50 the day before"),
            (Start(m(-1440)), "1 day before", "00:00 the day before"),
            (Start(d(2) - TimeDelta::hours(15)), "2 days 15 hours before", "09:00, 3 days before"),
            (Start(d(7)), "1 week before", "00:00, 7 days before"),
            (Start(d(8)), "8 days before", "00:00, 8 days before"),
            (Start(d(14)), "2 weeks before", "00:00, 14 days before"),
            (Start(m(0)), "At the start", "00:00 on the day"),
            (Start(m(120)), "2 hours after", "2 hours after"),
            (Start(TimeDelta::seconds(-90)), "1 minute 30 seconds before", "23:58 the day before"),
            (End(m(-15)), "15 minutes before the end", "15 minutes before the end"),
            (End(m(15)), "15 minutes after the end", "15 minutes after the end"),
            (End(m(0)), "At the end", "At the end"),
            (At(clock(17), true), "Sep 6 2016 10:00", "Sep 6 2016 10:00"),
            (At(clock(10), false), "Sep 6 2016 10:00", "Sep 6 2016 10:00"),
            (Other("soon".into()), "soon", "soon"),
        ] {
            let la = chrono_tz::America::Los_Angeles;
            assert_eq!(label(&t, false, la), timed, "{t:?}");
            assert_eq!(label(&t, true, la), all_day, "{t:?}");
        }
        // Extreme values from odd files must not panic.
        for t in [Start(TimeDelta::MIN), Start(TimeDelta::MAX), End(TimeDelta::MIN), At(NaiveDateTime::MIN, true), At(NaiveDateTime::MAX, true)] {
            for all_day in [false, true] {
                label(&t, all_day, chrono_tz::America::Los_Angeles);
                label(&t, all_day, chrono_tz::Asia::Tokyo);
            }
        }
    }

    #[test]
    fn sorted_nearest_first() {
        let h = |n| Trigger::Start(TimeDelta::hours(n));
        let m = |n| Trigger::Start(TimeDelta::minutes(n));
        let r = |trigger: Trigger| Reminder { trigger, raw: String::new() };
        let other = || Trigger::Other("x".into());
        let all = [h(-48), other(), m(-30), h(1), h(-2)].map(r);
        let got: Vec<_> = sorted(&all).into_iter().map(|r| r.trigger.clone()).collect();
        assert_eq!(got, [m(-30), h(1), h(-2), h(-48), other()]);
    }
}
