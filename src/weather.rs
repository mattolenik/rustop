//! Weather item: a worker polls weatherd's socket; `label` turns the cached forecast into bar text.
use crate::model::{Update, Weather};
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

pub fn label(w: Option<&Weather>, now: i64) -> (String, Staleness) {
    let Some(w) = w else {
        return (NONE_LABEL.into(), Staleness::Gone);
    };
    match staleness(now - w.fetched) {
        Staleness::Gone => (NONE_LABEL.into(), Staleness::Gone),
        st => (format!("{} {}°", icon(w.code, w.is_day), w.temp_f), st),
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
        }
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
}
