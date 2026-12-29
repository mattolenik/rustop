mod app;
mod handover;
mod kdialog;
mod notify;
mod request;
mod text;
mod zenity;

use request::Dialog;
use std::io::{Read, Write};

fn main() {
    let name = std::env::args_os().nth(1).unwrap_or_default();
    std::process::exit(match name.to_str() {
        Some("request") => match request() {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "rustop-dialog: {}", e.replace('\n', " "));
                1
            }
        },
        Some("zenity") => zenity::main(zenity::Dialect::Zenity, &arguments()),
        Some("qarma") => zenity::main(zenity::Dialect::Qarma, &arguments()),
        Some("kdialog") => kdialog::main(&arguments()),
        // Only for the program itself.
        Some("kdialog-progress") => kdialog::progress_helper(&arguments()),
        Some(name @ "portal") => {
            let _ = writeln!(std::io::stderr(), "rustop-dialog: {name}: not built yet");
            2
        }
        _ => {
            let _ = writeln!(std::io::stderr(), "usage: rustop-dialog zenity|qarma|kdialog|portal|request [arguments]");
            2
        }
    });
}

/// What follows the front-end's name.
fn arguments() -> Vec<std::ffi::OsString> {
    std::env::args_os().skip(2).collect()
}

/// The most a request can be, in bytes.
const REQUEST: u64 = 16 << 20;

fn read_request(input: impl Read) -> Result<Dialog, String> {
    let mut json = Vec::new();
    input.take(REQUEST + 1).read_to_end(&mut json).map_err(|e| format!("bad request: {e}"))?;
    if json.len() as u64 > REQUEST {
        return Err("bad request: larger than 16 MiB".into());
    }
    serde_json::from_slice(&json).map_err(|e| format!("bad request: {e}"))
}

/// One `Dialog` as JSON on stdin, its `Answer` as JSON on stdout.
fn request() -> Result<(), String> {
    let dialog = read_request(std::io::stdin().lock())?;
    let answer = app::run(dialog, app::Hooks::default())?;
    let json = serde_json::to_string(&answer).map_err(|e| e.to_string())?;
    let _ = writeln!(std::io::stdout().lock(), "{json}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_requests_are_refused() {
        assert!(read_request(&b""[..]).is_err());
        assert!(read_request(&b"{\"title\": 3}"[..]).is_err());
        assert!(read_request(std::io::repeat(b' ').take(17 << 20)).unwrap_err().contains("16 MiB"));
        assert!(read_request(&br#"{"title":"x"}"#[..]).is_ok());
    }
}
