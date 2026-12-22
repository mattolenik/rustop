mod dbus;
mod image;
mod lock;
mod store;
mod text;
mod theme;
mod ui;
mod wl;

use smithay_client_toolkit::reexports::calloop::ping::make_ping;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;

fn main() -> ExitCode {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let _lock = match lock::acquire(&dir.join("notifications.lock")) {
        Ok(Some(l)) => l,
        Ok(None) => return ExitCode::SUCCESS, // already running
        Err(e) => return fail(format!("lock: {e}")),
    };
    let (ping, wake) = match make_ping() {
        Ok(p) => p,
        Err(e) => return fail(format!("ping: {e}")),
    };
    let (out, signals) = mpsc::channel();
    let ctx = dbus::Ctx { store: Default::default(), wake: ping, out };
    // Fails while mako (or anything else) owns the name; sway's restart loop tries again.
    let _conn = match dbus::serve(ctx.clone(), signals) {
        Ok(c) => c,
        Err(e) => return fail(format!("D-Bus: {e}")),
    };
    match wl::run(ctx, wake) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

fn fail(msg: String) -> ExitCode {
    eprintln!("notifications: {msg}");
    ExitCode::FAILURE
}
