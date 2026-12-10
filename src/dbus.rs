//! D-Bus: `org.freedesktop.Notifications` and the bar's `me.olenik.Notifications`, served by
//! zbus on its own thread, and a thread that sends the signals store operations produce.

use crate::store::{self, Incoming, Signal, Store};
use crate::{image, text};
use smithay_client_toolkit::reexports::calloop::ping::Ping;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::Instant;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;

pub const NAME: &str = "org.freedesktop.Notifications";
pub const PATH: &str = "/org/freedesktop/Notifications";
/// Bubble image size in pixels.
pub const ICON: u32 = 48;

pub type Shared = Arc<Mutex<Store>>;

/// A poisoned lock still holds a usable store: keep going rather than lose notifications.
pub fn lock(s: &Shared) -> MutexGuard<'_, Store> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the D-Bus handlers and the UI share: the store, the UI's wake-up, the signal queue.
#[derive(Clone)]
pub struct Ctx {
    pub store: Shared,
    pub wake: Ping,
    pub out: mpsc::Sender<Signal>,
}

impl Ctx {
    /// Runs `f` on the store, queues the signals it returns and wakes the UI.
    pub fn with<R>(&self, f: impl FnOnce(&mut Store) -> (R, Vec<Signal>)) -> R {
        let (r, sig) = f(&mut lock(&self.store));
        self.send(sig);
        self.wake.ping();
        r
    }

    pub fn send(&self, sig: Vec<Signal>) {
        for s in sig {
            let _ = self.out.send(s);
        }
    }
}

