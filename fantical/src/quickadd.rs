//! Quick-add text parser: a port of `~/.local/bin/qcal`'s `parse()`.
//! Pure: no I/O, no regex. Each qcal regex is a small byte-level matcher.
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};

#[derive(Debug, Clone, PartialEq)]
pub enum When {
    AllDay { first: NaiveDate, last: NaiveDate },
    Timed { start: NaiveDateTime, end: NaiveDateTime },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Repeat {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub title: String,
    pub when: When,
    pub repeat: Option<Repeat>,
    pub until: Option<NaiveDate>,
    pub calendar_tag: Option<String>,
    pub alarm: Option<TimeDelta>,
    pub location: Option<String>,
    pub notes: Option<String>,
}

impl Draft {
    /// The event's first day: the first all-day date, or the timed start's date.
    pub fn first_date(&self) -> NaiveDate {
        match self.when {
            When::AllDay { first, .. } => first,
            When::Timed { start, .. } => start.date(),
        }
    }
}

const WEEKDAYS: [(&str, u32); 18] = [
    ("mon", 0), ("monday", 0), ("tue", 1), ("tues", 1), ("tuesday", 1), ("wed", 2), ("weds", 2),
    ("wednesday", 2), ("thu", 3), ("thur", 3), ("thurs", 3), ("thursday", 3), ("fri", 4),
    ("friday", 4), ("sat", 5), ("saturday", 5), ("sun", 6), ("sunday", 6),
];
const MONTHS: [(&str, u32); 24] = [
    ("jan", 1), ("january", 1), ("feb", 2), ("february", 2), ("mar", 3), ("march", 3), ("apr", 4),
    ("april", 4), ("may", 5), ("jun", 6), ("june", 6), ("jul", 7), ("july", 7), ("aug", 8),
    ("august", 8), ("sep", 9), ("sept", 9), ("september", 9), ("oct", 10), ("october", 10),
    ("nov", 11), ("november", 11), ("dec", 12), ("december", 12),
];

fn lookup(t: &[(&str, u32)], w: &str) -> Option<u32> {
    t.iter().find(|(k, _)| *k == w).map(|x| x.1)
}

// ---- byte-level helpers -------------------------------------------------

fn isw(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 128
}
/// qcal's B: token start boundary.
fn bok(b: &[u8], i: usize) -> bool {
    i == 0 || !(isw(b[i - 1]) || b"@#!:/".contains(&b[i - 1]))
}
/// qcal's E: token end boundary.
fn eok(b: &[u8], i: usize) -> bool {
    i >= b.len() || !(isw(b[i]) || b[i] == b'/')
}
fn ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}
fn ws1(b: &[u8], i: usize) -> Option<usize> {
    let j = ws(b, i);
    (j > i).then_some(j)
}
fn lit(b: &[u8], i: usize, w: &str) -> Option<usize> {
    b.get(i..)?.starts_with(w.as_bytes()).then(|| i + w.len())
}
fn first_lit(b: &[u8], i: usize, ws_: &[&str]) -> Option<usize> {
    ws_.iter().find_map(|w| lit(b, i, w))
}
fn digs(b: &[u8], i: usize, min: usize, max: usize) -> Option<(u32, usize)> {
    let mut j = i;
    while j < b.len() && j - i < max && b[j].is_ascii_digit() {
        j += 1;
    }
    if j - i < min {
        return None;
    }
    std::str::from_utf8(&b[i..j]).ok()?.parse().ok().map(|v| (v, j))
}
fn alpha(b: &[u8], i: usize) -> (&str, usize) {
    let mut j = i;
    while j < b.len() && b[j].is_ascii_alphabetic() {
        j += 1;
    }
    (std::str::from_utf8(&b[i..j]).unwrap_or(""), j)
}
fn ord(b: &[u8], i: usize) -> usize {
    first_lit(b, i, &["st", "nd", "rd", "th"]).unwrap_or(i)
}
/// First position (passing B) where `f` matches; `f` applies E itself.
fn scan<T>(l: &str, f: impl Fn(&[u8], usize) -> Option<(usize, T)>) -> Option<(usize, usize, T)> {
    let b = l.as_bytes();
    (0..b.len())
        .filter(|&i| l.is_char_boundary(i) && bok(b, i))
        .find_map(|i| f(b, i).map(|(e, t)| (i, e, t)))
}

/// An amount like `15m` or `2 h` starting at `i`, in lowercase bytes, and where it ends.
fn amount_at(b: &[u8], i: usize) -> Option<(TimeDelta, usize)> {
    let (n, j) = digs(b, i, 1, 9)?;
    let j = ws(b, j);
    let unit = match b.get(j)? {
        b'm' => TimeDelta::minutes,
        b'h' => TimeDelta::hours,
        b'd' => TimeDelta::days,
        _ => return None,
    };
    Some((unit(n.into()), j + 1))
}

/// "15m", "2 h", "1d": the whole text, as after quick add's `!`.
pub fn amount(text: &str) -> Option<TimeDelta> {
    let text = text.trim().to_ascii_lowercase();
    amount_at(text.as_bytes(), 0).filter(|&(_, e)| e == text.len()).map(|(d, _)| d)
}

// ---- times --------------------------------------------------------------

#[derive(Clone, Copy)]
enum T {
    Word(u32),
    H24(u32, u32),
    Ap(u32, u32, Option<u8>),
}

