mod tools;

use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use themed::daemon::Daemon;
use themed::desktop::Desktop;
use themed::export::Export;
use themed::export::files::Paths;
use themed::{daemon, lock, proto};

fn run_quietly(args: &[&str]) -> io::Result<()> {
    let status = Command::new(args[0])
        .args(&args[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(status.to_string()))
    }
}

fn run() -> Result<(), String> {
    let sock = proto::socket_path();
    let lock_path = sock.with_file_name("themed.lock");
    let _lock = match lock::acquire(&lock_path).map_err(|e| format!("lock: {e}"))? {
        Some(f) => f,
        None => return Ok(()),
    };
    match std::fs::remove_file(&sock) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(format!("remove socket: {e}")),
        _ => {}
    }
    let listener =
        UnixListener::bind(&sock).map_err(|e| format!("bind {}: {e}", sock.display()))?;
    // File permissions are the only access control.
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod {}: {e}", sock.display()))?;
    let saved = rustop_theme::state_file();
    let export = Paths::from_env(&saved).map(|paths| {
        Arc::new(Export {
            paths,
            tools: Box::new(tools::Installed),
        })
    });
    let daemon = Daemon::start(
        saved,
        rustop_theme::user_dir(),
        sock.with_file_name("weatherd.sock"),
        Duration::from_secs(30),
        export.clone(),
    )
    .map_err(|e| format!("timer: {e}"))?;
    // Already logged. The apps keep the colours last written, and requests report the failure.
    let _ = daemon.ensure_valid();
    daemon::notify_ready();
    daemon.drive(Desktop::start(None, Box::new(run_quietly), export));
    eprintln!("themed: listening on {}", sock.display());
    daemon::serve(listener, daemon);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("themed: {e}");
        std::process::exit(1);
    }
}
