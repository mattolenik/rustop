use crate::forecast::{Forecast, Place};
use crate::outlook::Outlook;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const WATCHED: &str = "watched";
/// Daemon status strings the widget matches on (RESTORING is a prefix).
pub const NO_PLACE: &str = "no place set";
pub const RESTORING: &str = "restoring";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Request {
    Watch(String),
    Get(String),
    Refresh(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Response {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watched: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast: Option<Forecast>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outlook: Option<Outlook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok() -> Self {
        Self {
            ok: true,
            ..Default::default()
        }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            error: Some(msg.into()),
            ..Default::default()
        }
    }
    pub fn place(place: Place) -> Self {
        Self {
            place: Some(place),
            ..Self::ok()
        }
    }
    pub fn forecast(forecast: Forecast, watched: bool) -> Self {
        Self {
            forecast: Some(forecast),
            watched: Some(watched),
            ..Self::ok()
        }
    }
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub fn socket_path() -> PathBuf {
    env_dir("XDG_RUNTIME_DIR")
        .unwrap_or_else(|| "/tmp".into())
        .join("weatherd.sock")
}

pub fn state_file() -> PathBuf {
    let base = env_dir("XDG_STATE_HOME").unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
    });
    base.join("weather/location")
}

pub fn request(req: &Request) -> Result<Response, String> {
    request_at(&socket_path(), req)
}

pub fn request_at(path: &Path, req: &Request) -> Result<Response, String> {
    let stream =
        UnixStream::connect(path).map_err(|e| format!("connect {}: {e}", path.display()))?;
    let read_timeout = if matches!(req, Request::Get(_)) {
        5
    } else {
        45
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(read_timeout)))
        .map_err(|e| format!("set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| format!("set write timeout: {e}"))?;
    let mut line = serde_json::to_string(req).map_err(|e| format!("encode request: {e}"))?;
    line.push('\n');
    (&stream)
        .write_all(line.as_bytes())
        .map_err(|e| format!("send request: {e}"))?;
    let mut reply = String::new();
    BufReader::new(&stream)
        .read_line(&mut reply)
        .map_err(|e| format!("read reply: {e}"))?;
    if reply.is_empty() {
        return Err("weatherd closed the connection".into());
    }
    serde_json::from_str(&reply).map_err(|e| format!("parse reply: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    #[test]
    fn request_wire_format() {
        assert_eq!(
            serde_json::to_string(&Request::Watch("A, B, C".into())).unwrap(),
            r#"{"watch":"A, B, C"}"#
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"get":"watched"}"#).unwrap(),
            Request::Get(WATCHED.into())
        );
    }

    #[test]
    fn error_wire_format() {
        assert_eq!(
            serde_json::to_string(&Response::err("x")).unwrap(),
            r#"{"ok":false,"error":"x"}"#
        );
        assert_eq!(
            serde_json::to_string(&Response::ok()).unwrap(),
            r#"{"ok":true}"#
        );
    }

    #[test]
    fn request_round_trip_over_socket() {
        let dir = std::env::temp_dir().join(format!("weather-test-{}-proto", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("weatherd.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(s.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            s.write_all(b"{\"ok\":true}\n").unwrap();
            line
        });
        let r = request_at(&sock, &Request::Refresh(WATCHED.into())).unwrap();
        assert!(r.ok);
        assert_eq!(server.join().unwrap(), "{\"refresh\":\"watched\"}\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_errors_when_no_server() {
        assert!(
            request_at(
                Path::new("/nonexistent/weatherd.sock"),
                &Request::Get(WATCHED.into())
            )
            .is_err()
        );
    }
}
