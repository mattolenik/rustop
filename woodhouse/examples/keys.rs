//! Keyboard and pointer input for the headless sway (`~/widgets/rustop/statusbar/scripts/headless`),
//! whose seat has no devices: a virtual keyboard (us layout) and a wlroots virtual pointer.
//! Run it only with that sway's WAYLAND_DISPLAY. One process runs a whole sequence, so a held
//! key stays held between steps (each device's state ends with its process):
//!   keys press alt tap Tab sleep 300 tap Tab release alt
//!   keys type "fire" tap Escape
//!   keys move X Y W H click sleep 500 (absolute, in a W x H layout; left click there)
//!   keys move X Y W H wheel 3          (three wheel notches down at the pointer)
//!   keys step 0 press alt tap Tab release alt    (no pause between commands: Alt is up
//!                                                 before the overlay maps)
use smithay_client_toolkit::reexports::protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as KbdManager, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Kbd,
};
use smithay_client_toolkit::reexports::protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as PtrManager, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Ptr,
};
use std::io::Write;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_keyboard::KeymapFormat, wl_pointer::ButtonState, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use xkbcommon::xkb;

struct S;
impl Dispatch<WlRegistry, GlobalListContents> for S {
    fn event(_: &mut S, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {}
}
delegate_noop!(S: ignore WlSeat);
delegate_noop!(S: KbdManager);
delegate_noop!(S: Kbd);
delegate_noop!(S: PtrManager);
delegate_noop!(S: Ptr);

const BTN_LEFT: u32 = 0x110;
/// Pause after each command, so clients see each step separately; `step MS` changes it.
const STEP: Duration = Duration::from_millis(30);

struct Keys {
    kbd: Kbd,
    keymap: xkb::Keymap,
    state: xkb::State,
    start: Instant,
}

impl Keys {
    fn time(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    /// The keycode producing `sym`, and whether it needs Shift.
    fn find(&self, sym: xkb::Keysym) -> Option<(xkb::Keycode, bool)> {
        let (lo, hi) = (self.keymap.min_keycode().raw(), self.keymap.max_keycode().raw());
        (0..2).find_map(|level| {
            (lo..=hi).map(xkb::Keycode::new).find(|&kc| self.keymap.key_get_syms_by_level(kc, 0, level).contains(&sym)).map(|kc| (kc, level == 1))
        })
    }

    fn send(&mut self, kc: xkb::Keycode, down: bool) {
        let dir = if down { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        self.kbd.key(self.time(), kc.raw() - 8, down as u32);
        self.state.update_key(kc, dir);
        let m = |c| self.state.serialize_mods(c);
        let (d, la, lo) = (m(xkb::STATE_MODS_DEPRESSED), m(xkb::STATE_MODS_LATCHED), m(xkb::STATE_MODS_LOCKED));
        self.kbd.modifiers(d, la, lo, self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE));
    }

    fn named(&mut self, name: &str, down: bool) {
        let name = match name.to_lowercase().as_str() {
            "alt" => "Alt_L",
            "shift" => "Shift_L",
            "ctrl" => "Control_L",
            "super" => "Super_L",
            _ => name,
        };
        let sym = xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE);
        let (kc, _) = self.find(sym).unwrap_or_else(|| panic!("no key {name}"));
        self.send(kc, down);
    }

    fn typ(&mut self, text: &str) {
        let shift = self.find(xkb::keysym_from_name("Shift_L", xkb::KEYSYM_NO_FLAGS)).expect("Shift_L").0;
        for c in text.chars() {
            let (kc, shifted) = self.find(xkb::utf32_to_keysym(c as u32)).unwrap_or_else(|| panic!("no key types {c:?}"));
            if shifted {
                self.send(shift, true);
            }
            self.send(kc, true);
            self.send(kc, false);
            if shifted {
                self.send(shift, false);
            }
        }
    }
}

fn flush(q: &mut EventQueue<S>, step: Duration) {
    q.roundtrip(&mut S).expect("roundtrip");
    std::thread::sleep(step);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let conn = Connection::connect_to_env().expect("no WAYLAND_DISPLAY");
    let (globals, mut q) = registry_queue_init::<S>(&conn).expect("registry");
    let qh = q.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).expect("wl_seat");
    let kmgr: KbdManager = globals.bind(&qh, 1..=1, ()).expect("zwp_virtual_keyboard_manager_v1");
    let pmgr: PtrManager = globals.bind(&qh, 1..=1, ()).expect("zwlr_virtual_pointer_manager_v1");

    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let keymap = xkb::Keymap::new_from_names(&ctx, "", "", "us", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS).expect("us keymap");
    let text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
    // SAFETY: memfd_create returns a new fd we own, or -1.
    let fd = unsafe { libc::memfd_create(c"keymap".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(fd >= 0, "memfd_create");
    // SAFETY: `fd` is valid and owned only here.
    let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    file.write_all(text.as_bytes()).and_then(|()| file.write_all(b"\0")).expect("write keymap");
    let kbd = kmgr.create_virtual_keyboard(&seat, &qh, ());
    kbd.keymap(KeymapFormat::XkbV1.into(), file.as_fd(), text.len() as u32 + 1);
    let state = xkb::State::new(&keymap);
    let mut keys = Keys { kbd, keymap, state, start: Instant::now() };
    let mut ptr: Option<Ptr> = None;
    q.roundtrip(&mut S).expect("roundtrip");
    // The seat gains a keyboard now; give clients time to bind it and read the keymap.
    std::thread::sleep(Duration::from_millis(300));

    let mut step = STEP;
    let mut it = args.iter();
    while let Some(cmd) = it.next() {
        let mut next = |what: &str| it.next().unwrap_or_else(|| panic!("{cmd}: missing {what}")).clone();
        match cmd.as_str() {
            "press" => keys.named(&next("key"), true),
            "release" => keys.named(&next("key"), false),
            "tap" => {
                let k = next("key");
                keys.named(&k, true);
                keys.named(&k, false);
            }
            "type" => keys.typ(&next("text")),
            "sleep" => std::thread::sleep(Duration::from_millis(next("ms").parse().expect("ms"))),
            "step" => step = Duration::from_millis(next("ms").parse().expect("ms")),
            "move" => {
                let n: Vec<u32> = (0..4).map(|_| next("X Y W H").parse().expect("number")).collect();
                let p = ptr.get_or_insert_with(|| {
                    let p = pmgr.create_virtual_pointer(Some(&seat), &qh, ());
                    q.roundtrip(&mut S).expect("roundtrip");
                    std::thread::sleep(Duration::from_millis(300)); // clients bind the new wl_pointer
                    p
                });
                p.motion_absolute(keys.time(), n[0], n[1], n[2], n[3]);
                p.frame();
            }
            "click" => {
                let p = ptr.as_ref().expect("click needs a move first");
                for state in [ButtonState::Pressed, ButtonState::Released] {
                    p.button(keys.time(), BTN_LEFT, state);
                    p.frame();
                }
            }
            "wheel" => {
                // Wheel notches at the pointer, down positive.
                let n: i32 = next("notches").parse().expect("number");
                let p = ptr.as_ref().expect("wheel needs a move first");
                p.axis_source(wayland_client::protocol::wl_pointer::AxisSource::Wheel);
                p.axis_discrete(keys.time(), wayland_client::protocol::wl_pointer::Axis::VerticalScroll, 15.0 * n as f64, n);
                p.frame();
            }
            other => panic!("unknown command {other}"),
        }
        flush(&mut q, step);
    }
}
