mod dbus;
mod image;
mod store;
mod text;
mod ui;
mod wl;

use smithay_client_toolkit::reexports::calloop::ping::make_ping;
use std::process::ExitCode;
use std::sync::mpsc;

fn main() -> ExitCode {
    let Some(_lock) = rustop_common::single_instance("notifications") else {
        return ExitCode::SUCCESS; // already running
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