/// Candidate matches of qcal's TIME, most preferred first (regex backtracking order).
fn time_cands(b: &[u8], i: usize) -> Vec<(usize, T)> {
    let mut v = vec![];
    if let Some((h, j)) = digs(b, i, 1, 2) {
        let mut opts = vec![];
        if b.get(j) == Some(&b':')
            && let Some((m, k)) = digs(b, j + 1, 2, 2) {
                opts.push((m, k));
            }
        opts.push((0, j));
        for (m, j) in opts {
            let j = ws(b, j);
            if let Some(&c) = b.get(j).filter(|c| **c == b'a' || **c == b'p') {
                let mut k = j + 1;
                for ch in *b".m." {
                    if b.get(k) == Some(&ch) {
                        k += 1;
                    }
                }
                v.push((k, T::Ap(h, m, Some(c))));
            }
        }
        if b.get(j) == Some(&b':')
            && let Some((m, k)) = digs(b, j + 1, 2, 2) {
                v.push((k, T::H24(h, m)));
            }
    }
    if let Some(e) = lit(b, i, "noon") {
        v.push((e, T::Word(12)));
    }
    if let Some(e) = lit(b, i, "midnight") {
        v.push((e, T::Word(0)));
    }
    v
}

fn to_time(t: T, default_ap: Option<u8>) -> Result<NaiveTime, String> {
    let (h, m) = match t {
        T::Word(h) => (h, 0),
        T::H24(h, m) => {
            if h > 23 || m > 59 {
                return Err(format!("bad time {h}:{m:02}"));
            }
            (h, m)
        }
        T::Ap(h, m, ap) => {
            let ap = ap.or(default_ap);
            if !(1..=12).contains(&h) || m > 59 {
                return Err(format!("bad time {h}:{m:02}{}m", ap.map_or(' ', |c| c as char)));
            }
            (h % 12 + if ap == Some(b'p') { 12 } else { 0 }, m)
        }
    };
    NaiveTime::from_hms_opt(h, m, 0).ok_or_else(|| format!("bad time {h}:{m:02}"))
}

fn time_range(l: &str) -> Option<(usize, usize, T, T)> {
    let seps_a = ["-", "–", "to", "until", "till"];
    let tail = |b: &[u8], ae: usize, seps: &[&str]| -> Option<(usize, T)> {
        let j = ws(b, ae);
        seps.iter().filter_map(|s| lit(b, j, s)).find_map(|k| {
            time_cands(b, ws(b, k)).into_iter().find(|(e, _)| eok(b, *e))
        })
    };
    let starts = |b: &[u8], i: usize| -> Vec<usize> {
        let mut v = vec![];
        if let Some(j) = first_lit(b, i, &["at", "from"]).and_then(|j| ws1(b, j)) {
            v.push(j);
        }
        v.push(i);
        v
    };
    scan(l, |b, i| {
        starts(b, i).into_iter().find_map(|s| {
            time_cands(b, s).into_iter().find_map(|(ae, ta)| tail(b, ae, &seps_a).map(|(be, tb)| (be, (ta, tb))))
        })
    })
    .or_else(|| {
        scan(l, |b, i| {
            starts(b, i).into_iter().find_map(|s| {
                let (h, j) = digs(b, s, 1, 2)?;
                let (m, j) = match (b.get(j), digs(b, j + 1, 2, 2)) {
                    (Some(b':'), Some((m, k))) => (m, k),
                    _ => (0, j),
                };
                tail(b, j, &["-", "–", "to"]).map(|(be, tb)| (be, (T::Ap(h, m, None), tb)))
            })
        })
    })
    .map(|(a, e, (ta, tb))| (a, e, ta, tb))
}

// ---- dates --------------------------------------------------------------

#[derive(Clone, Copy)]
enum D {
    Today,
    Tomorrow,
    AfterTomorrow,
    Wd(bool, u32),
    In(i64, u8),
    Iso(i32, u32, u32),
    Slash(u32, u32, Option<i32>),
    Md(u32, u32, Option<i32>),
}

fn year_tail(b: &[u8], i: usize) -> Option<(i32, usize)> {
    let j = if b.get(i) == Some(&b',') { i + 1 } else { i };
    let (y, k) = digs(b, ws1(b, j)?, 4, 4)?;
    Some((y as i32, k))
}

