//! Press and release one key on scripts/headless's sway through a virtual keyboard:
//! `key [CODE [WAIT_MS]]`, an evdev code (default 1, Escape), pressed WAIT_MS (default 300) after
//! the keyboard appears. A long wait lets a test act while a keyboard is plugged in, as on a real seat.
//! Like examples/click, run it only with that sway's WAYLAND_DISPLAY.
use smithay_client_toolkit::reexports::protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
use std::{io::Write, os::fd::AsFd, time::Duration};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_keyboard::KeyState, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};

const KEYMAP: &str = "xkb_keymap { xkb_keycodes { include \"evdev\" }; xkb_types { include \"complete\" }; \
                      xkb_compat { include \"complete\" }; xkb_symbols { include \"pc+us\" }; };\0";

struct S;
impl Dispatch<WlRegistry, GlobalListContents> for S {
    fn event(_: &mut S, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {}
}
delegate_noop!(S: ignore WlSeat);
delegate_noop!(S: Manager);
delegate_noop!(S: Keyboard);

fn main() {
    let arg = |i: usize, default: u64| std::env::args().nth(i).map_or(Some(default), |a| a.parse().ok()).expect("usage: key [CODE [WAIT_MS]]");
    let (code, wait) = (arg(1, 1) as u32, arg(2, 300));
    let conn = Connection::connect_to_env().expect("no WAYLAND_DISPLAY");
    let (globals, mut q) = registry_queue_init::<S>(&conn).expect("registry");
    let qh = q.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).expect("wl_seat");
    let mgr: Manager = globals.bind(&qh, 1..=1, ()).expect("zwp_virtual_keyboard_manager_v1");
    let kb = mgr.create_virtual_keyboard(&seat, &qh, ());
    let mut file = tempfile();
    file.write_all(KEYMAP.as_bytes()).expect("write keymap");
    kb.keymap(1, file.as_fd(), KEYMAP.len() as u32); // 1 = xkb_v1
    q.roundtrip(&mut S).expect("roundtrip");
    // The seat gains a keyboard now; give the bar time to bind its wl_keyboard.
    std::thread::sleep(Duration::from_millis(wait));
    kb.key(0, code, KeyState::Pressed.into());
    kb.key(0, code, KeyState::Released.into());
    q.roundtrip(&mut S).expect("roundtrip");
    std::thread::sleep(Duration::from_millis(100)); // let the bar read the events before the device goes
    kb.destroy();
    q.roundtrip(&mut S).expect("roundtrip");
}

/// An unlinked file in XDG_RUNTIME_DIR for the keymap.
fn tempfile() -> std::fs::File {
    let dir = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
    let path = format!("{dir}/key-keymap-{}", std::process::id());
    let f = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).expect("keymap file");
    std::fs::remove_file(&path).ok();
    f
}