struct Server(Ctx);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "body-markup", "icon-static", "persistence"]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        // Image work happens here, before the store is locked, never on the UI thread.
        let n = parse(app_name, &app_icon, summary, &body, actions, &hints, expire_timeout);
        let now = Instant::now();
        self.0.with(|s| s.notify(n, replaces_id, now, text::unix_now()))
    }

    fn close_notification(&self, id: u32) -> zbus::fdo::Result<()> {
        self.0.with(|s| match s.close(id, store::CLOSED_BY_CALL) {
            Some(sig) => (Ok(()), sig),
            None => (Err(zbus::fdo::Error::Failed(format!("no notification {id}"))), Vec::new()),
        })
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("notifications", "olenik", env!("CARGO_PKG_VERSION"), "1.3")
    }

    #[zbus(signal)]
    async fn notification_closed(e: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn action_invoked(e: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn activation_token(e: &SignalEmitter<'_>, id: u32, activation_token: &str) -> zbus::Result<()>;
}

/// The statusbar's controls: its item shows `GetState`/`StateChanged`, its clicks toggle.
struct Control(Ctx);

#[zbus::interface(name = "me.olenik.Notifications")]
impl Control {
    fn toggle_panel(&self) {
        self.0.with(|s| {
            s.set_panel(!s.panel);
            ((), Vec::new())
        })
    }

    fn toggle_dnd(&self) {
        self.0.with(|s| {
            s.dnd = !s.dnd;
            ((), Vec::new())
        })
    }

    #[zbus(out_args("count", "dnd"))]
    fn get_state(&self) -> (u32, bool) {
        lock(&self.0.store).state()
    }

    #[zbus(signal)]
    async fn state_changed(e: &SignalEmitter<'_>, count: u32, dnd: bool) -> zbus::Result<()>;
}

/// Serves both interfaces and takes the bus name (an error if mako or another server has it),
/// then sends `signals` from a thread of its own.
pub fn serve(ctx: Ctx, signals: mpsc::Receiver<Signal>) -> zbus::Result<zbus::blocking::Connection> {
    let conn = zbus::blocking::connection::Builder::session()?
        .serve_at(PATH, Server(ctx.clone()))?
        .serve_at(PATH, Control(ctx))?
        .name(NAME)?
        .build()?;
    let c = conn.inner().clone();
    std::thread::spawn(move || {
        let Ok(e) = SignalEmitter::new(&c, PATH) else { return };
        for s in signals {
            let res = zbus::block_on(async {
                match &s {
                    Signal::Closed(id, r) => Server::notification_closed(&e, *id, *r).await,
                    Signal::Action(id, k) => Server::action_invoked(&e, *id, k).await,
                    Signal::Token(id, t) => Server::activation_token(&e, *id, t).await,
                    Signal::State(n, d) => Control::state_changed(&e, *n, *d).await,
                }
            });
            if let Err(err) = res {
                eprintln!("notifications: signal {s:?}: {err}");
            }
        }
    });
    Ok(conn)
}

/// `Notify`'s arguments as an `Incoming`. Hints of the wrong type are ignored, as the spec asks.
fn parse(app_name: String, app_icon: &str, summary: String, body: &str, actions: Vec<String>, hints: &HashMap<String, OwnedValue>, expire_ms: i32) -> Incoming {
    let get = |k: &str| hints.get(k);
    let int = |k: &str| {
        let v = get(k)?;
        // Clients disagree on integer types; accept any.
        (v.downcast_ref::<u8>().map(i64::from))
            .or_else(|_| v.downcast_ref::<i32>().map(i64::from))
            .or_else(|_| v.downcast_ref::<u32>().map(i64::from))
            .ok()
    };
    let flag = |k: &str| get(k).and_then(|v| v.downcast_ref::<bool>().ok()).or_else(|| int(k).map(|n| n != 0)).unwrap_or(false);
    let string = |k: &str| get(k).and_then(|v| v.downcast_ref::<String>().ok()).filter(|s| !s.is_empty());
    let raw = |k: &str| {
        image::from_data(&image::RawImage::try_from(get(k)?.try_clone().ok()?).ok()?, ICON)
    };
    // The spec's order for a single image: image-data, image-path, app_icon, icon_data.
    let image = raw("image-data")
        .or_else(|| raw("image_data"))
        .or_else(|| image::lookup(&string("image-path").or_else(|| string("image_path"))?, "", ICON))
        .or_else(|| image::lookup(app_icon, "", ICON))
        .or_else(|| image::lookup("", &string("desktop-entry")?, ICON))
        .or_else(|| raw("icon_data"));
    let mut pairs = actions.into_iter();
    let actions = std::iter::from_fn(|| Some((pairs.next()?, pairs.next()?))).collect();
    Incoming {
        app_name,
        summary,
        body: text::strip_markup(body),
        actions,
        urgency: int("urgency").unwrap_or(1).clamp(0, 2) as u8,
        transient: flag("transient"),
        resident: flag("resident"),
        expire_ms,
        image: image.map(Arc::new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    fn hints(kv: Vec<(&str, Value<'static>)>) -> HashMap<String, OwnedValue> {
        kv.into_iter().map(|(k, v)| (k.to_string(), OwnedValue::try_from(v).unwrap())).collect()
    }

    #[test]
    fn parses_hints_and_actions() {
        let h = hints(vec![
            ("urgency", Value::U8(2)),
            ("transient", Value::Bool(true)),
            ("resident", Value::I32(1)),
            ("image-data", Value::from((1i32, 1i32, 4i32, true, 8i32, 4i32, vec![10u8, 20, 30, 255]))),
        ]);
        let acts = ["default", "Open", "later", "Later", "odd"].map(String::from).to_vec();
        let n = parse("app".into(), "", "s".into(), "<b>b</b> &amp;", acts, &h, -1);
        assert_eq!((n.urgency, n.transient, n.resident), (2, true, true));
        assert_eq!(n.body, "b &");
        assert_eq!(n.actions, vec![("default".into(), "Open".into()), ("later".into(), "Later".into())]);
        let img = n.image.unwrap();
        assert_eq!(img.size, [ICON as usize; 2]);
        assert_eq!(&img.rgba[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn wrong_hint_types_are_ignored() {
        let h = hints(vec![("urgency", Value::from("high")), ("transient", Value::from("yes")), ("image-data", Value::U8(1))]);
        let n = parse("a".into(), "", "s".into(), "", vec![], &h, 0);
        assert_eq!((n.urgency, n.transient, n.image.is_none()), (1, false, true));
    }
}
