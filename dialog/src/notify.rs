//! A notification, sent to whatever shows them on this desktop.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::Value;

const NAME: &str = "org.freedesktop.Notifications";
/// The action of a click on the notification itself.
const CLICK: &str = "default";

/// Shows a notification, in place of the one with the id `replaces` unless that is 0; its id.
/// `icon` is a file or an icon name. A `timeout_ms` of -1 leaves the time to the server, 0 is for ever.
pub fn send(app: &str, replaces: u32, icon: &str, title: &str, body: &str, timeout_ms: i32) -> Result<u32, String> {
    Connection::session().and_then(|bus| notify(&bus, app, replaces, icon, title, body, &[], timeout_ms)).map_err(not_sent)
}

/// Shows a notification and waits for a click on it, for as long as `wait`; whether there was one.
pub fn clicked(app: &str, icon: &str, title: &str, body: &str, wait: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + wait;
    let sent = || -> zbus::Result<_> {
        let bus = Connection::session()?;
        let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(NAME)?.member("ActionInvoked")?.build();
        // Before the notification is there to be clicked.
        let signals = MessageIterator::for_match_rule(rule, &bus, None)?;
        Ok((notify(&bus, app, 0, icon, title, body, &[CLICK, "Open"], -1)?, signals))
    };
    let (id, signals) = sent().map_err(not_sent)?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for signal in signals.flatten() {
            if let Ok(action) = signal.body().deserialize::<(u32, String)>()
                && tx.send(action).is_err()
            {
                break;
            }
        }
    });
    Ok(invoked(&rx, id, deadline))
}

/// Whether the notification `id` is clicked before `deadline`. Nothing else ends the wait: zenity
/// goes on when its notification is dismissed too.
fn invoked(actions: &Receiver<(u32, String)>, id: u32, deadline: Instant) -> bool {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match actions.recv_timeout(left) {
            Ok((of, action)) if of == id && action == CLICK => return true,
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::sleep(left);
                return false;
            }
        }
    }
}

#[allow(clippy::too_many_arguments, reason = "they are the D-Bus method's")]
fn notify(bus: &Connection, app: &str, replaces: u32, icon: &str, title: &str, body: &str, actions: &[&str], timeout_ms: i32) -> zbus::Result<u32> {
    // The server runs in another folder.
    let file = std::fs::canonicalize(icon).ok().and_then(|path| path.into_os_string().into_string().ok());
    let icon = file.as_deref().unwrap_or(icon);
    let hints: HashMap<&str, Value> = HashMap::new();
    let notification = (app, replaces, icon, title, body, actions, hints, timeout_ms);
    bus.call_method(Some(NAME), "/org/freedesktop/Notifications", Some(NAME), "Notify", &notification)?.body().deserialize()
}

fn not_sent(e: zbus::Error) -> String {
    format!("no notification sent: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_click_on_this_notification_counts() {
        let wait = |sent: &[(u32, &str)], open: bool| {
            let (tx, rx) = channel();
            sent.iter().for_each(|(id, action)| tx.send((*id, action.to_string())).unwrap());
            let tx = open.then_some(tx);
            let start = Instant::now();
            let clicked = invoked(&rx, 7, start + Duration::from_millis(60));
            drop(tx);
            (clicked, start.elapsed() >= Duration::from_millis(60))
        };
        assert_eq!(wait(&[(7, "default")], true), (true, false));
        assert_eq!(wait(&[(6, "default"), (7, "other"), (7, "default")], true), (true, false));
        assert_eq!(wait(&[(6, "default"), (7, "other")], true), (false, true));
        assert_eq!(wait(&[], true), (false, true));
        // The bus is gone: it still waits.
        assert_eq!(wait(&[], false), (false, true));
    }
}
