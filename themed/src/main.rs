mod tools;

use rustop_common::sway_settings::{self, Values, accent_commands, border_commands};
use rustop_common::windows;
use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use themed::daemon::Daemon;
use themed::desktop::Desktop;
use themed::export::Export;
use themed::export::files::Paths;
use themed::proto::{Reply, Request};
use themed::{daemon, proto};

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

/// Makes the `themed` that is running put its choice into effect once more. At a login that is how
/// it learns that the session is up: systemd starts it before sway has told systemd so.
fn publish_again() -> Result<(), String> {
    let nothing_new = Request::Choose {
        light: None,
        dark: None,
        mode: None,
        apps: None,
    };
    match proto::request(&nothing_new) {
        Ok(Reply::Error(e)) => Err(format!("ask the running one: {e}")),
        Ok(_) => Ok(()),
        Err(e) => Err(format!("ask the running one: {e}")),
    }
}

/// Puts the saved window settings (system-settings' Windows page) and the windows' one border
/// into the sway this `themed` was started from; sway's config has nothing of them. A sway
/// session starts `themed` at every login, as the daemon or, when systemd has that running, as
/// the second one that only asks it to publish again: either way this runs. Outside a sway
/// session (systemd starts the daemon before there is one), it does nothing.
fn set_up_windows() {
    let Some(socket) = std::env::var_os("SWAYSOCK").map(PathBuf::from) else {
        return;
    };
    let t = rustop_common::cur();
    let config = config_of(&socket);
    let mut cmds = windows::start_commands(windows::load(&windows::file()));
    cmds.extend(border_commands(&t, &config));
    cmds.extend(sway_settings::load(&sway_settings::file()).or(Values::defaults()).with_theme(&t).commands(None));
    send(&socket, &cmds);
}

/// The scheme changed: gives every sway that is running the colours that come from it.
fn recolour() {
    let t = rustop_common::cur();
    let colours = sway_settings::load(&sway_settings::file()).of_theme(&t).commands(None);
    // The daemon is older than the session, so its own environment does not name the socket.
    for entry in std::fs::read_dir(rustop_common::runtime_dir()).into_iter().flatten().flatten() {
        let socket = entry.path();
        // One left behind by a sway that crashed refuses.
        if entry.file_name().to_string_lossy().starts_with("sway-ipc.") && UnixStream::connect(&socket).is_ok() {
            let mut cmds = accent_commands(&t, &config_of(&socket));
            cmds.extend_from_slice(&colours);
            send(&socket, &cmds);
        }
    }
}

/// The text of the config of the sway at `socket`: the borders' colours are set with four colours of it.
fn config_of(socket: &Path) -> String {
    rustop_common::run(&["swaymsg", "-s", &socket.to_string_lossy(), "-p", "-t", "get_config"], Duration::from_secs(2)).unwrap_or_default()
}

fn send(socket: &Path, cmds: &[String]) {
    if let Err(e) = rustop_common::sway::run_now(socket, cmds, Duration::from_secs(2)) {
        eprintln!("themed: window settings: {e}");
    }
}

/// Serves until killed; if a `themed` is running already, only asks that one to publish again.
fn run() -> Result<(), String> {
    set_up_windows();
    let sock = proto::socket_path();
    let lock_path = sock.with_file_name("themed.lock");
    let _lock = match rustop_common::lock::acquire(&lock_path).map_err(|e| format!("lock: {e}"))? {
        Some(f) => f,
        None => return publish_again(),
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
    let saved = rustop_common::state_file();
    let export = Paths::from_env(&saved).map(|paths| {
        Arc::new(Export {
            paths,
            tools: Box::new(tools::Installed),
        })
    });
    let daemon = Daemon::start(
        saved,
        rustop_common::scheme_dirs().into(),
        sock.with_file_name("weatherd.sock"),
        Duration::from_secs(30),
        export.clone(),
    )
    .map_err(|e| format!("timer: {e}"))?;
    // The daemon writes the scheme in effect at every change, which this hears of as the apps do.
    rustop_common::watch(recolour);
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
