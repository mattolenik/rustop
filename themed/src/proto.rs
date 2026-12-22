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
    List,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub dark: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Current(Info),
    Schemes(Vec<Info>),
    Error(String),
}

impl Request {
    pub(crate) fn to_value(&self) -> Value {
        match self {
            Self::Get => json!({"get": "current"}),
            Self::Set(id) => json!({"set": id}),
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
        match (key.as_str(), arg.as_str()) {
            ("get", Some("current")) => Ok(Self::Get),
            ("set", Some(id)) => Ok(Self::Set(id.into())),
            ("list", Some("schemes")) => Ok(Self::List),
            _ => Err("unknown request".into()),
        }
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

impl Reply {
    pub(crate) fn to_value(&self) -> Value {
        match self {
            Self::Current(info) => {
                let mut v = info.to_value();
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
            None => Info::from_value(v).map(Self::Current),
        }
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
    serde_json::from_str(&line)
        .ok()
        .and_then(|v| Reply::from_value(&v))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("bad reply: {line:?}")))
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

    #[test]
    fn request_wire_format() {
        for (req, wire) in [
            (Request::Get, r#"{"get":"current"}"#),
            (Request::Set("twilight".into()), r#"{"set":"twilight"}"#),
            (Request::List, r#"{"list":"schemes"}"#),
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
        ] {
            assert!(Request::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reply_wire_format() {
        for (reply, wire) in [
            (
                Reply::Current(info()),
                json!({"ok": true, "id": "twilight", "name": "Twilight", "dark": true}),
            ),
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
}
