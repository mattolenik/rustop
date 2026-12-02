//! Weather item: a worker polls weatherd's socket; `label` turns the cached forecast into bar text.
use crate::model::{Outlook, Update, Weather};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const NONE_LABEL: &str = "\u{f0590} --";

/// Same rule as weatherd's `proto::socket_path`.
fn socket_path() -> PathBuf {
    let dir = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/tmp".into());
    Path::new(&dir).join("weatherd.sock")
}

pub fn parse_reply(line: &str) -> Option<Weather> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v["ok"] != true {
        return None;
    }
    let f = &v["forecast"];
    let c = &f["current"];
    Some(Weather {
        temp_f: c["temp"].as_f64()?.round() as i32,
        code: u8::try_from(c["code"].as_u64()?).ok()?,
        is_day: c["is_day"].as_bool()?,
        fetched: f["fetched"].as_i64()?,
        outlook: parse_outlook(&v["outlook"]),
    })
}

/// Anything malformed is None so the temperature still shows.
fn parse_outlook(o: &serde_json::Value) -> Option<Outlook> {
    Some(Outlook {
        ongoing: match o["kind"].as_str()? {
            "for" => true,
            "in" => false,
            _ => return None,
        },
        status: o["status"].as_str()?.into(),
        at: o["at"].as_i64()?,
    })
}

pub fn fetch(sock: &Path) -> Option<Weather> {
    let mut s = UnixStream::connect(sock).ok()?;
    let t = Some(Duration::from_secs(2));
    s.set_read_timeout(t).ok()?;
    s.set_write_timeout(t).ok()?;
    s.write_all(b"{\"get\":\"watched\"}\n").ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    parse_reply(&line)
}

