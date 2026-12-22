//! BlueFerry's JSON replies, reduced to what the panel shows. No egui and no subprocesses.
//! Decoding is as forgiving as BlueFerry's own clients: a missing field is empty or false.

use chrono::{DateTime, Local, NaiveDateTime};
use serde_json::Value;

/// The `Messages1` generation these shapes belong to (`MESSAGES_API_VERSION` in BlueFerry).
const API_VERSION: i64 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub body: String,
    pub timestamp: String,
    pub outgoing: bool,
    pub read: bool,
    /// Who wrote an incoming group message; empty otherwise.
    pub sender: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    pub key: String,
    pub name: String,
    pub is_group: bool,
    pub can_reply: bool,
    pub last_ts: String,
    pub messages: Vec<Message>,
}

impl Thread {
    pub fn unread(&self) -> bool {
        self.messages.iter().any(|m| !m.outgoing && !m.read)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub state: String,
    pub detail: String,
    pub battery: Option<u64>,
    pub storage: String,
    pub api_version: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}

fn b(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or(false)
}

/// The string a `busctl --json=short call` printed for a method that returns one string.
pub fn reply_string(stdout: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(stdout).map_err(|e| format!("bad busctl reply: {e}"))?;
    v["data"][0].as_str().map(str::to_owned).ok_or_else(|| "bad busctl reply: no string".to_owned())
}

pub fn parse_threads(json: &str) -> Result<Vec<Thread>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad conversation list: {e}"))?;
    let items = v.as_array().ok_or("bad conversation list: not a list")?;
    Ok(items.iter().filter(|t| t.is_object()).map(thread).collect())
}

fn thread(t: &Value) -> Thread {
    let is_group = b(t, "is_group");
    let messages = t["messages"].as_array().map(Vec::as_slice).unwrap_or_default();
    Thread {
        key: s(t, "key"),
        name: t["name"].as_str().unwrap_or("Unknown").to_owned(),
        is_group,
        // shortcut: a group reply needs the roster token and a confirmation step
        // (SendToThreadChecked), so groups are read-only; add that flow if replying to groups matters.
        can_reply: b(t, "reply_ready") && !is_group && t["recipients"].as_array().is_some_and(|r| r.len() == 1),
        last_ts: s(t, "last_ts"),
        messages: messages
            .iter()
            .filter(|m| m.is_object())
            .map(|m| Message {
                body: s(m, "body"),
                timestamp: s(m, "timestamp"),
                outgoing: b(m, "outgoing"),
                read: b(m, "read"),
                sender: s(m, "sender"),
            })
            .collect(),
    }
}

pub fn parse_status(json: &str) -> Result<Status, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("bad status: {e}"))?;
    if !v.is_object() {
        return Err("bad status: not an object".into());
    }
    Ok(Status {
        state: s(&v, "connectivity_state"),
        detail: s(&v, "connectivity_detail"),
        battery: v["phone_battery_level"].as_u64(),
        storage: s(&v, "storage_state"),
        api_version: v["api_version"].as_i64().unwrap_or(0),
    })
}

/// The one line under the title.
pub fn status_line(st: &Status) -> (String, Tone) {
    if st.api_version != API_VERSION {
        return ("This BlueFerry backend is a version the panel doesn't know".into(), Tone::Bad);
    }
    if st.state != "ready" {
        let text = if st.detail.is_empty() { &st.state } else { &st.detail };
        return (text.clone(), Tone::Warn);
    }
    if st.storage == "locked" {
        return ("Connected · history waits for the keyring".into(), Tone::Warn);
    }
    match st.battery {
        Some(pct) => (format!("Connected · {pct} %"), Tone::Good),
        None => ("Connected".into(), Tone::Good),
    }
}

/// busctl's stderr for a failed call, as a line worth showing.
pub fn call_error(stderr: &str) -> String {
    let msg = stderr.trim();
    let msg = msg.strip_prefix("Call failed: ").unwrap_or(msg);
    // dbus-broker and dbus-daemon, with no owner and no way to start one.
    if msg.contains("not activatable") || msg.contains("was not provided by any .service files") {
        "BlueFerry isn't running".into()
    } else {
        msg.to_owned()
    }
}