/// Candidate matches of qcal's DATE_WORD, most preferred first.
fn date_cands(b: &[u8], i: usize) -> Vec<(usize, D)> {
    let mut v = vec![];
    // day after tomorrow
    for s in [first_lit(b, i, &["the"]).and_then(|j| ws1(b, j)), Some(i)].into_iter().flatten() {
        let r = lit(b, s, "day").and_then(|j| ws1(b, j)).and_then(|j| lit(b, j, "after")).and_then(|j| ws1(b, j)).and_then(|j| lit(b, j, "tomorrow"));
        if let Some(e) = r {
            v.push((e, D::AfterTomorrow));
        }
    }
    for (w, d) in [("today", D::Today), ("tonight", D::Today), ("tomorrow", D::Tomorrow), ("tmrw", D::Tomorrow), ("tmr", D::Tomorrow)] {
        if let Some(e) = lit(b, i, w) {
            v.push((e, d));
        }
    }
    // weekday, optionally next/this
    let w0 = alpha(b, i).0;
    for (s, next) in [(first_lit(b, i, &["next", "this"]).and_then(|j| ws1(b, j)), w0 == "next"), (Some(i), false)] {
        if let Some(s) = s {
            let (w, e) = alpha(b, s);
            if let Some(n) = lookup(&WEEKDAYS, w) {
                v.push((e, D::Wd(next, n)));
            }
        }
    }
    // in N days/weeks/months
    if let Some(j) = lit(b, i, "in").and_then(|j| ws1(b, j)) {
        let q = if let Some((n, e)) = digs(b, j, 1, 9) {
            Some((n as i64, e))
        } else {
            let (w, e) = alpha(b, j);
            ["a", "an", "one", "two", "three"].iter().position(|x| *x == w).map(|p| ([1, 1, 1, 2, 3][p], e))
        };
        if let Some((n, e)) = q.and_then(|(n, e)| ws1(b, e).map(|k| (n, k))) {
            let (u, e) = alpha(b, e);
            let u = u.strip_suffix('s').unwrap_or(u);
            if let Some(p) = ["day", "week", "month"].iter().position(|x| *x == u) {
                v.push((e, D::In(n, p as u8)));
            }
        }
    }
    // Mon 5th [, 2027]
    let (w, e) = alpha(b, i);
    if let Some(mo) = lookup(&MONTHS, w) {
        let j = if b.get(e) == Some(&b'.') { e + 1 } else { e };
        if let Some((d, k)) = ws1(b, j).and_then(|j| digs(b, j, 1, 2)) {
            let k = ord(b, k);
            if let Some((y, e)) = year_tail(b, k) {
                v.push((e, D::Md(mo, d, Some(y))));
            }
            v.push((k, D::Md(mo, d, None)));
        }
    }
    // 5th [of] Mon [, 2027]
    if let Some((d, j)) = digs(b, i, 1, 2)
        && let Some(j) = ws1(b, ord(b, j)) {
            let (w1, e1) = alpha(b, j);
            let j = if w1 == "of" { ws1(b, e1).unwrap_or(j) } else { j };
            let (w, e) = alpha(b, j);
            if let Some(mo) = lookup(&MONTHS, w) {
                let k = if b.get(e) == Some(&b'.') { e + 1 } else { e };
                if let Some((y, e)) = year_tail(b, k) {
                    v.push((e, D::Md(mo, d, Some(y))));
                }
                v.push((k, D::Md(mo, d, None)));
            }
        }
    // 2026-12-05
    if let Some((y, j)) = digs(b, i, 4, 4)
        && let Some((m, j)) = lit(b, j, "-").and_then(|j| digs(b, j, 2, 2))
            && let Some((d, j)) = lit(b, j, "-").and_then(|j| digs(b, j, 2, 2)) {
                v.push((j, D::Iso(y as i32, m, d)));
            }
    // 12/5[/27]
    if let Some((a, j)) = digs(b, i, 1, 2)
        && let Some((c, j)) = lit(b, j, "/").and_then(|j| digs(b, j, 1, 2)) {
            if let Some((y, e)) = lit(b, j, "/").and_then(|j| digs(b, j, 2, 4)) {
                v.push((e, D::Slash(a, c, Some(y as i32))));
            }
            v.push((j, D::Slash(a, c, None)));
        }
    v
}

fn safe_date(y: i32, m: u32, d: u32) -> Result<NaiveDate, String> {
    NaiveDate::from_ymd_opt(y, m, d).ok_or_else(|| format!("invalid date {y}-{m:02}-{d:02}"))
}

fn year_fill(m: u32, d: u32, year: Option<i32>, today: NaiveDate) -> Result<NaiveDate, String> {
    if let Some(y) = year {
        return safe_date(if y < 100 { y + 2000 } else { y }, m, d);
    }
    let c = safe_date(today.year(), m, d)?;
    if c >= today { Ok(c) } else { safe_date(today.year() + 1, m, d) }
}

fn resolve(d: D, today: NaiveDate) -> Result<NaiveDate, String> {
    let days = |n: i64| {
        TimeDelta::try_days(n).and_then(|d| today.checked_add_signed(d)).ok_or_else(|| "date out of range".to_string())
    };
    match d {
        D::Today => Ok(today),
        D::Tomorrow => days(1),
        D::AfterTomorrow => days(2),
        D::Wd(next, w) => days(((w + 7 - today.weekday().num_days_from_monday()) % 7) as i64 + if next { 7 } else { 0 }),
        D::In(n, 0) => days(n),
        D::In(n, 1) => days(7 * n),
        D::In(n, _) => {
            let mo = today.month0() as i64 + n;
            let (y, mo) = (today.year() + (mo / 12) as i32, (mo % 12) as u32 + 1);
            let cap = if mo == 2 { 28 } else if [4, 6, 9, 11].contains(&mo) { 30 } else { 31 };
            safe_date(y, mo, today.day().min(cap)).map_err(|_| "date out of range".to_string())
        }
        D::Iso(y, m, d) => safe_date(y, m, d),
        D::Slash(m, d, y) | D::Md(m, d, y) => year_fill(m, d, y, today),
    }
}

/// A date (candidate chosen by E) starting at `i`, optionally after one of `pre`.
fn date_at(b: &[u8], i: usize, pre: &str) -> Option<(usize, D)> {
    let starts = [lit(b, i, pre).and_then(|j| ws1(b, j)), Some(i)];
    starts.into_iter().flatten().find_map(|s| date_cands(b, s).into_iter().find(|(e, _)| eok(b, *e)))
}

// ---- parse --------------------------------------------------------------

/// What a recognised byte range of the input was, so the UI can colour it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Date,
    Location,
    Calendar,
    Repeat,
    Alarm,
    Notes,
}

/// Byte range in the original text that the parser recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: SpanKind,
}

// Blank with same-length padding so positions in `s` stay aligned with the input.
fn cut(s: &mut String, l: &mut String, a: usize, b: usize, kind: SpanKind, sp: &mut Vec<Span>) {
    let pad = " ".repeat(b - a);
    s.replace_range(a..b, &pad);
    l.replace_range(a..b, &pad);
    sp.push(Span { start: a, end: b, kind });
}

