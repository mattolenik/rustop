//! The wire format and a blocking client: one JSON line each way per connection.

use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Get,
    Set(String),
    Choose {
        light: Option<String>,
        dark: Option<String>,
        mode: Option<String>,
        /// Whether other toolkits' apps follow the scheme.
        apps: Option<bool>,
    },
    List,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub dark: bool,
}

/// The choice and the scheme in effect.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub light_id: String,
    pub dark_id: String,
    pub mode: String,
    /// `None` unless the mode is auto.
    pub day: Option<bool>,
    pub id: String,
    pub name: String,
    pub dark: bool,
    /// Whether other toolkits' apps follow; `None` from a `themed` that cannot make them.
    pub apps: Option<bool>,
    /// What of that cannot run on this machine; empty when it is off.
    pub apps_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Current(State),
    Schemes(Vec<Info>),
    Error(String),
}

impl Request {
    pub(crate) fn to_value(&self) -> Value {
        match self {
            Self::Get => json!({"get": "current"}),
            Self::Set(id) => json!({"set": id}),
            Self::Choose {
                light,
                dark,
                mode,
                apps,
            } => {
                let keys = [("light", light), ("dark", dark), ("mode", mode)];
                let mut given: serde_json::Map<_, _> = keys
                    .into_iter()
                    .filter_map(|(k, v)| Some((k.to_owned(), v.clone()?.into())))
                    .collect();
                if let Some(apps) = apps {
                    given.insert("apps".into(), (*apps).into());
                }
                json!({"choose": given})
            }
            Self::List => json!({"list": "schemes"}),
        }
    }

    /// Exactly one known key with a value it accepts.
    pub(crate) fn parse(line: &str) -> Result<Self, String> {
        let value: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let mut keys = value.as_object().into_iter().flatten();
        let (Some((key, arg)), None) = (keys.next(), keys.next()) else {
            return Err("expected an object with one key".into());
        };
        if key == "choose" {
            return Self::parse_choose(arg);
        }
        match (key.as_str(), arg.as_str()) {
            ("get", Some("current")) => Ok(Self::Get),
            ("set", Some(id)) => Ok(Self::Set(id.into())),
            ("list", Some("schemes")) => Ok(Self::List),
            _ => Err("unknown request".into()),
        }
    }

    fn parse_choose(arg: &Value) -> Result<Self, String> {
        let keys = arg.as_object().ok_or("choose takes an object")?;
        let (mut light, mut dark, mut mode, mut apps) = (None, None, None, None);
        for (key, value) in keys {
            let slot = match key.as_str() {
                "light" => &mut light,
                "dark" => &mut dark,
                "mode" => &mut mode,
                "apps" => {
                    apps = Some(value.as_bool().ok_or("expected a boolean")?);
                    continue;
                }
                _ => return Err(format!("unknown key \"{key}\"")),
            };
            *slot = Some(value.as_str().ok_or("expected a string")?.to_owned());
        }
        Ok(Self::Choose {
            light,
            dark,
            mode,
            apps,
        })
    }
}

impl Info {
    fn to_value(&self) -> Value {
        json!({"id": self.id, "name": self.name, "dark": self.dark})
    }

    fn from_value(v: &Value) -> Option<Self> {
        Some(Self {
            id: v["id"].as_str()?.into(),
            name: v["name"].as_str()?.into(),
            dark: v["dark"].as_bool()?,
        })
    }
}

impl State {
    fn to_value(&self) -> Value {
        json!({
            "light_id": self.light_id,
            "dark_id": self.dark_id,
            "mode": self.mode,
            "day": self.day,
            "id": self.id,
            "name": self.name,
            "dark": self.dark,
            "apps": self.apps,
            "apps_notes": self.apps_notes,
        })
    }

    fn from_value(v: &Value) -> Option<Self> {
        let day = match &v["day"] {
            Value::Null => None,
            day => Some(day.as_bool()?),
        };
        Some(Self {
            light_id: v["light_id"].as_str()?.into(),
            dark_id: v["dark_id"].as_str()?.into(),
            mode: v["mode"].as_str()?.into(),
            day,
            id: v["id"].as_str()?.into(),
            name: v["name"].as_str()?.into(),
            dark: v["dark"].as_bool()?,
            apps: v["apps"].as_bool(),
            apps_notes: v["apps_notes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|note| Some(note.as_str()?.to_owned()))
                .collect(),
        })
    }
}

impl Reply {
    pub(crate) fn to_value(&self) -> Value {
        match self {
            Self::Current(state) => {
                let mut v = state.to_value();
                v["ok"] = true.into();
                v
            }
            Self::Schemes(all) => {
                json!({"ok": true, "schemes": all.iter().map(Info::to_value).collect::<Vec<_>>()})
            }
            Self::Error(error) => json!({"ok": false, "error": error}),
        }
    }

    pub(crate) fn from_value(v: &Value) -> Option<Self> {
        if !v["ok"].as_bool()? {
            return Some(Self::Error(v["error"].as_str()?.into()));
        }
        match v.get("schemes") {
            Some(all) => all
                .as_array()?
                .iter()
                .map(Info::from_value)
                .collect::<Option<_>>()
                .map(Self::Schemes),
            None => State::from_value(v).map(Self::Current),
        }
    }

    /// `InvalidData` means that `themed` answered with something else, as an older one does;
    /// no failure to reach it has that kind.
    fn parse(line: &str) -> io::Result<Self> {
        if line.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        serde_json::from_str(line)
            .ok()
            .and_then(|v| Self::from_value(&v))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad reply: {line:?}"))
            })
    }
}

