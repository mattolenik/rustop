//! The clipboard through ext-data-control-v1: setting it (copies), and the selection offers
//! (recorded by the clipboard history).
use super::App;
use crate::clipboard::ClipData;
use smithay_client_toolkit::dispatch2::Dispatch2;
use std::io::Write;
use std::sync::{Arc, Mutex};
use wayland_client::backend::ObjectData;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1 as Device},
    ext_data_control_manager_v1::ExtDataControlManagerV1 as Manager,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as Offer},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
};

const TEXT_MIMES: [&str; 5] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "TEXT", "STRING"];
const PNG_MIMES: [&str; 1] = ["image/png"];

/// The MIME types a copy of `d` is offered as.
pub fn offer_mimes(d: &ClipData) -> &'static [&'static str] {
    match d {
        ClipData::Text(_) => &TEXT_MIMES,
        ClipData::Png(_) => &PNG_MIMES,
    }
}

fn bytes(d: &ClipData) -> Arc<[u8]> {
    match d {
        ClipData::Text(t) => Arc::from(t.as_bytes()),
        ClipData::Png(b) => b.clone(),
    }
}

pub struct Clip {
    manager: Option<Manager>,
    device: Option<Device>,
    /// Our selection while we own it.
    source: Option<Source>,
    /// The current selection offer (destroyed when the next one arrives).
    offer: Option<Offer>,
}

impl Clip {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>) -> Clip {
        let manager = globals.bind::<Manager, _, _>(qh, 1..=1, DeviceData).ok();
        if manager.is_none() {
            eprintln!("woodhouse: no ext-data-control; copying with wl-copy, no clipboard history");
        }
        Clip { manager, device: None, source: None, offer: None }
    }

    /// Makes the data device for `seat` (once).
    pub fn attach(&mut self, seat: &WlSeat, qh: &QueueHandle<App>) {
        if let (Some(m), None) = (&self.manager, &self.device) {
            self.device = Some(m.get_data_device(seat, qh, DeviceData));
        }
    }

    pub fn copy(&mut self, d: ClipData, qh: &QueueHandle<App>) {
        let (Some(m), Some(dev)) = (&self.manager, &self.device) else {
            return wl_copy(&d);
        };
        let mimes = offer_mimes(&d);
        let src = m.create_data_source(qh, SourceData(bytes(&d)));
        for mime in mimes {
            src.offer(mime.to_string());
        }
        dev.set_selection(Some(&src));
        if let Some(old) = self.source.replace(src) {
            old.destroy();
        }
    }
}

/// Without ext-data-control: `wl-copy` with the data on stdin (no argv size limit).
fn wl_copy(d: &ClipData) {
    let (data, mime) = (bytes(d), offer_mimes(d)[0]);
    std::thread::spawn(move || {
        let child = std::process::Command::new("wl-copy")
            .args(["--type", mime])
            .stdin(std::process::Stdio::piped())
            .spawn();
        match child {
            Ok(mut c) => {
                if let Some(mut i) = c.stdin.take() {
                    let _ = i.write_all(&data);
                }
                let _ = c.wait();
            }
            Err(e) => eprintln!("woodhouse: wl-copy: {e}"),
        }
    });
}

pub struct DeviceData;
/// The MIME types an offer announced (they arrive before its `selection`).
#[derive(Default)]
pub struct OfferData(pub Mutex<Vec<String>>);
pub struct SourceData(Arc<[u8]>);

impl Dispatch2<Manager, App> for DeviceData {
    fn event(&self, _: &mut App, _: &Manager, _: <Manager as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
}

impl Dispatch2<Device, App> for DeviceData {
    fn event(&self, app: &mut App, proxy: &Device, ev: device::Event, _: &Connection, _: &QueueHandle<App>) {
        let clip = &mut app.clip;
        match ev {
            device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut clip.offer, id) {
                    old.destroy();
                }
            }
            device::Event::PrimarySelection { id: Some(o) } => o.destroy(),
            device::Event::Finished => {
                proxy.destroy();
                clip.device = None;
            }
            _ => {}
        }
    }

    fn event_created_child(opcode: u16, qh: &QueueHandle<App>) -> Arc<dyn ObjectData> {
        match opcode {
            device::EVT_DATA_OFFER_OPCODE => qh.make_data::<Offer, _>(OfferData::default()),
            _ => panic!("ext_data_control_device_v1: unexpected child for event {opcode}"),
        }
    }
}

impl Dispatch2<Offer, App> for OfferData {
    fn event(&self, _: &mut App, _: &Offer, ev: offer::Event, _: &Connection, _: &QueueHandle<App>) {
        if let offer::Event::Offer { mime_type } = ev
            && let Ok(mut m) = self.0.lock()
        {
            m.push(mime_type);
        }
    }
}

impl Dispatch2<Source, App> for SourceData {
    fn event(&self, app: &mut App, proxy: &Source, ev: source::Event, _: &Connection, _: &QueueHandle<App>) {
        match ev {
            // Written on a thread: a slow reader must never stall the event loop.
            source::Event::Send { fd, .. } => {
                let data = self.0.clone();
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(&data);
                });
            }
            source::Event::Cancelled => {
                proxy.destroy();
                if app.clip.source.as_ref() == Some(proxy) {
                    app.clip.source = None;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offer_mimes_by_kind() {
        assert_eq!(offer_mimes(&ClipData::Text("x".into()))[0], "text/plain;charset=utf-8");
        assert!(offer_mimes(&ClipData::Text("x".into())).contains(&"UTF8_STRING"));
        assert_eq!(offer_mimes(&ClipData::Png(Arc::from(&b"\x89PNG"[..]))), ["image/png"]);
    }
}