#[cfg(test)] // the UI uses `parse_with_spans`; tests keep this shorter form
pub fn parse(text: &str, now: NaiveDateTime) -> Result<Draft, String> {
    parse_with_spans(text, now).0
}

/// Like `parse`, plus the recognised spans (sorted, in `text` byte offsets), even on `Err`.
pub fn parse_with_spans(text: &str, now: NaiveDateTime) -> (Result<Draft, String>, Vec<Span>) {
    let mut sp = Vec::new();
    let r = parse_inner(text, now, &mut sp);
    // `s` is " " + text.trim() + " ", so s-position p is text-position p - 1 + leading trim.
    let lead = text.len() - text.trim_start().len();
    for x in &mut sp {
        x.start = x.start - 1 + lead;
        x.end = x.end - 1 + lead;
    }
    sp.sort_by_key(|x| x.start);
    (r, sp)
}

fn parse_inner(text: &str, now: NaiveDateTime, sp: &mut Vec<Span>) -> Result<Draft, String> {
    let today = now.date();
    let mut s = format!(" {} ", text.trim());
    let mut l = s.to_ascii_lowercase();
    let (mut notes, mut cal, mut alarm, mut repeat, mut until) = (None, None, None, None, None);
    let (mut start_date, mut end_date): (Option<NaiveDate>, Option<NaiveDate>) = (None, None);
    let (mut start_time, mut end_time, mut duration) = (None, None, None);

    if let Some(i) = s.find("::") {
        notes = Some(s[i + 2..].trim().to_string()).filter(|n| !n.is_empty());
        sp.push(Span { start: i, end: s.trim_end().len(), kind: SpanKind::Notes });
        s.truncate(i);
        s.push(' ');
        l.truncate(i);
        l.push(' ');
    }

    // calendar tag: #word at a token start
    if let Some((a, e)) = s.char_indices().find_map(|(i, c)| {
        let prev_ok = i == 0 || s[..i].ends_with(char::is_whitespace);
        let rest = &s[i + c.len_utf8()..];
        let n = rest.find(char::is_whitespace).unwrap_or(rest.len());
        (c == '#' && prev_ok && n > 0).then_some((i, i + 1 + n))
    }) {
        cal = Some(s[a + 1..e].to_string());
        cut(&mut s, &mut l, a, e, SpanKind::Calendar, sp);
    }
    // alarm: !15m
    if let Some((a, e, d)) = scan(&l, |b, i| {
        let ok_prev = i == 0 || b[i - 1].is_ascii_whitespace();
        if b[i] != b'!' || !ok_prev {
            return None;
        }
        let (d, e) = amount_at(b, i + 1)?;
        (e >= b.len() || !isw(b[e])).then_some((e, d))
    }) {
        alarm = Some(d);
        cut(&mut s, &mut l, a, e, SpanKind::Alarm, sp);
    }
    // `scan` requires bok at '!' which excludes nothing here; '!' itself is checked above.

    // recurrence
    let mut had_rep = false;
    if let Some((a, e, w)) = scan(&l, |b, i| {
        let w = if let Some(j) = lit(b, i, "every").and_then(|j| ws1(b, j)) {
            let (w, e) = alpha(b, j);
            (["day", "week", "month", "year"].contains(&w) || lookup(&WEEKDAYS, w).is_some()).then_some((w, e))?
        } else {
            let (w, e) = alpha(b, i);
            (["daily", "weekly", "monthly", "yearly", "annually"].contains(&w)).then_some((w, e))?
        };
        eok(b, w.1).then(|| (w.1, w.0.to_string()))
    }) {
        had_rep = true;
        repeat = Some(match w.as_str() {
            "day" | "daily" => Repeat::Daily,
            "month" | "monthly" => Repeat::Monthly,
            "year" | "yearly" | "annually" => Repeat::Yearly,
            _ => Repeat::Weekly,
        });
        if let Some(n) = lookup(&WEEKDAYS, &w) {
            start_date = Some(resolve(D::Wd(false, n), today)?);
        }
        cut(&mut s, &mut l, a, e, SpanKind::Repeat, sp);
        if let Some((a, e, d)) = scan(&l, |b, i| {
            let (w, e) = alpha(b, i);
            if !["until", "till", "thru", "through"].contains(&w) {
                return None;
            }
            let j = ws1(b, e)?;
            date_cands(b, j).into_iter().find(|(e, _)| eok(b, *e))
        }) {
            until = Some(resolve(d, today)?);
            cut(&mut s, &mut l, a, e, SpanKind::Repeat, sp);
        }
    }

    // time range, else single time
    if let Some((a, e, ta, tb)) = time_range(&l) {
        let end = to_time(tb, None)?;
        let ap_end = if let T::Ap(_, _, Some(c)) = tb { Some(c) } else { None };
        // A bare start hour beside a 24-hour (or word) end is 24-hour too.
        let ta = match (ta, ap_end) { (T::Ap(h, m, None), None) => T::H24(h, m), _ => ta };
        let mut start = to_time(ta, ap_end)?;
        if let Some(c) = ap_end && !matches!(ta, T::Ap(_, _, Some(_))) && start > end {
            start = to_time(ta, Some(if c == b'a' { b'p' } else { b'a' }))?;
        }
        start_time = Some(start);
        end_time = Some(end);
        cut(&mut s, &mut l, a, e, SpanKind::Date, sp);
    } else if let Some((a, e, t)) = scan(&l, |b, i| {
        let starts = [lit(b, i, "at").and_then(|j| ws1(b, j)), lit(b, i, "@").map(|j| ws(b, j)), Some(i)];
        starts.into_iter().flatten().find_map(|s| time_cands(b, s).into_iter().find(|(e, _)| eok(b, *e)))
    }) {
        start_time = Some(to_time(t, None)?);
        cut(&mut s, &mut l, a, e, SpanKind::Date, sp);
    }

    // duration
    if let Some((a, e, d)) = scan(&l, |b, i| {
        let starts = [lit(b, i, "for").and_then(|j| ws1(b, j)), Some(i)];
        starts.into_iter().flatten().find_map(|j| {
            // 1h30m
            if let Some((h, k)) = digs(b, j, 1, 9) {
                let k = ws(b, k);
                if let Some((m, k)) = lit(b, k, "h").and_then(|k| digs(b, ws(b, k), 1, 9)) {
                    let k = ws(b, k);
                    if let Some(mut e) = lit(b, k, "m") {
                        e = lit(b, e, "in").unwrap_or(e);
                        e = lit(b, e, "s").unwrap_or(e);
                        if eok(b, e) {
                            return Some((e, TimeDelta::minutes(h as i64 * 60 + m as i64)));
                        }
                    }
                }
            }
            // 1.5 hours / 90 min
            if let Some((n, k)) = digs(b, j, 1, 9) {
                let (k, n) = match (b.get(k), digs(b, k + 1, 1, 9)) {
                    (Some(b'.'), Some((_, e))) => (e, std::str::from_utf8(&b[j..e]).ok()?.parse::<f64>().ok()?),
                    _ => (k, n as f64),
                };
                let (u, e) = alpha(b, ws(b, k));
                if eok(b, e) {
                    if ["h", "hr", "hrs", "hour", "hours"].contains(&u) {
                        return Some((e, TimeDelta::try_seconds((n * 3600.0).round() as i64)?));
                    }
                    if ["m", "min", "mins", "minute", "minutes"].contains(&u) {
                        return Some((e, TimeDelta::try_seconds((n * 60.0).round() as i64)?));
                    }
                }
            }
            // half an hour / an hour
            let (w, e) = alpha(b, j);
            let (half, k) = if w == "half" { (true, ws1(b, e)?) } else { (false, j) };
            let (w, e) = alpha(b, k);
            if w == "a" || w == "an" {
                let e = lit(b, ws1(b, e)?, "hour")?;
                return eok(b, e).then_some((e, TimeDelta::minutes(if half { 30 } else { 60 })));
            }
            None
        })
    }) {
        duration = Some(d);
        cut(&mut s, &mut l, a, e, SpanKind::Date, sp);
    }

    // dates: span, then month-day span, then single
    let seps = ["-", "–", "to", "until", "till", "thru", "through"];
    if let Some((a, e, (da, db))) = scan(&l, |b, i| {
        let starts = [lit(b, i, "from").and_then(|j| ws1(b, j)), Some(i)];
        starts.into_iter().flatten().find_map(|s| {
            date_cands(b, s).into_iter().find_map(|(ae, da)| {
                let j = ws(b, ae);
                seps.iter().filter_map(|p| lit(b, j, p)).find_map(|k| {
                    date_cands(b, ws(b, k)).into_iter().find(|(e, _)| eok(b, *e)).map(|(e, db)| (e, (da, db)))
                })
            })
        })
    }) {
        let ed = resolve(db, today)?;
        start_date = Some(match (da, db) {
            // A year typed only on the end date dates the start too: its last occurrence up to the end.
            (D::Md(m, d, None) | D::Slash(m, d, None), D::Md(_, _, Some(_)) | D::Slash(_, _, Some(_))) => {
                let c = safe_date(ed.year(), m, d)?;
                if c <= ed { c } else { safe_date(ed.year() - 1, m, d)? }
            }
            _ => resolve(da, today)?,
        });
        end_date = Some(ed);
        cut(&mut s, &mut l, a, e, SpanKind::Date, sp);
    } else if let Some((a, e, (mo, d1, d2, y))) = scan(&l, |b, i| {
        let (w, e) = alpha(b, i);
        let mo = lookup(&MONTHS, w)?;
        let j = ws1(b, if b.get(e) == Some(&b'.') { e + 1 } else { e })?;
        let (d1, j) = digs(b, j, 1, 2)?;
        let j = ws(b, j);
        let j = ws(b, first_lit(b, j, &["-", "–"])?);
        let (d2, e) = digs(b, j, 1, 2)?;
        let (y, e) = year_tail(b, e).filter(|x| eok(b, x.1)).map_or((None, e), |(y, k)| (Some(y), k));
        eok(b, e).then_some((e, (mo, d1, d2, y)))
    }) {
        let sd = year_fill(mo, d1, y, today)?;
        start_date = Some(sd);
        end_date = Some(safe_date(sd.year(), sd.month(), d2)?);
        cut(&mut s, &mut l, a, e, SpanKind::Date, sp);
    } else if let Some((a, e, d)) = scan(&l, |b, i| date_at(b, i, "on")) {
        if start_date.is_some() && had_rep {
            return Err("give either 'every <weekday>' or a start date, not both".into());
        }
        start_date = Some(resolve(d, today)?);
        cut(&mut s, &mut l, a, e, SpanKind::Date, sp);
    }
    if let (Some(e), Some(st)) = (end_date, start_date)
        && e < st {
            return Err("end date is before start date".into());
        }

    // all-day marker
    while let Some((a, e, ())) = scan(&l, |b, i| {
        let j = lit(b, i, "all")?;
        let j = (b.get(j)? .is_ascii_whitespace() || b[j] == b'-').then_some(j + 1)?;
        let e = lit(b, j, "day")?;
        eok(b, e).then_some((e, ()))
    }) {
        cut(&mut s, &mut l, a, e, SpanKind::Date, sp);
    }

    // location: '@' to end
    let mut location = None;
    if let Some(i) = s.char_indices().find_map(|(i, c)| (c == '@' && (i == 0 || s[..i].ends_with(char::is_whitespace))).then_some(i)) {
        // Earlier cuts left blank padding in here; keep only the real tokens.
        let words = s[i + 1..].split_whitespace().collect::<Vec<_>>().join(" ");
        location = Some(words.trim_matches(|c| c == ' ' || c == ',').to_string()).filter(|x| !x.is_empty());
        let end = s.trim_end().len();
        let mut run = None;
        for (k, b) in s.bytes().enumerate().take(end).skip(i) {
            match (b.is_ascii_whitespace(), run) {
                (false, None) => run = Some(k),
                (true, Some(a)) => {
                    sp.push(Span { start: a, end: k, kind: SpanKind::Location });
                    run = None;
                }
                _ => {}
            }
        }
        if let Some(a) = run {
            sp.push(Span { start: a, end, kind: SpanKind::Location });
        }
        s.truncate(i);
    }

    // title
    let strip = |t: &str| t.trim_matches(|c| " ,-–".contains(c)).to_string();
    let mut title = strip(&s.split_whitespace().collect::<Vec<_>>().join(" "));
    for _ in 0..3 {
        if let Some((f, rest)) = title.split_once(' ')
            && ["on", "at", "from", "for", "in"].contains(&f.to_lowercase().as_str()) {
                title = rest.to_string();
            }
        if let Some((rest, w)) = title.rsplit_once(' ')
            && ["on", "at", "from", "for", "in", "and"].contains(&w.to_lowercase().as_str()) {
                title = rest.to_string();
            }
        title = strip(&title);
    }
    if title.is_empty() {
        return Err("no title left after parsing".into());
    }

    let when = if let Some(st) = start_time {
        let sd = start_date.unwrap_or(if st > now.time() { today } else { today.succ_opt().ok_or("date out of range")? });
        let start = sd.and_time(st);
        let end = match end_time {
            None if end_date.is_some() => return Err("a date range with a time needs an end time".into()),
            None => start.checked_add_signed(duration.unwrap_or(TimeDelta::hours(1))).ok_or("date out of range")?,
            Some(et) => {
                let e = end_date.unwrap_or(sd).and_time(et);
                if e <= start { sd.succ_opt().ok_or("date out of range")?.and_time(et) } else { e }
            }
        };
        When::Timed { start, end }
    } else {
        if duration.is_some() {
            return Err("duration given but no start time".into());
        }
        let first = start_date.ok_or("no date or time found")?;
        When::AllDay { first, last: end_date.unwrap_or(first) }
    };
    let d = Draft { title, when, repeat, until, calendar_tag: cal, alarm, location, notes };
    if d.until.is_some_and(|u| u < d.first_date()) {
        return Err("until is before the start".into());
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> NaiveDateTime {
        d(2026, 11, 28).and_hms_opt(10, 0, 0).unwrap()
    }
    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }
    fn t(y: i32, m: u32, dd: u32, h: u32, mi: u32) -> NaiveDateTime {
        d(y, m, dd).and_hms_opt(h, mi, 0).unwrap()
    }
    fn p(s: &str) -> Draft {
        parse(s, now()).unwrap()
    }
    fn timed(s: &str, a: NaiveDateTime, b: NaiveDateTime) -> Draft {
        let r = p(s);
        assert_eq!(r.when, When::Timed { start: a, end: b }, "{s}");
        r
    }
    fn allday(s: &str, a: NaiveDate, b: NaiveDate) -> Draft {
        let r = p(s);
        assert_eq!(r.when, When::AllDay { first: a, last: b }, "{s}");
        r
    }

    #[test]
    fn dentist() {
        let r = timed("Dentist tomorrow 3pm", t(2026, 11, 29, 15, 0), t(2026, 11, 29, 16, 0));
        assert_eq!(r.title, "Dentist");
    }
    #[test]
    fn lunch() {
        let r = timed("Lunch with Sam friday at noon for 90 min @ Joe's Cafe", t(2026, 12, 4, 12, 0), t(2026, 12, 4, 13, 30));
        assert_eq!((r.title.as_str(), r.location.as_deref()), ("Lunch with Sam", Some("Joe's Cafe")));
    }
    #[test]
    fn team_sync() {
        let r = timed("Team sync every tuesday 10-10:30am #work", t(2026, 12, 1, 10, 0), t(2026, 12, 1, 10, 30));
        assert_eq!((r.title.as_str(), r.repeat, r.calendar_tag.as_deref()), ("Team sync", Some(Repeat::Weekly), Some("work")));
    }
    #[test]
    fn flight() {
        let r = timed("Flight to NYC dec 5 7:15am-9:40am", t(2026, 12, 5, 7, 15), t(2026, 12, 5, 9, 40));
        assert_eq!(r.title, "Flight to NYC");
    }
    #[test]
    fn vacation() {
        let r = allday("Vacation dec 20 - dec 27", d(2026, 12, 20), d(2026, 12, 27));
        assert_eq!(r.title, "Vacation");
    }
    #[test]
    fn conference() {
        let r = allday("Conference jan 12-14", d(2027, 1, 12), d(2027, 1, 14));
        assert_eq!(r.title, "Conference");
    }
    #[test]
    fn call_mom() {
        let r = timed("Call mom in 2 days at 6pm !15m", t(2026, 11, 30, 18, 0), t(2026, 11, 30, 19, 0));
        assert_eq!((r.title.as_str(), r.alarm), ("Call mom", Some(TimeDelta::minutes(15))));
    }
    #[test]
    fn gym() {
        let r = timed("Gym 7am", t(2026, 11, 29, 7, 0), t(2026, 11, 29, 8, 0));
        assert_eq!(r.title, "Gym");
    }
    #[test]
    fn review() {
        let r = timed("Review 11-1pm", t(2026, 11, 28, 11, 0), t(2026, 11, 28, 13, 0));
        assert_eq!(r.title, "Review");
    }
    #[test]
    fn rent() {
        let r = allday("Pay rent monthly 12/1 until 6/1/27", d(2026, 12, 1), d(2026, 12, 1));
        assert_eq!((r.title.as_str(), r.repeat, r.until), ("Pay rent", Some(Repeat::Monthly), Some(d(2027, 6, 1))));
    }
    #[test]
    fn until_before_start_errors() {
        assert_eq!(parse("Pay rent monthly 12/1 until 6/1/26", now()).unwrap_err(), "until is before the start");
    }
    #[test]
    fn birthday_party() {
        let r = timed("Birthday party next sat 8pm-1am @ Alex's place :: bring cake", t(2026, 12, 5, 20, 0), t(2026, 12, 6, 1, 0));
        assert_eq!((r.title.as_str(), r.location.as_deref(), r.notes.as_deref()), ("Birthday party", Some("Alex's place"), Some("bring cake")));
    }
    #[test]
    fn standup() {
        let r = timed("Standup daily 9:30 15m", t(2026, 11, 29, 9, 30), t(2026, 11, 29, 9, 45));
        assert_eq!((r.title.as_str(), r.repeat), ("Standup", Some(Repeat::Daily)));
    }
    #[test]
    fn movie() {
        let r = timed("Movie tonight 7:30pm 2h30m", t(2026, 11, 28, 19, 30), t(2026, 11, 28, 22, 0));
        assert_eq!(r.title, "Movie");
    }
    #[test]
    fn moms_birthday() {
        let r = allday("Mom's birthday 3rd of march yearly", d(2027, 3, 3), d(2027, 3, 3));
        assert_eq!((r.title.as_str(), r.repeat), ("Mom's birthday", Some(Repeat::Yearly)));
    }
    #[test]
    fn meeting() {
        let r = timed("Meeting at the office 2pm for half an hour", t(2026, 11, 28, 14, 0), t(2026, 11, 28, 14, 30));
        assert_eq!(r.title, "Meeting at the office");
    }
    #[test]
    fn sprint() {
        let r = timed("Sprint planning 2026-12-07 13:00 to 14:30", t(2026, 12, 7, 13, 0), t(2026, 12, 7, 14, 30));
        assert_eq!(r.title, "Sprint planning");
    }
    #[test]
    fn err_no_date() {
        assert_eq!(parse("nothing here", now()).unwrap_err(), "no date or time found");
    }
    #[test]
    fn err_no_title() {
        assert_eq!(parse("tomorrow 3pm", now()).unwrap_err(), "no title left after parsing");
    }
    #[test]
    fn err_invalid_date() {
        assert_eq!(parse("Thing feb 30", now()).unwrap_err(), "invalid date 2026-02-30");
    }
    #[test]
    fn tonight_and_tmrw() {
        timed("x tonight 9pm", t(2026, 11, 28, 21, 0), t(2026, 11, 28, 22, 0));
        timed("x tmrw 9am", t(2026, 11, 29, 9, 0), t(2026, 11, 29, 10, 0));
    }
    #[test]
    fn weekday_rules() {
        timed("x sat 9am", t(2026, 11, 28, 9, 0), t(2026, 11, 28, 10, 0));
        timed("x next sat 9am", t(2026, 12, 5, 9, 0), t(2026, 12, 5, 10, 0));
    }
    #[test]
    fn connector_words_stripped() {
        assert_eq!(p("Coffee on friday at 9am").title, "Coffee");
    }
    #[test]
    fn year_rollover() {
        allday("x jan 3", d(2027, 1, 3), d(2027, 1, 3));
    }
    #[test]
    fn huge_offsets_error_not_panic() {
        for x in ["x in 999999999 days", "x in 999999999 weeks", "x in 999999999 months"] {
            assert_eq!(parse(x, now()).unwrap_err(), "date out of range", "{x}");
        }
        // Durations are capped at 9 digits (~114k years), which stays inside chrono's range:
        // must not panic; the checked add guards any overflow.
        assert!(parse("x tomorrow 3pm for 99999999 hours", now()).is_ok());
        assert!(parse("x tomorrow 3pm for 999999999 hours", now()).is_ok());
    }
    #[test]
    fn bare_start_hour_in_range() {
        timed("Lunch 12-12:30", t(2026, 11, 28, 12, 0), t(2026, 11, 28, 12, 30));
        timed("Lunch 12-13:00", t(2026, 11, 28, 12, 0), t(2026, 11, 28, 13, 0));
        timed("Meet 13-14:30", t(2026, 11, 28, 13, 0), t(2026, 11, 28, 14, 30));
        timed("Meet 9-17:00", t(2026, 11, 29, 9, 0), t(2026, 11, 29, 17, 0));
        timed("Party sat 10-2am", t(2026, 11, 28, 22, 0), t(2026, 11, 29, 2, 0));
        timed("Party sat 10pm-2am", t(2026, 11, 28, 22, 0), t(2026, 11, 29, 2, 0));
        timed("Party sat 11-12am", t(2026, 11, 28, 23, 0), t(2026, 11, 29, 0, 0));
    }
    #[test]
    fn date_range_with_one_time_errors() {
        for x in ["Trip dec 20 - dec 27 9am", "Conference jan 12-14 9am"] {
            assert_eq!(parse(x, now()).unwrap_err(), "a date range with a time needs an end time", "{x}");
        }
        timed("Trip dec 20 - dec 27 9am-5pm", t(2026, 12, 20, 9, 0), t(2026, 12, 27, 17, 0));
    }
    #[test]
    fn year_after_day_range() {
        for x in ["Conference jan 12-14, 2028", "Conference jan 12-14 2028", "Conference jan 12 - jan 14, 2028"] {
            assert_eq!(allday(x, d(2028, 1, 12), d(2028, 1, 14)).title, "Conference", "{x}");
        }
        allday("Trip dec 28 - jan 3, 2027", d(2026, 12, 28), d(2027, 1, 3));
    }
    // ---- spans ----
    fn spans_of(input: &str) -> (Result<Draft, String>, Vec<Span>) {
        let n = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap().and_hms_opt(10, 0, 0).unwrap();
        parse_with_spans(input, n)
    }
    fn texts(input: &str) -> Vec<(SpanKind, &str)> {
        spans_of(input).1.iter().map(|s| (s.kind, &input[s.start..s.end])).collect()
    }
    fn joined(v: &[(SpanKind, &str)], k: SpanKind) -> String {
        v.iter().filter(|(x, _)| *x == k).flat_map(|(_, s)| s.chars()).filter(|c| *c != ' ').collect()
    }
    const SPAN_INPUTS: [&str; 7] = [
        "Coffee @ Blue Bottle tomorrow 9am with Sam",
        "Lunch @ Joe's #fam downtown fri noon",
        "Lunch with Sam fri noon @ Joe's #fam !15m",
        "Pay rent monthly 12/1 until 6/1/27 :: from checking",
        "Café 🎉 tomorrow 3pm",
        "  Gym 7am",
        "Lunch #hol",
    ];

    #[test]
    fn spans_by_kind() {
        let v = texts("Lunch with Sam fri noon @ Joe's #fam !15m");
        assert_eq!(joined(&v, SpanKind::Date), "frinoon");
        assert_eq!(joined(&v, SpanKind::Location), "@Joe's");
        assert!(v.contains(&(SpanKind::Calendar, "#fam")));
        assert!(v.contains(&(SpanKind::Alarm, "!15m")));
        assert!(!v.iter().any(|(_, s)| s.contains("Lunch")));
    }

    #[test]
    fn spans_repeat_and_notes() {
        let v = texts("Pay rent monthly 12/1 until 6/1/27 :: from checking");
        assert!(v.contains(&(SpanKind::Repeat, "monthly")));
        assert!(v.iter().any(|(k, s)| *k == SpanKind::Repeat && s.contains("until 6/1/27")));
        assert!(v.contains(&(SpanKind::Date, "12/1")));
        assert!(v.contains(&(SpanKind::Notes, ":: from checking")));
    }

    #[test]
    fn spans_non_ascii() {
        let input = "Café 🎉 tomorrow 3pm";
        let (_, sp) = spans_of(input);
        assert!(sp.iter().all(|s| input.is_char_boundary(s.start) && input.is_char_boundary(s.end)));
        assert_eq!(joined(&texts(input), SpanKind::Date), "tomorrow3pm");
    }

    #[test]
    fn spans_on_error() {
        let (r, _) = spans_of("Lunch #hol");
        assert_eq!(r.unwrap_err(), "no date or time found");
        assert!(texts("Lunch #hol").contains(&(SpanKind::Calendar, "#hol")));
    }

    #[test]
    fn spans_sorted_disjoint() {
        for i in SPAN_INPUTS {
            for w in spans_of(i).1.windows(2) {
                assert!(w[0].start <= w[1].start && w[0].end <= w[1].start, "{i}: {w:?}");
            }
        }
    }

    #[test]
    fn location_excludes_later_tokens() {
        let input = "Coffee @ Blue Bottle tomorrow 9am with Sam";
        let (r, sp) = spans_of(input);
        assert_eq!(r.unwrap().location.as_deref(), Some("Blue Bottle with Sam"));
        let v = texts(input);
        let d = joined(&v, SpanKind::Date);
        assert!(d.contains("tomorrow") && d.contains("9am"));
        let over = |a: &Span, b: &Span| a.start < b.end && b.start < a.end;
        for l in sp.iter().filter(|s| s.kind == SpanKind::Location) {
            assert!(!sp.iter().any(|d| d.kind == SpanKind::Date && over(l, d)));
        }
        let input = "Lunch @ Joe's #fam downtown fri noon";
        let (r, sp) = spans_of(input);
        let d = r.unwrap();
        assert_eq!((d.calendar_tag.as_deref(), d.location.as_deref()), (Some("fam"), Some("Joe's downtown")));
        let tag = sp.iter().find(|s| &input[s.start..s.end] == "#fam").unwrap();
        assert_eq!(tag.kind, SpanKind::Calendar);
        assert!(!sp.iter().any(|l| l.kind == SpanKind::Location && over(l, tag)));
    }

    #[test]
    fn leading_whitespace_offset() {
        assert!(texts("  Gym 7am").contains(&(SpanKind::Date, "7am")));
    }

    #[test]
    fn amount_takes_what_quick_add_takes() {
        for (text, want) in [
            ("15m", TimeDelta::minutes(15)),
            (" 2H ", TimeDelta::hours(2)),
            ("1 d", TimeDelta::days(1)),
            ("0m", TimeDelta::zero()),
        ] {
            assert_eq!(amount(text), Some(want), "{text:?}");
        }
        for text in ["", "15", "m", "-5m", "15mm", "1h 30m", "!15m", "9999999999d"] {
            assert_eq!(amount(text), None, "{text:?}");
        }
    }
}