/// A `gdbus monitor` line that means the conversations or the status may have changed:
/// the two signals, or the daemon appearing or leaving.
pub fn wants_refresh(line: &str) -> bool {
    ["Events1.HistoryChanged", "Events1.StatusChanged", "The name "].iter().any(|k| line.contains(k))
}

/// A wire timestamp as local wall time. Without an offset it is the iPhone's own wall
/// time, which BlueFerry too reads in this computer's zone.
fn local(ts: &str) -> Option<NaiveDateTime> {
    if let Ok(t) = DateTime::parse_from_rfc3339(ts) {
        return Some(t.with_timezone(&Local).naive_local());
    }
    NaiveDateTime::parse_from_str(ts, "%Y-%m-%dT%H:%M:%S%.f").ok()
}

/// `12:02` today, else `Dec 20`, with the year when it isn't this one; `clock` adds the
/// time to the other days. Empty for a timestamp that doesn't parse.
pub fn when(ts: &str, clock: bool) -> String {
    local(ts).map(|t| when_at(t, Local::now().naive_local(), clock)).unwrap_or_default()
}

fn when_at(t: NaiveDateTime, now: NaiveDateTime, clock: bool) -> String {
    use chrono::Datelike;
    let fmt = match (t.date() == now.date(), t.year() == now.year(), clock) {
        (true, _, _) => "%H:%M",
        (false, true, false) => "%b %-d",
        (false, true, true) => "%b %-d %H:%M",
        (false, false, false) => "%b %-d %Y",
        (false, false, true) => "%b %-d %Y %H:%M",
    };
    t.format(fmt).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made by BlueFerry's own `build_threads` from sample events (see README).
    const THREADS: &str = include_str!("testdata/threads.json");

    #[test]
    fn threads_from_blueferrys_own_projection() {
        let t = parse_threads(THREADS).unwrap();
        assert_eq!(t.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Alex Rivera", "6262", "Crew"]);

        let alex = &t[0];
        assert_eq!(alex.key, "address:phone:15551111111");
        assert!(alex.can_reply && alex.unread() && !alex.is_group);
        assert_eq!(alex.last_ts, "2026-12-21T12:02:30+00:00");
        let bodies: Vec<_> = alex.messages.iter().map(|m| (m.outgoing, m.body.as_str())).collect();
        assert_eq!(
            bodies,
            [(false, "Are we still on for lunch?"), (true, "Yes, 12:30 at the usual place"), (false, "Great, see you there")]
        );

        assert!(!t[1].unread(), "every message read");
        let crew = &t[2];
        assert!(crew.is_group && !crew.can_reply, "groups are read-only");
        assert_eq!(crew.messages[0].sender, "Sam");
        assert_eq!(crew.messages[1].sender, "", "outgoing has no sender");
    }

    #[test]
    fn threads_tolerate_missing_and_odd_fields() {
        let t = parse_threads(r#"[{"key":"k","reply_ready":true,"recipients":["a","b"]}, 7, {"messages":[3,{"body":"x"}]}]"#).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].name, "Unknown");
        assert!(!t[0].can_reply, "two recipients are not a one-to-one reply");
        assert_eq!(t[1].messages.len(), 1);
        assert!(parse_threads("{}").is_err());
        assert!(parse_threads("not json").is_err());
    }

    fn status(state: &str, storage: &str, battery: Option<u64>) -> Status {
        Status { state: state.into(), detail: String::new(), battery, storage: storage.into(), api_version: 2 }
    }

    #[test]
    fn status_from_json() {
        let st = parse_status(
            r#"{"api_version":2,"connectivity_state":"ready","connectivity_detail":"d","phone_battery_level":87,"storage_state":"ready"}"#,
        )
        .unwrap();
        assert_eq!(st, Status { detail: "d".into(), ..status("ready", "ready", Some(87)) });
        assert_eq!(parse_status(r#"{"phone_battery_level":null}"#).unwrap().battery, None);
        assert!(parse_status("[]").is_err());
    }

    #[test]
    fn status_lines() {
        assert_eq!(status_line(&status("ready", "ready", Some(87))), ("Connected · 87 %".into(), Tone::Good));
        assert_eq!(status_line(&status("ready", "ready", None)), ("Connected".into(), Tone::Good));
        assert_eq!(status_line(&status("ready", "locked", Some(87))).1, Tone::Warn);
        assert_eq!(status_line(&status("reconnecting", "ready", None)), ("reconnecting".into(), Tone::Warn));
        let detailed = Status { detail: "Reopening Bluetooth message profiles".into(), ..status("reconnecting", "ready", None) };
        assert_eq!(status_line(&detailed).0, "Reopening Bluetooth message profiles");
        let old = Status { api_version: 1, ..status("ready", "ready", None) };
        assert_eq!(status_line(&old).1, Tone::Bad);
    }

    #[test]
    fn busctl_replies_and_errors() {
        assert_eq!(reply_string(r#"{"type":"s","data":["[1,\"a\"]"]}"#).unwrap(), r#"[1,"a"]"#);
        assert!(reply_string(r#"{"type":"u","data":[3]}"#).is_err());
        assert!(reply_string("").is_err());
        assert_eq!(call_error("Call failed: The name is not activatable\n"), "BlueFerry isn't running");
        assert_eq!(
            call_error("Call failed: The name io.weirdware.BlueFerry was not provided by any .service files"),
            "BlueFerry isn't running"
        );
        assert_eq!(call_error("Call failed: thread has no unambiguous reply destination\n"), "thread has no unambiguous reply destination");
    }

    #[test]
    fn monitor_lines() {
        assert!(wants_refresh("/io/weirdware/BlueFerry: io.weirdware.BlueFerry.Events1.HistoryChanged ({'revision': <1>},)"));
        assert!(wants_refresh("/io/weirdware/BlueFerry: io.weirdware.BlueFerry.Events1.StatusChanged ()"));
        assert!(wants_refresh("The name io.weirdware.BlueFerry is owned by :1.42"));
        assert!(wants_refresh("The name io.weirdware.BlueFerry does not have an owner"));
        assert!(!wants_refresh("/io/weirdware/BlueFerry: io.weirdware.BlueFerry.Events1.NowPlayingChanged ()"));
        assert!(!wants_refresh("Monitoring signals on object /io/weirdware/BlueFerry owned by io.weirdware.BlueFerry"));
    }

    #[test]
    fn times() {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").unwrap();
        let now = at("2026-12-21T20:00:00");
        assert_eq!(when_at(at("2026-12-21T09:05:00"), now, false), "09:05");
        assert_eq!(when_at(at("2026-12-21T09:05:00"), now, true), "09:05");
        assert_eq!(when_at(at("2026-12-03T09:05:00"), now, false), "Dec 3");
        assert_eq!(when_at(at("2026-12-03T09:05:00"), now, true), "Dec 3 09:05");
        assert_eq!(when_at(at("2025-12-21T09:05:00"), now, false), "Dec 21 2025");
        assert_eq!(when_at(at("2025-12-21T09:05:00"), now, true), "Dec 21 2025 09:05");
    }

    #[test]
    fn timestamps_with_and_without_an_offset() {
        assert_eq!(local("2026-12-21T12:02:30").unwrap().to_string(), "2026-12-21 12:02:30");
        assert_eq!(local("2026-12-21T12:02:30.250").unwrap().to_string(), "2026-12-21 12:02:30.250");
        let utc = DateTime::parse_from_rfc3339("2026-12-21T12:02:30+00:00").unwrap();
        assert_eq!(local("2026-12-21T12:02:30+00:00"), Some(utc.with_timezone(&Local).naive_local()));
        assert_eq!(local(""), None);
        assert_eq!(when("garbage", true), "");
    }
}
