use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::time::Duration;
use themed::daemon::Daemon;
use themed::{daemon, lock, proto};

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
    let daemon = Daemon::start(
        rustop_theme::state_file(),
        rustop_theme::user_dir(),
        sock.with_file_name("weatherd.sock"),
        Duration::from_secs(30),
    )
    .map_err(|e| format!("timer: {e}"))?;
    // Already logged. The apps keep the colours last written, and requests report the failure.
    let _ = daemon.ensure_valid();
    daemon::notify_ready();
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
