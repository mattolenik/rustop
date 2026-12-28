mod app;
mod handover;
mod kdialog;
mod notify;
mod request;
mod text;
mod zenity;

use std::io::Write;

fn main() {
    let name = std::env::args_os().nth(1).unwrap_or_default();
    std::process::exit(match name.to_str() {
        Some("request") => match request() {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "rustop-dialog: {e}");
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

/// One `Dialog` as JSON on stdin, its `Answer` as JSON on stdout.
fn request() -> Result<(), String> {
    let dialog = serde_json::from_reader(std::io::stdin().lock()).map_err(|e| format!("bad request: {e}"))?;
    let answer = app::run(dialog, app::Hooks::default())?;
    let json = serde_json::to_string(&answer).map_err(|e| e.to_string())?;
    let _ = writeln!(std::io::stdout().lock(), "{json}");
    Ok(())
}
