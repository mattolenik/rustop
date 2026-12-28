//! A virtual keyboard for the statusbar's headless sway (its seat has no input devices), so
//! tests can check keyboard focus and Escape: `keyboard HOLD_MS [ESC_AT_MS]` keeps a keyboard for
//! HOLD_MS and presses Escape at ESC_AT_MS. Run only with the headless WAYLAND_DISPLAY.
use std::io::Write;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};

const KEYMAP: &str = "xkb_keymap {\n xkb_keycodes { include \"evdev+aliases(qwerty)\" };\n xkb_types { include \"complete\" };\n xkb_compat { include \"complete\" };\n xkb_symbols { include \"pc+us+inet(evdev)\" };\n};\n";
const KEY_ESC: u32 = 1; // evdev

struct S;
impl Dispatch<WlRegistry, GlobalListContents> for S {
    fn event(_: &mut S, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {}
}
delegate_noop!(S: ignore WlSeat);
delegate_noop!(S: Manager);
delegate_noop!(S: Keyboard);

fn main() {
    let args: Vec<u64> = std::env::args().skip(1).map(|a| a.parse().expect("usage: keyboard HOLD_MS [ESC_AT_MS]")).collect();
    let (hold, esc_at) = (Duration::from_millis(args[0]), args.get(1).map(|&ms| Duration::from_millis(ms)));
    let conn = Connection::connect_to_env().expect("wayland");
    let (globals, mut queue) = registry_queue_init::<S>(&conn).expect("registry");
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).expect("seat");
    let manager: Manager = globals.bind(&qh, 1..=1, ()).expect("virtual keyboard manager");
    let kb = manager.create_virtual_keyboard(&seat, &qh, ());
    let path = std::env::temp_dir().join(format!("vkbd-{}.xkb", std::process::id()));
    let mut f = std::fs::File::create(&path).expect("keymap file");
    f.write_all(KEYMAP.as_bytes()).and_then(|()| f.write_all(&[0])).expect("keymap write");
    let f = std::fs::File::open(&path).expect("keymap open");
    kb.keymap(1, f.as_fd(), KEYMAP.len() as u32 + 1); // 1 = XKB_V1
    queue.roundtrip(&mut S).expect("roundtrip");
    let start = Instant::now();
    let ms = || start.elapsed().as_millis() as u32;
    if let Some(at) = esc_at {
        std::thread::sleep(at);
        kb.key(ms(), KEY_ESC, 1);
        kb.key(ms() + 1, KEY_ESC, 0);
        queue.roundtrip(&mut S).expect("roundtrip");
    }
    std::thread::sleep(hold.saturating_sub(start.elapsed()));
    let _ = std::fs::remove_file(path);
}
