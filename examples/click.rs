//! Left click on scripts/headless's sway through a virtual pointer: `click X [Y]`, in output
//! pixels. The headless seat has no input devices, so this is how tests reach the bar.
//! Run it only with that sway's WAYLAND_DISPLAY (`scripts/headless click` does).
use smithay_client_toolkit::reexports::protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Manager,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Pointer,
};
use std::time::Duration;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer::ButtonState, wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};

const BTN_LEFT: u32 = 0x110;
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
    let args: Vec<u32> = std::env::args().skip(1).map(|a| a.parse().expect("usage: click X [Y]")).collect();
    let (x, y) = (*args.first().expect("usage: click X [Y]"), args.get(1).copied().unwrap_or(20));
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
    p.button(0, BTN_LEFT, ButtonState::Pressed);
    p.frame();
    p.button(0, BTN_LEFT, ButtonState::Released);
    p.frame();
    q.roundtrip(&mut S).expect("roundtrip");
    std::thread::sleep(Duration::from_millis(100)); // let the bar read the events before the device goes
    p.destroy();
    q.roundtrip(&mut S).expect("roundtrip");
}
