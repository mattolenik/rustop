//! Pure agenda logic: day grouping, month-grid dots, labels.
use crate::events::Occurrence;
use crate::quickadd::{Draft, Repeat, When};
use chrono::{Datelike, Duration, NaiveDate};
use std::collections::HashMap;

pub struct Day { pub date: NaiveDate, pub items: Vec<usize> }

fn on_date(o: &Occurrence, date: NaiveDate) -> bool {
    let (a, b) = (date.and_hms_opt(0, 0, 0).unwrap(), (date + Duration::days(1)).and_hms_opt(0, 0, 0).unwrap());
    o.start < b && o.end > a
}

/// Today is added only when it lies inside `[from, to)`.
pub fn days(occ: &[Occurrence], from: NaiveDate, to: NaiveDate, today: NaiveDate) -> Vec<Day> {
    from.iter_days().take_while(|&d| d < to).filter_map(|date| {
        let mut items: Vec<usize> = (0..occ.len()).filter(|&i| on_date(&occ[i], date)).collect();
        if items.is_empty() && date != today { return None; }
        items.sort_by(|&a, &b| {
            let (x, y) = (&occ[a], &occ[b]);
            (!x.all_day, x.start, &x.title).cmp(&(!y.all_day, y.start, &y.title))
        });
        Some(Day { date, items })
    }).collect()
}

pub fn grid_start(month: NaiveDate) -> NaiveDate {
    let first = month.with_day(1).unwrap();
    first - Duration::days(first.weekday().num_days_from_sunday() as i64)
}

pub fn dots(occ: &[Occurrence], first_cell: NaiveDate) -> HashMap<NaiveDate, Vec<usize>> {
    let mut m = HashMap::new();
    for date in first_cell.iter_days().take(42) {
        let mut cals: Vec<usize> = occ.iter().filter(|o| on_date(o, date)).map(|o| o.cal).collect();
        cals.sort();
        cals.dedup();
        cals.truncate(3);
        if !cals.is_empty() { m.insert(date, cals); }
    }
    m
}

pub fn time_label(o: &Occurrence) -> String {
    if o.all_day { "all-day".into() } else { format!("{}–{}", o.start.format("%H:%M"), o.end.format("%H:%M")) }
}

/// (bold word, grey date): "Today"/"Tomorrow"/weekday within 6 days, else short weekday.
pub fn day_heading(date: NaiveDate, today: NaiveDate) -> (String, String) {
    let (word, fmt) = match (date - today).num_days() {
        0 => ("Today".to_string(), "%A, %b %-d"),
        1 => ("Tomorrow".to_string(), "%A, %b %-d"),
        2..=6 => (date.format("%A").to_string(), "%b %-d"),
        _ => (date.format("%a").to_string(), "%b %-d"),
    };
    (word, date.format(fmt).to_string())
}

pub fn repeat_text(rrule: &str, local: chrono_tz::Tz) -> String {
    let get = |k: &str| rrule.split(';').find_map(|p| p.strip_prefix(k)?.strip_prefix('='));
    let n: u32 = get("INTERVAL").and_then(|v| v.parse().ok()).filter(|&n| n > 1).unwrap_or(1);
    let mut s = match (get("FREQ"), n) {
        (Some("DAILY"), 1) => "Daily".to_string(),
        (Some("DAILY"), n) => format!("Every {n} days"),
        (Some("WEEKLY"), 1) => match get("BYDAY").filter(|b| !b.contains(',')).and_then(weekday_name) {
            Some(w) => format!("Every {w}"),
            None => "Weekly".into(),
        },
        (Some("WEEKLY"), n) => format!("Every {n} weeks"),
        (Some("MONTHLY"), 1) => "Monthly".into(),
        (Some("MONTHLY"), n) => format!("Every {n} months"),
        (Some("YEARLY"), 1) => "Yearly".into(),
        (Some("YEARLY"), n) => format!("Every {n} years"),
        _ => return "Repeats".into(),
    };
    // A UTC UNTIL (timed events) must be shown as the local date.
    let until = get("UNTIL").and_then(|u| match u.strip_suffix('Z') {
        Some(z) => {
            let utc = chrono::NaiveDateTime::parse_from_str(z, "%Y%m%dT%H%M%S").ok()?.and_utc();
            Some(utc.with_timezone(&local).date_naive())
        }
        None => NaiveDate::parse_from_str(u.get(..8)?, "%Y%m%d").ok(),
    });
    if let Some(u) = until {
        s += &format!(" until {}", u.format("%b %-d, %Y"));
    }
    s
}

fn weekday_name(code: &str) -> Option<&'static str> {
    // Ignore any ordinal prefix (e.g. "1MO").
    let code = code.trim_start_matches(|c: char| c.is_ascii_digit() || c == '+' || c == '-');
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|&c| c == code)
        .map(|i| ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][i])
}