pub fn spawn_worker(tx: Sender<Update>) {
    std::thread::spawn(move || {
        let sock = socket_path();
        let mut last = None;
        loop {
            let w = fetch(&sock);
            if w != last {
                last = w.clone();
                if tx.send(Update::Weather(w)).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// Icon table copied from the weather repo's src/wmo.rs `describe` (glyph only).
pub fn icon(code: u8, is_day: bool) -> char {
    let pick = |day: u32, night: u32| char::from_u32(if is_day { day } else { night }).unwrap();
    let g = |c: u32| char::from_u32(c).unwrap();
    match code {
        0 => pick(0xF0599, 0xF0594),
        1 | 2 => pick(0xF0595, 0xF0F31),
        45 | 48 => g(0xF0591),
        51..=57 | 61 | 63 | 66 | 80 | 81 => g(0xF0597),
        65 | 67 | 82 => g(0xF0596),
        71..=77 | 85 | 86 => g(0xF0598),
        95..=99 => g(0xF067E),
        _ => g(0xF0590), // overcast and unknown
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Staleness {
    Fresh,
    Old,
    Gone,
}

/// Own copy of the weather repo's `view::staleness`; a negative age counts as fresh.
pub fn staleness(age: i64) -> Staleness {
    match age {
        a if a < 3600 => Staleness::Fresh,
        a if a < 21600 => Staleness::Old,
        _ => Staleness::Gone,
    }
}

/// Rounds to 5 minutes (at least 5 for any positive span); 12 h or more is "12+ hours".
pub fn duration_text(secs: i64) -> String {
    let m = ((secs + 150) / 300 * 5).max(5);
    if m >= 720 {
        return "12+ hours".into();
    }
    match (m / 60, m % 60) {
        (0, _) => format!("{m} min"),
        (1, 0) => "1 hour".into(),
        (h, 0) => format!("{h} hours"),
        (h, mm) => format!("{h} h {mm} min"),
    }
}

pub fn label(w: Option<&Weather>, now: i64) -> (String, Staleness) {
    let Some(w) = w else {
        return (NONE_LABEL.into(), Staleness::Gone);
    };
    match staleness(now - w.fetched) {
        Staleness::Gone => (NONE_LABEL.into(), Staleness::Gone),
        st => {
            let mut text = format!("{} {}°", icon(w.code, w.is_day), w.temp_f);
            if let Some(o) = w.outlook.as_ref().filter(|o| o.at > now) {
                let dir = if o.ongoing { "for" } else { "in" };
                text += &format!(" {} {dir} {}", o.status, duration_text(o.at - now));
            }
            (text, st)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w() -> Weather {
        Weather {
            temp_f: 41,
            code: 3,
            is_day: false,
            fetched: 100,
            outlook: None,
        }
    }

    fn outlook(ongoing: bool, at: i64) -> Option<Outlook> {
        Some(Outlook {
            ongoing,
            status: "light rain".into(),
            at,
        })
    }

    #[test]
    fn parses_ok_reply() {
        assert_eq!(
            parse_reply(
                r#"{"ok":true,"watched":true,"forecast":{"fetched":100,"current":{"temp":40.6,"code":3,"is_day":false}}}"#
            ),
            Some(w())
        );
    }
    #[test]
    fn error_reply_is_none() {
        assert_eq!(parse_reply(r#"{"ok":false,"error":"no place set"}"#), None);
        assert_eq!(parse_reply("junk"), None);
    }
    #[test]
    fn weather_none_when_no_socket() {
        assert_eq!(fetch(Path::new("/nonexistent.sock")), None);
    }
    #[test]
    fn label_staleness() {
        let w = w();
        assert_eq!(
            label(Some(&w), 100),
            ("\u{f0590} 41°".into(), Staleness::Fresh)
        );
        assert_eq!(label(Some(&w), 100 + 3599).1, Staleness::Fresh);
        assert_eq!(
            label(Some(&w), 100 + 3600),
            ("\u{f0590} 41°".into(), Staleness::Old)
        );
        assert_eq!(
            label(Some(&w), 100 + 21600),
            ("\u{f0590} --".into(), Staleness::Gone)
        );
        assert_eq!(label(None, 0), ("\u{f0590} --".into(), Staleness::Gone));
        assert_eq!(label(Some(&w), 0).1, Staleness::Fresh); // clock skew
    }
    #[test]
    fn parses_outlook() {
        let r = |o: &str| {
            parse_reply(&format!(
                r#"{{"ok":true,"forecast":{{"fetched":100,"current":{{"temp":40.6,"code":3,"is_day":false}}}},"outlook":{o}}}"#
            ))
        };
        let ok = r(r#"{"kind":"for","status":"light rain","at":2000}"#).unwrap();
        assert_eq!(ok.outlook, outlook(true, 2000));
        let ok = r(r#"{"kind":"in","status":"light rain","at":2000}"#).unwrap();
        assert_eq!(ok.outlook, outlook(false, 2000));
        for bad in [r#"{"kind":"soon","status":"x","at":1}"#, r#"{"kind":"in","at":1}"#, r#"{"kind":"in","status":"x"}"#, "5"] {
            assert_eq!(r(bad).unwrap().outlook, None, "{bad}");
        }
    }
    #[test]
    fn parses_reply_without_outlook() {
        let got = parse_reply(
            r#"{"ok":true,"forecast":{"fetched":100,"current":{"temp":40.6,"code":3,"is_day":false}}}"#,
        )
        .unwrap();
        assert_eq!(got.outlook, None);
        assert_eq!(got.temp_f, 41);
    }
    #[test]
    fn duration_text_rounds() {
        assert_eq!(duration_text(120), "5 min");
        assert_eq!(duration_text(45 * 60), "45 min");
        assert_eq!(duration_text(3600), "1 hour");
        assert_eq!(duration_text(3 * 3600 + 60), "3 hours");
        assert_eq!(duration_text(90 * 60), "1 h 30 min");
        assert_eq!(duration_text(12 * 3600), "12+ hours");
        assert_eq!(duration_text(1), "5 min");
        assert_eq!(duration_text(12 * 3600 - 60), "12+ hours");
        assert_eq!(duration_text(149), "5 min");
        assert_eq!(duration_text(3600 + 5 * 60), "1 h 5 min");
    }
    #[test]
    fn label_with_outlook() {
        let mut w = w();
        w.outlook = outlook(true, 100 + 45 * 60);
        assert_eq!(label(Some(&w), 100).0, "\u{f0590} 41° light rain for 45 min");
        w.outlook = outlook(false, 100 + 90 * 60);
        assert_eq!(label(Some(&w), 100).0, "\u{f0590} 41° light rain in 1 h 30 min");
        assert_eq!(label(Some(&w), 100 + 90 * 60).0, "\u{f0590} 41°");
        assert_eq!(label(Some(&w), 100 + 21600).0, "\u{f0590} --");
    }
}
