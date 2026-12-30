//! Click on scripts/headless's sway through a virtual pointer: `click X [Y [left|right|middle]]`,
//! or `click drag X1 X2 [Y [Y2]]` (left press at X1, ten moves 20 ms apart to X2 (and Y2), release), in output
//! pixels, or `click wheel X Y LINES` (turn the wheel there, one step per line, down when positive).
//! `CLICK_HOLD_MS=N` keeps the button down N ms after a drag's last move.
//! The headless seat has no input devices, so this is how tests reach the bar.
//! Run it only with that sway's WAYLAND_DISPLAY (`scripts/headless click` does).
use smithay_client_toolkit::reexports::protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Manager,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Pointer,
};
use std::time::Duration;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer::{Axis, AxisSource, ButtonState}, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
/// scripts/headless's single output.
const OUTPUT: (u32, u32) = (5120, 1440);

struct S;
impl Dispatch<WlRegistry, GlobalListContents> for S {
    fn event(_: &mut S, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<S>) {}
}
delegate_noop!(S: ignore WlSeat);
delegate_noop!(S: Manager);
delegate_noop!(S: Pointer);

fn main() {
    const USAGE: &str = "usage: click X [Y [left|right|middle]] | click drag X1 X2 [Y [Y2]] | click wheel X Y LINES";
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let drag = args.first().is_some_and(|a| a == "drag");
    let wheel = args.first().is_some_and(|a| a == "wheel");
    if drag || wheel {
        args.remove(0);
    }
    let num = |i: usize, default: Option<u32>| args.get(i).map_or(default, |a| a.parse().ok()).expect(USAGE);
    let (x, to, y) = if drag { (num(0, None), Some(num(1, None)), num(2, Some(20))) } else { (num(0, None), None, num(1, Some(20))) };
    let y2 = if drag { num(3, Some(y)) } else { y };
    let lines: i32 = if wheel { args.get(2).and_then(|a| a.parse().ok()).expect(USAGE) } else { 0 };
    let button = match args.get(2).filter(|_| !drag && !wheel).map_or("left", String::as_str) {
        "left" => BTN_LEFT,
        "right" => BTN_RIGHT,
        "middle" => BTN_MIDDLE,
        _ => panic!("{USAGE}"),
    };
    let conn = Connection::connect_to_env().expect("no WAYLAND_DISPLAY");
    let (globals, mut q) = registry_queue_init::<S>(&conn).expect("registry");
    let qh = q.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).expect("wl_seat");
    let mgr: Manager = globals.bind(&qh, 1..=1, ()).expect("zwlr_virtual_pointer_manager_v1");
    let p = mgr.create_virtual_pointer(Some(&seat), &qh, ());
    q.roundtrip(&mut S).expect("roundtrip");
    // The seat gains a pointer now; give the bar time to bind its wl_pointer.
    std::thread::sleep(Duration::from_millis(300));
    p.motion_absolute(0, x, y, OUTPUT.0, OUTPUT.1);
    p.frame();
    if wheel {
        for _ in 0..lines.abs() {
            p.axis_source(AxisSource::Wheel);
            p.axis_discrete(0, Axis::VerticalScroll, 15.0 * f64::from(lines.signum()), lines.signum());
            p.frame();
            conn.flush().expect("flush");
            std::thread::sleep(Duration::from_millis(20));
        }
        q.roundtrip(&mut S).expect("roundtrip");
        std::thread::sleep(Duration::from_millis(100)); // as after a click, below
        return;
    }
    p.button(0, button, ButtonState::Pressed);
    p.frame();
    if let Some(to) = to {
        for i in 1..=10 {
            conn.flush().expect("flush");
            std::thread::sleep(Duration::from_millis(20));
            let at = |a: u32, b: u32| (a as i64 + (b as i64 - a as i64) * i / 10) as u32;
            p.motion_absolute(0, at(x, to), at(y, y2), OUTPUT.0, OUTPUT.1);
            p.frame();
        }
        conn.flush().expect("flush");
        let hold = std::env::var("CLICK_HOLD_MS").ok().and_then(|ms| ms.parse().ok()).unwrap_or(0);
        std::thread::sleep(Duration::from_millis(20 + hold));
    }
    p.button(0, button, ButtonState::Released);
    p.frame();
    q.roundtrip(&mut S).expect("roundtrip");
    std::thread::sleep(Duration::from_millis(100)); // let the bar read the events before the device goes
    p.destroy();
    q.roundtrip(&mut S).expect("roundtrip");
}
