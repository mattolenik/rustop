//! A notification, sent to whatever shows them on this desktop.

use std::collections::HashMap;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// Shows a notification, in place of the one with the id `replaces` unless that is 0; its id.
/// `icon` is a file or an icon name. A `timeout_ms` of -1 leaves the time to the server, 0 is for ever.
pub fn send(app: &str, replaces: u32, icon: &str, title: &str, body: &str, timeout_ms: i32) -> Result<u32, String> {
    const NAME: &str = "org.freedesktop.Notifications";
    // The server runs in another folder.
    let file = std::fs::canonicalize(icon).ok().and_then(|path| path.into_os_string().into_string().ok());
    let icon = file.as_deref().unwrap_or(icon);
    let (actions, hints): (&[&str], HashMap<&str, Value>) = (&[], HashMap::new());
    let notification = (app, replaces, icon, title, body, actions, hints, timeout_ms);
    let notify = || {
        let connection = Connection::session()?;
        let reply = connection.call_method(Some(NAME), "/org/freedesktop/Notifications", Some(NAME), "Notify", &notification)?;
        reply.body().deserialize()
    };
    notify().map_err(|e: zbus::Error| format!("no notification sent: {e}"))
}
