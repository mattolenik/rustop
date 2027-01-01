//! Test driver for the off-screen sway (never the live one): a virtual pointer and keyboard run a script of ops.
//! ops: `m X Y` move | `l X Y N` move there in N steps 20 ms apart | `d` left down | `u` left up
//!      | `b CODE` button down | `B CODE` button up (evdev: 273 right, 275 side or Back, 276 extra or Forward)
//!      | `M BITS` modifiers depressed (wlroots does not derive them from a virtual keyboard's keys; ctrl 4, shift 1)
//!      | `k CODE` key down | `K CODE` key up | `s MS` sleep
//! A button or key still held when the script ends is let go as this program exits: a drag is one run, with its
//! screenshots taken from a second shell while this one sleeps.
use std::{io::Write, os::fd::AsFd, time::Duration};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer::ButtonState, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as KbMgr, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Kb};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as PMgr, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as P};

const KEYMAP: &str = "xkb_keymap { xkb_keycodes { include \"evdev\" }; xkb_types { include \"complete\" }; \
                      xkb_compat { include \"complete\" }; xkb_symbols { include \"pc+us\" }; };\0";
struct S;
impl Dispatch<WlRegistry, GlobalListContents> for S {
    fn event(_: &mut S, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {}
}
delegate_noop!(S: ignore WlSeat);
delegate_noop!(S: PMgr);
delegate_noop!(S: P);
delegate_noop!(S: KbMgr);
delegate_noop!(S: Kb);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let conn = Connection::connect_to_env().expect("no WAYLAND_DISPLAY");
    let (globals, mut q) = registry_queue_init::<S>(&conn).expect("registry");
    let qh = q.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).expect("wl_seat");
    let p = globals.bind::<PMgr, _, _>(&qh, 1..=1, ()).expect("virtual pointer").create_virtual_pointer(Some(&seat), &qh, ());
    let kb = globals.bind::<KbMgr, _, _>(&qh, 1..=1, ()).expect("virtual keyboard").create_virtual_keyboard(&seat, &qh, ());
    let dir = std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR");
    let path = format!("{dir}/drive-keymap-{}", std::process::id());
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).expect("keymap file");
    std::fs::remove_file(&path).ok();
    f.write_all(KEYMAP.as_bytes()).unwrap();
    kb.keymap(1, f.as_fd(), KEYMAP.len() as u32);
    q.roundtrip(&mut S).unwrap();
    std::thread::sleep(Duration::from_millis(400)); // clients bind their wl_pointer and wl_keyboard
    let (mut x, mut y) = (0i64, 0i64);
    let mut i = 0;
    let n = |i: usize| -> i64 { args[i].parse().expect("number") };
    while i < args.len() {
        match args[i].as_str() {
            "m" => { (x, y) = (n(i + 1), n(i + 2)); p.motion_absolute(0, x as u32, y as u32, 5120, 1440); p.frame(); i += 2 }
            "l" => {
                let (tx, ty, steps) = (n(i + 1), n(i + 2), n(i + 3));
                for s in 1..=steps {
                    p.motion_absolute(0, (x + (tx - x) * s / steps) as u32, (y + (ty - y) * s / steps) as u32, 5120, 1440);
                    p.frame();
                    conn.flush().unwrap();
                    std::thread::sleep(Duration::from_millis(20));
                }
                (x, y) = (tx, ty);
                i += 3
            }
            "d" => { p.button(0, 0x110, ButtonState::Pressed); p.frame() }
            "u" => { p.button(0, 0x110, ButtonState::Released); p.frame() }
            "b" => { p.button(0, n(i + 1) as u32, ButtonState::Pressed); p.frame(); i += 1 }
            "B" => { p.button(0, n(i + 1) as u32, ButtonState::Released); p.frame(); i += 1 }
            "k" => { kb.key(0, n(i + 1) as u32, 1); i += 1 }
            "K" => { kb.key(0, n(i + 1) as u32, 0); i += 1 }
            "M" => { kb.modifiers(n(i + 1) as u32, 0, 0, 0); i += 1 }
            "s" => { conn.flush().unwrap(); std::thread::sleep(Duration::from_millis(n(i + 1) as u64)); i += 1 }
            o => panic!("unknown op {o}"),
        }
        conn.flush().unwrap();
        i += 1;
    }
    q.roundtrip(&mut S).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    p.destroy();
    kb.destroy();
    q.roundtrip(&mut S).unwrap();
}
