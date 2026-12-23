//! Sunrise and sunset, from weatherd or the clock, and the timer that waits for the next one.

use serde_json::Value;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const DAY_SECS: i64 = 86400;

/// Sunrise and sunset of one day, in unix seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Day {
    pub rise: i64,
    pub set: i64,
}

/// The watched place's today and tomorrow; `None` when the reply has no usable sun times.
pub fn from_weatherd(reply: &str, now: i64) -> Option<(Day, Day)> {
    let reply: Value = serde_json::from_str(reply).ok()?;
    let forecast = &reply["forecast"];
    let offset = i64::from(i32::try_from(forecast["utc_offset_seconds"].as_i64()?).ok()?);
    let daily = forecast["daily"].as_array()?;
    let day = |v: &Value| {
        let at = |key: &str| Some(local_secs(v[key].as_str()?)? - offset);
        let day = Day {
            rise: at("sunrise")?,
            set: at("sunset")?,
        };
        (day.rise < day.set).then_some(day)
    };
    // By date: a forecast fetched yesterday has today further along.
    let today = daily.iter().position(|v| {
        let midnight = v["date"]
            .as_str()
            .and_then(|d| local_secs(&format!("{d}T00:00")));
        midnight.is_some_and(|m| (m..m + DAY_SECS).contains(&(now + offset)))
    })?;
    let (today, tomorrow) = (day(&daily[today])?, day(daily.get(today + 1)?)?);
    // `next_change` relies on this to return a later time.
    (tomorrow.rise > now).then_some((today, tomorrow))
}

/// Today and tomorrow from the last reply in which weatherd spoke for its current place, which
/// `kept` holds; `reply` is empty when it did not answer. No place set, or a place without usable
/// sun times, leaves nothing to keep: an earlier place's sun does not count.
pub fn newest(kept: &mut Option<String>, reply: &str, now: i64) -> Option<(Day, Day)> {
    let value: Value = serde_json::from_str(reply).unwrap_or_default();
    if value["ok"] == true || value["error"] == "no place set" {
        *kept = from_weatherd(reply, now).map(|_| reply.to_owned());
    }
    from_weatherd(kept.as_deref()?, now)
}