pub fn preview(d: &Draft, cal_name: &str) -> String {
    let when = match &d.when {
        When::AllDay { first, last } if first == last => format!("{} all-day", first.format("%a %b %-d")),
        When::AllDay { first, last } => format!("{} – {} all-day", first.format("%a %b %-d"), last.format("%a %b %-d")),
        When::Timed { start, end } => {
            let e = if end.date() == start.date() { end.format("%H:%M").to_string() } else { end.format("%a %b %-d %H:%M").to_string() };
            format!("{}–{e}", start.format("%a %b %-d %H:%M"))
        }
    };
    let mut parts = vec![d.title.clone(), when, cal_name.to_string()];
    if let Some(l) = &d.location { parts.push(format!("@ {l}")); }
    if let Some(r) = d.repeat {
        let w = match r { Repeat::Daily => "daily", Repeat::Weekly => "weekly", Repeat::Monthly => "monthly", Repeat::Yearly => "yearly" };
        parts.push(match d.until { Some(u) => format!("↻ {w} until {}", u.format("%b %-d")), None => format!("↻ {w}") });
    }
    if let Some(a) = d.alarm {
        let m = a.num_minutes();
        parts.push(format!("🔔 {}", match m {
            m if m >= 1440 && m % 1440 == 0 => format!("{}d", m / 1440),
            m if m >= 60 && m % 60 == 0 && m < 1440 => format!("{}h", m / 60),
            m => format!("{m}m"),
        }));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDateTime, TimeDelta};

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate { NaiveDate::from_ymd_opt(y, m, dd).unwrap() }
    fn t(y: i32, m: u32, dd: u32, h: u32, mi: u32) -> NaiveDateTime { d(y, m, dd).and_hms_opt(h, mi, 0).unwrap() }
    fn occ(title: &str, cal: usize, start: NaiveDateTime, end: NaiveDateTime, all_day: bool) -> Occurrence {
        Occurrence { cal, uid: title.into(), title: title.into(), start, end, all_day, tz: None, file: Default::default(), event: None,
            location: None, description: None, rrule: None, organizer: None, attendees: vec![] }
    }
    fn dates(v: &[Day]) -> Vec<NaiveDate> { v.iter().map(|x| x.date).collect() }

    #[test]
    fn crosses_midnight() {
        let o = [occ("a", 0, t(2026, 12, 5, 20, 0), t(2026, 12, 6, 1, 0), false)];
        assert_eq!(dates(&days(&o, d(2026, 12, 1), d(2026, 12, 10), d(2026, 11, 30))), [d(2026, 12, 5), d(2026, 12, 6)]);
    }
    #[test]
    fn all_day_span() {
        let o = [occ("a", 0, t(2026, 12, 20, 0, 0), t(2026, 12, 28, 0, 0), true)];
        let v = days(&o, d(2026, 12, 1), d(2027, 1, 1), d(2026, 11, 30));
        assert_eq!(v.len(), 8);
        assert_eq!((v[0].date, v[7].date), (d(2026, 12, 20), d(2026, 12, 27)));
    }
    #[test]
    fn today_always_present() {
        let v = days(&[], d(2026, 11, 30), d(2026, 12, 7), d(2026, 11, 30));
        assert_eq!((v.len(), v[0].date, v[0].items.len()), (1, d(2026, 11, 30), 0));
    }
    #[test]
    fn order_within_day() {
        let day = d(2026, 12, 2);
        let o = [
            occ("z", 0, t(2026, 12, 2, 10, 0), t(2026, 12, 2, 11, 0), false),
            occ("b", 0, t(2026, 12, 2, 9, 0), t(2026, 12, 2, 11, 0), false),
            occ("a", 0, t(2026, 12, 2, 9, 0), t(2026, 12, 2, 11, 0), false),
            occ("allday", 0, t(2026, 12, 2, 0, 0), t(2026, 12, 3, 0, 0), true),
        ];
        let v = days(&o, day, d(2026, 12, 3), d(2026, 11, 30));
        assert_eq!(v[0].items, [3, 2, 1, 0]);
    }
    #[test]
    fn grid() {
        assert_eq!(grid_start(d(2026, 12, 1)), d(2026, 11, 29));
        assert_eq!(grid_start(d(2026, 11, 15)), d(2026, 11, 1));
        let day = t(2026, 12, 2, 9, 0);
        let o: Vec<_> = [0, 1, 1, 2, 3].iter().map(|&c| occ("x", c, day, day + TimeDelta::hours(1), false)).collect();
        let m = dots(&o, d(2026, 11, 29));
        assert_eq!(m[&d(2026, 12, 2)], [0, 1, 2]);
        assert!(!m.contains_key(&d(2026, 12, 3)));
    }
    #[test]
    fn labels() {
        assert_eq!(time_label(&occ("a", 0, t(2026, 12, 2, 17, 0), t(2026, 12, 2, 21, 0), false)), "17:00–21:00");
        assert_eq!(time_label(&occ("a", 0, t(2026, 12, 2, 0, 0), t(2026, 12, 3, 0, 0), true)), "all-day");
    }
    #[test]
    fn day_heading_words() {
        let today = d(2026, 12, 1);
        let h = |date| day_heading(date, today);
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(h(today), p("Today", "Tuesday, Dec 1"));
        assert_eq!(h(d(2026, 12, 2)), p("Tomorrow", "Wednesday, Dec 2"));
        assert_eq!(h(d(2026, 12, 3)), p("Thursday", "Dec 3"));
        assert_eq!(h(d(2026, 12, 7)), p("Monday", "Dec 7"));
        assert_eq!(h(d(2026, 12, 14)), p("Mon", "Dec 14"));
        assert_eq!(h(d(2026, 11, 23)), p("Mon", "Nov 23"));
    }
    #[test]
    fn repeat_words() {
        for (r, w) in [
            ("FREQ=WEEKLY;BYDAY=TH", "Every Thursday"),
            ("FREQ=YEARLY", "Yearly"),
            ("FREQ=WEEKLY;INTERVAL=2;UNTIL=20270301T200000Z", "Every 2 weeks until Mar 1, 2027"),
            ("FREQ=DAILY", "Daily"),
            ("FREQ=MONTHLY", "Monthly"),
            ("FREQ=WEEKLY", "Weekly"),
            ("FREQ=MONTHLY;UNTIL=20270301", "Monthly until Mar 1, 2027"),
            ("garbage", "Repeats"),
        ] {
            assert_eq!(repeat_text(r, chrono_tz::America::Los_Angeles), w, "{r}");
        }
    }
    #[test]
    fn timed_until_roundtrip_wording() {
        use chrono_tz::America::Los_Angeles as LA;
        let mut dr = Draft { title: "Standup".into(),
            when: When::Timed { start: t(2026, 12, 1, 9, 30), end: t(2026, 12, 1, 9, 45) },
            repeat: Some(Repeat::Daily), until: Some(d(2027, 6, 1)), calendar_tag: None, alarm: None, location: None, notes: None };
        dr.title = "Standup".into();
        let ics = crate::write::to_ics(&dr, "u", LA, chrono::Utc::now());
        let cal = crate::events::Calendar { name: "A".into(), color: None, dir: Default::default(), read_only: false, hidden: false };
        let s = crate::events::from_texts(vec![cal], vec![(0, Default::default(), ics)]);
        let o = crate::events::occurrences(&s, d(2026, 12, 1), d(2026, 12, 2), LA);
        let w = repeat_text(o[0].rrule.as_deref().unwrap(), LA);
        assert!(w.ends_with("until Jun 1, 2027"), "{w}");
    }
    #[test]
    fn preview_line() {
        let mut dr = Draft { title: "Birthday party".into(),
            when: When::Timed { start: t(2026, 12, 5, 20, 0), end: t(2026, 12, 6, 1, 0) },
            repeat: None, until: None, calendar_tag: None, alarm: Some(TimeDelta::minutes(15)),
            location: Some("Alex's place".into()), notes: None };
        assert_eq!(preview(&dr, "Matt Olenik"), "Birthday party · Sat Dec 5 20:00–Sun Dec 6 01:00 · Matt Olenik · @ Alex's place · 🔔 15m");
        dr.when = When::Timed { start: t(2026, 12, 5, 20, 0), end: t(2026, 12, 5, 21, 0) };
        dr.alarm = Some(TimeDelta::days(1));
        dr.location = None;
        assert_eq!(preview(&dr, "C"), "Birthday party · Sat Dec 5 20:00–21:00 · C · 🔔 1d");
        dr.when = When::AllDay { first: d(2026, 12, 20), last: d(2026, 12, 27) };
        dr.repeat = Some(Repeat::Weekly);
        dr.until = Some(d(2027, 6, 1));
        dr.alarm = Some(TimeDelta::minutes(90));
        assert_eq!(preview(&dr, "C"), "Birthday party · Sun Dec 20 – Sun Dec 27 all-day · C · ↻ weekly until Jun 1 · 🔔 90m");
        dr.when = When::AllDay { first: d(2026, 12, 20), last: d(2026, 12, 20) };
        dr.repeat = None;
        dr.alarm = Some(TimeDelta::minutes(60));
        assert_eq!(preview(&dr, "C"), "Birthday party · Sun Dec 20 all-day · C · 🔔 1h");
    }
}