/// `$XDG_RUNTIME_DIR/themed.sock`, or `/tmp/themed.sock` when unset or empty.
pub fn socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
        .join("themed.sock")
}

pub fn request(req: &Request) -> io::Result<Reply> {
    request_at(&socket_path(), req)
}

pub fn request_at(path: &Path, req: &Request) -> io::Result<Reply> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    (&stream).write_all(format!("{}\n", req.to_value()).as_bytes())?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    Reply::parse(&line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info() -> Info {
        Info {
            id: "twilight".into(),
            name: "Twilight".into(),
            dark: true,
        }
    }

    fn state(day: Option<bool>) -> State {
        State {
            light_id: "solarized-light".into(),
            dark_id: "twilight".into(),
            mode: "auto".into(),
            day,
            id: "twilight".into(),
            name: "Twilight".into(),
            dark: true,
            apps: Some(false),
            apps_notes: Vec::new(),
        }
    }

    fn state_wire(day: Value) -> Value {
        json!({"ok": true, "light_id": "solarized-light", "dark_id": "twilight", "mode": "auto",
               "day": day, "id": "twilight", "name": "Twilight", "dark": true,
               "apps": false, "apps_notes": []})
    }

    #[test]
    fn choose_with_apps_round_trips() {
        for apps in [true, false] {
            let req = Request::Choose {
                light: None,
                dark: None,
                mode: None,
                apps: Some(apps),
            };
            let wire = format!(r#"{{"choose":{{"apps":{apps}}}}}"#);
            assert_eq!(req.to_value().to_string(), wire);
            assert_eq!(Request::parse(&wire), Ok(req));
        }
    }

    #[test]
    fn choose_apps_must_be_a_boolean() {
        for bad in [r#""yes""#, "null", "1"] {
            let wire = format!(r#"{{"choose":{{"apps":{bad}}}}}"#);
            assert!(Request::parse(&wire).is_err(), "{wire}");
        }
    }

    #[test]
    fn a_state_without_apps_keys_reads_as_none_and_empty() {
        let line = r#"{"dark":true,"dark_id":"twilight","day":null,"id":"twilight","light_id":"solarized-light","mode":"auto","name":"Twilight","ok":true}"#;
        let want = State {
            apps: None,
            ..state(None)
        };
        assert_eq!(Reply::parse(line).unwrap(), Reply::Current(want));
    }

    #[test]
    fn a_state_round_trips_with_notes() {
        let reply = Reply::Current(State {
            apps: Some(true),
            apps_notes: vec!["not a sway session".into(), "GTK: x".into()],
            ..state(None)
        });
        let wire = reply.to_value();
        assert_eq!(wire["apps"], json!(true));
        assert_eq!(wire["apps_notes"], json!(["not a sway session", "GTK: x"]));
        assert_eq!(Reply::from_value(&wire), Some(reply));
    }

    #[test]
    fn request_wire_format() {
        for (req, wire) in [
            (Request::Get, r#"{"get":"current"}"#),
            (Request::Set("twilight".into()), r#"{"set":"twilight"}"#),
            (Request::List, r#"{"list":"schemes"}"#),
            (
                Request::Choose {
                    light: Some("a".into()),
                    dark: Some("b".into()),
                    mode: Some("auto".into()),
                    apps: None,
                },
                r#"{"choose":{"dark":"b","light":"a","mode":"auto"}}"#,
            ),
            (
                Request::Choose {
                    light: None,
                    dark: None,
                    mode: None,
                    apps: None,
                },
                r#"{"choose":{}}"#,
            ),
        ] {
            assert_eq!(req.to_value().to_string(), wire);
            assert_eq!(Request::parse(wire), Ok(req));
        }
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"get":"x"}"#,
            r#"{"set":1}"#,
            r#"{"list":"all"}"#,
            r#"{"get":"current","x":1}"#,
            r#"{"choose":"light"}"#,
            r#"{"choose":{"hue":"a"}}"#,
            r#"{"choose":{"mode":1}}"#,
            r#"{"choose":{"light":null}}"#,
            r#"{"choose":{},"x":1}"#,
        ] {
            assert!(Request::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reply_wire_format() {
        for (reply, wire) in [
            (Reply::Current(state(None)), state_wire(Value::Null)),
            (Reply::Current(state(Some(false))), state_wire(false.into())),
            (
                Reply::Schemes(vec![info()]),
                json!({"ok": true, "schemes": [{"id": "twilight", "name": "Twilight", "dark": true}]}),
            ),
            (
                Reply::Error("nope".into()),
                json!({"ok": false, "error": "nope"}),
            ),
        ] {
            assert_eq!(reply.to_value(), wire);
            assert_eq!(Reply::from_value(&wire), Some(reply));
        }
        assert_eq!(Reply::from_value(&json!({"ok": true})), None);
    }

    #[test]
    fn an_unreadable_reply_is_invalid_data() {
        let kind = |line| Reply::parse(line).unwrap_err().kind();
        // What `themed` answered before there were picks and a mode.
        let old = r#"{"dark":true,"id":"twilight","name":"Twilight","ok":true}"#;
        for line in [old, "not json", "\n"] {
            assert_eq!(kind(line), io::ErrorKind::InvalidData, "{line:?}");
        }
        // Closed without an answer, so not a reply at all.
        assert_eq!(kind(""), io::ErrorKind::UnexpectedEof);
    }
}