/// `2026-12-22T07:54` as seconds since 1970-01-01T00:00 in the same zone.
fn local_secs(s: &str) -> Option<i64> {
    let (date, time) = s.split_once('T')?;
    let numbers = |s: &str, sep| -> Option<Vec<i64>> {
        s.split(sep)
            .map(|n| n.parse::<u16>().ok().map(i64::from))
            .collect()
    };
    let (&[y, m, d], &[hour, min]) = (&numbers(date, '-')?[..], &numbers(time, ':')?[..]) else {
        return None;
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hour > 23 || min > 59 {
        return None;
    }
    // Years counted from March, so that a leap day is the last day of its year.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some(days * DAY_SECS + (hour * 60 + min) * 60)
}

/// 07:00 and 19:00 machine-local, today and tomorrow.
// shortcut: one offset for both days, so 07:00 is an hour off on the morning of a DST change;
// pass tomorrow's offset if that matters.
pub fn by_clock(now: i64, utc_offset_secs: i32) -> (Day, Day) {
    let offset = i64::from(utc_offset_secs);
    let midnight = (now + offset).div_euclid(DAY_SECS) * DAY_SECS - offset;
    let day = |midnight| Day {
        rise: midnight + 7 * 3600,
        set: midnight + 19 * 3600,
    };
    (day(midnight), day(midnight + DAY_SECS))
}

pub fn is_day(now: i64, today: Day) -> bool {
    (today.rise..today.set).contains(&now)
}

/// The first sunrise or sunset after `now`.
pub fn next_change(now: i64, today: Day, tomorrow: Day) -> i64 {
    [today.rise, today.set]
        .into_iter()
        .find(|t| *t > now)
        .unwrap_or(tomorrow.rise)
}

/// The retries at start-up, while weatherd is often still fetching.
pub struct Retries {
    every: Duration,
    left: u32,
    /// When to ask again.
    pub at: Option<Instant>,
}

impl Retries {
    pub fn new(every: Duration) -> Self {
        Self {
            every,
            left: 5,
            at: None,
        }
    }

    /// Weatherd was asked, and gave usable sun times or not.
    pub fn asked(&mut self, usable: bool, now: Instant) {
        if usable {
            self.stop();
        }
        self.at = (self.left > 0).then(|| now + self.every);
        self.left = self.left.saturating_sub(1);
    }

    /// For good.
    pub fn stop(&mut self) {
        self.left = 0;
        self.at = None;
    }
}

/// Weatherd's reply about the watched place, or an error once `timeout` has passed.
pub fn ask(sock: &Path, timeout: Duration) -> io::Result<String> {
    let (tx, rx) = mpsc::channel();
    let sock = sock.to_owned();
    // On its own thread, because socket timeouts bound neither the connect nor the whole reply.
    std::thread::spawn(move || tx.send(exchange(&sock, timeout)));
    rx.recv_timeout(timeout)
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

fn exchange(sock: &Path, timeout: Duration) -> io::Result<String> {
    let stream = UnixStream::connect(sock)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    (&stream).write_all(b"{\"get\":\"watched\"}\n")?;
    let mut line = String::new();
    // A reply is about 40 KB.
    BufReader::new(&stream).take(1 << 20).read_line(&mut line)?;
    Ok(line)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Woke {
    Fired,
    ClockChanged,
}

/// One wake-up at a wall-clock time, right across a suspend and a change of the clock.
pub struct Timer(OwnedFd);

impl Timer {
    pub fn new() -> io::Result<Timer> {
        // SAFETY: no pointers; a non-negative result is a new descriptor that nothing else owns.
        let fd = unsafe { libc::timerfd_create(libc::CLOCK_REALTIME, libc::TFD_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Timer(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// Fires at `at`, in unix seconds, or at once when that has passed. Fails with `ECANCELED`
    /// when the clock was set since the last call; the timer is armed even so.
    pub fn arm(&self, at: i64) -> io::Result<()> {
        self.set(at, libc::TFD_TIMER_ABSTIME | libc::TFD_TIMER_CANCEL_ON_SET)
    }

    pub fn disarm(&self) -> io::Result<()> {
        self.set(0, 0)
    }

    fn set(&self, at: i64, flags: libc::c_int) -> io::Result<()> {
        // SAFETY: `itimerspec` is plain data, valid when zeroed.
        let mut spec: libc::itimerspec = unsafe { std::mem::zeroed() };
        spec.it_value.tv_sec = at;
        // SAFETY: the descriptor is open and `spec` outlives the call; the old value is not asked for.
        let rc = unsafe {
            libc::timerfd_settime(self.0.as_raw_fd(), flags, &spec, std::ptr::null_mut())
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Blocks until the timer fires or the clock is set; for ever while it is disarmed.
    pub fn wait(&self) -> Woke {
        let mut count = [0u8; 8];
        loop {
            // SAFETY: the descriptor is open and `count` has the eight bytes a timerfd writes.
            let n = unsafe { libc::read(self.0.as_raw_fd(), count.as_mut_ptr().cast(), 8) };
            if n == 8 {
                return Woke::Fired;
            }
            let e = io::Error::last_os_error();
            match e.raw_os_error() {
                Some(libc::ECANCELED) => return Woke::ClockChanged,
                Some(libc::EINTR) => {}
                // Not possible on an open timerfd; returning would make the caller spin.
                _ => panic!("read timerfd: {e}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::io::Write;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    // `date -d 2026-12-22T07:54-08:00 +%s`, and so on.
    const RISE_22: i64 = 1_797_954_840;
    const SET_22: i64 = 1_797_985_200;
    const RISE_23: i64 = 1_798_041_300;
    const SET_23: i64 = 1_798_071_660;
    const RISE_24: i64 = 1_798_127_700;
    const SET_24: i64 = 1_798_158_060;

    const DAY_22: Day = Day {
        rise: RISE_22,
        set: SET_22,
    };
    const DAY_23: Day = Day {
        rise: RISE_23,
        set: SET_23,
    };
    const DAY_24: Day = Day {
        rise: RISE_24,
        set: SET_24,
    };

    fn day(date: &str, rise: &str, set: &str) -> Value {
        json!({"date": date, "code": 51, "hi": 39.5, "lo": 32.1, "precip_prob": 23,
               "precip_sum": 0.004, "sunrise": rise, "sunset": set, "wind_max": 10.4,
               "gust_max": 28.0, "uv_max": 1.55})
    }

    fn reply(offset: i64, daily: &[Value]) -> String {
        json!({"ok": true, "watched": true, "forecast": {
            "fetched": 1_797_900_000, "utc_offset_seconds": offset, "hourly": [], "daily": daily,
        }})
        .to_string()
    }

    fn week() -> Vec<Value> {
        vec![
            day("2026-12-21", "2026-12-21T07:54", "2026-12-21T16:20"),
            day("2026-12-22", "2026-12-22T07:54", "2026-12-22T16:20"),
            day("2026-12-23", "2026-12-23T07:55", "2026-12-23T16:21"),
            day("2026-12-24", "2026-12-24T07:55", "2026-12-24T16:21"),
        ]
    }

    #[test]
    fn reads_today_and_tomorrow() {
        let got = from_weatherd(&reply(-28800, &week()), RISE_22 + 60);
        assert_eq!(got, Some((DAY_22, DAY_23)));
    }

    #[test]
    fn day_and_night_and_next() {
        for (now, day, next) in [
            (RISE_22 - 60, false, RISE_22),
            (RISE_22, true, SET_22),
            (SET_22 - 1, true, SET_22),
            (SET_22, false, RISE_23),
            (SET_22 + 60, false, RISE_23),
        ] {
            assert_eq!(is_day(now, DAY_22), day, "{now}");
            assert_eq!(next_change(now, DAY_22, DAY_23), next, "{now}");
        }
    }

    #[test]
    fn picks_today_by_date_not_by_index() {
        let text = reply(-28800, &week());
        let midnight = RISE_23 - (7 * 60 + 55) * 60;
        assert_eq!(from_weatherd(&text, midnight - 1), Some((DAY_22, DAY_23)));
        assert_eq!(from_weatherd(&text, midnight), Some((DAY_23, DAY_24)));
        // The last entry has no tomorrow.
        assert_eq!(from_weatherd(&text, RISE_24), None);
        assert_eq!(from_weatherd(&text, SET_24 + 86400), None);
    }

    #[test]
    fn far_time_zone() {
        // 2026-12-22 at UTC+13 begins at 11:00 UTC on the 21st.
        let text = reply(
            46800,
            &[
                day("2026-12-22", "2026-12-22T05:55", "2026-12-22T20:40"),
                day("2026-12-23", "2026-12-23T05:55", "2026-12-23T20:41"),
            ],
        );
        let (rise, set) = (1_797_872_100, 1_797_925_200);
        let (today, tomorrow) = from_weatherd(&text, rise + 60).unwrap();
        assert_eq!(today, Day { rise, set });
        assert!(is_day(rise + 60, today));
        assert!(!is_day(set, today));
        assert_eq!(next_change(set, today, tomorrow), rise + 86400);
    }

    #[test]
    fn unusable_replies_are_none() {
        let with = |rise: &str, set: &str| {
            let mut daily = week();
            daily[1] = day("2026-12-22", rise, set);
            reply(-28800, &daily)
        };
        let mut wrong_tomorrow = week();
        wrong_tomorrow[2] = day("2026-12-23", "2026-12-21T07:55", "2026-12-23T16:21");
        for text in [
            r#"{"ok":false,"error":"no place set"}"#.into(),
            r#"{"ok":false,"error":"restoring \"Portland, Oregon, US\""}"#.into(),
            with("", "2026-12-22T16:20"),
            with("2026-12-22T07:54", ""),
            with("2026-12-22T16:20", "2026-12-22T07:54"),
            with("2026-12-22T7h54", "2026-12-22T16:20"),
            with("2026-13-22T07:54", "2026-12-22T16:20"),
            reply(-28800, &week()[1..2]),
            reply(i64::MAX, &week()),
            reply(-28800, &wrong_tomorrow),
            reply(-28800, &[]),
            String::new(),
            "not JSON".into(),
            "[]".into(),
        ] {
            assert_eq!(from_weatherd(&text, RISE_22 + 60), None, "{text}");
        }
    }

    #[test]
    fn clock_fallback() {
        for offset in [-28800, 3600] {
            // 2026-12-22T00:00Z, moved to local midnight.
            let midnight = 1_797_897_600 - i64::from(offset);
            let at = |h: i64, m: i64| midnight + (h * 60 + m) * 60;
            for (now, day, next) in [
                (at(0, 0), false, at(7, 0)),
                (at(6, 59), false, at(7, 0)),
                (at(7, 0), true, at(19, 0)),
                (at(18, 59), true, at(19, 0)),
                (at(19, 0), false, at(31, 0)),
                (at(23, 59), false, at(31, 0)),
                (at(24, 0), false, at(31, 0)),
            ] {
                let (today, tomorrow) = by_clock(now, offset);
                assert_eq!(is_day(now, today), day, "{now} {offset}");
                assert_eq!(next_change(now, today, tomorrow), next, "{now} {offset}");
            }
        }
    }

    #[test]
    fn late_wake_is_recomputed() {
        let text = reply(-28800, &week());
        let look = |now| {
            let (today, tomorrow) = from_weatherd(&text, now).unwrap();
            (is_day(now, today), next_change(now, today, tomorrow))
        };
        // Armed for sunset, woken four hours after it; then after a night asleep as well.
        assert_eq!(look(SET_22 - 60), (true, SET_22));
        assert_eq!(look(SET_22 + 4 * 3600), (false, RISE_23));
        assert_eq!(look(RISE_23 + 4 * 3600), (true, SET_23));
    }

    const NO_PLACE: &str = r#"{"ok":false,"error":"no place set"}"#;

    #[test]
    fn a_kept_reply_from_yesterday_still_serves() {
        let mut kept = None;
        let text = reply(-28800, &week());
        assert_eq!(
            newest(&mut kept, &text, RISE_22 + 60),
            Some((DAY_22, DAY_23))
        );
        // A failed ask is an empty reply.
        for away in [
            "",
            "garbage",
            "[]",
            r#"{"ok":false,"error":"restoring \"Portland\""}"#,
        ] {
            let got = newest(&mut kept, away, RISE_23 + 60);
            assert_eq!(got, Some((DAY_23, DAY_24)), "{away}");
            assert_eq!(next_change(RISE_23 + 60, DAY_23, DAY_24), SET_23);
        }
        // A newer usable reply replaces it.
        let mut later = week();
        later[2] = day("2026-12-23", "2026-12-23T07:55", "2026-12-23T16:22");
        let text = reply(-28800, &later);
        newest(&mut kept, &text, RISE_23 + 60);
        let (today, _) = newest(&mut kept, "", RISE_23 + 60).unwrap();
        assert_eq!(today.set, SET_23 + 60);
    }

    #[test]
    fn a_kept_reply_can_run_out() {
        let mut kept = None;
        newest(&mut kept, &reply(-28800, &week()), RISE_22 + 60);
        assert_eq!(newest(&mut kept, "", SET_24 + DAY_SECS), None);
    }

    #[test]
    fn no_place_set_forgets_the_kept_reply() {
        let mut kept = None;
        newest(&mut kept, &reply(-28800, &week()), RISE_22 + 60);
        assert_eq!(newest(&mut kept, NO_PLACE, RISE_22 + 60), None);
        assert_eq!(newest(&mut kept, "", RISE_22 + 60), None);
    }

    #[test]
    fn unusable_sun_times_forget_the_kept_reply() {
        let with = |rise: &str, set: &str| {
            let mut daily = week();
            daily[1] = day("2026-12-22", rise, set);
            reply(-28800, &daily)
        };
        for text in [
            with("", ""),
            with("2026-12-22T16:20", "2026-12-22T07:54"),
            with("2026-12-22T07:54", "2026-12-22T07:54"),
            reply(-28800, &week()[1..2]),
            reply(-28800, &[]),
        ] {
            let mut kept = None;
            newest(&mut kept, &reply(-28800, &week()), RISE_22 + 60);
            assert_eq!(newest(&mut kept, &text, RISE_22 + 60), None, "{text}");
            assert_eq!(newest(&mut kept, "", RISE_22 + 60), None, "{text}");
        }
    }

    #[test]
    fn retries_five_times_then_stops() {
        let start = Instant::now();
        let every = Duration::from_secs(30);
        let mut retries = Retries::new(every);
        assert_eq!(retries.at, None);
        for i in 0..5 {
            let now = start + every * i;
            retries.asked(false, now);
            assert_eq!(retries.at, Some(now + every));
        }
        retries.asked(false, start);
        assert_eq!(retries.at, None);

        let mut retries = Retries::new(every);
        retries.asked(false, start);
        retries.asked(true, start);
        assert_eq!(retries.at, None);
        retries.asked(false, start);
        assert_eq!(retries.at, None);
    }

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("tsun-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ask_returns_the_line() {
        let dir = Temp::new("line");
        let sock = dir.0.join("w");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            stream.write_all(b"{\"ok\":true}\n").unwrap();
            line
        });
        let got = ask(&sock, Duration::from_secs(2)).unwrap();
        assert_eq!(got.trim_end(), r#"{"ok":true}"#);
        assert_eq!(server.join().unwrap(), "{\"get\":\"watched\"}\n");
    }

    #[test]
    fn ask_fails_at_once_without_a_socket() {
        let dir = Temp::new("none");
        let start = Instant::now();
        assert!(ask(&dir.0.join("w"), Duration::from_secs(2)).is_err());
        assert!(start.elapsed() < Duration::from_millis(500));
    }

    /// One that never answers, and one that keeps every read short of the timeout.
    #[test]
    fn ask_gives_up_after_the_timeout() {
        let dir = Temp::new("slow");
        let sock = dir.0.join("w");
        let listener = UnixListener::bind(&sock).unwrap();
        std::thread::spawn(move || {
            let _silent = listener.accept().unwrap();
            let (mut slow, _) = listener.accept().unwrap();
            while slow.write_all(b" ").is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        for _ in 0..2 {
            let start = Instant::now();
            assert!(ask(&sock, Duration::from_millis(200)).is_err());
            let took = start.elapsed();
            assert!(took >= Duration::from_millis(190), "{took:?}");
            assert!(took < Duration::from_secs(1), "{took:?}");
        }
    }

    #[test]
    fn timer_fires_when_armed_and_not_when_disarmed() {
        let timer = std::sync::Arc::new(Timer::new().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        let waiting = timer.clone();
        std::thread::spawn(move || while tx.send(waiting.wait()).is_ok() {});
        let now = || {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            now.as_secs() as i64
        };

        let at = now() + 1;
        timer.arm(at).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)), Ok(Woke::Fired));
        assert!(now() >= at);

        timer.arm(now() + 1).unwrap();
        timer.disarm().unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(1300)).is_err());

        timer.arm(now() - 3600).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Ok(Woke::Fired));
    }
}
