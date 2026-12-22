//! The notifications daemon's count and do-not-disturb state (~/widgets/rustop/notifications), for the
//! bar item: `GetState` once, then its `StateChanged` signals. The daemon sends one when it
//! starts, so a restart is picked up without polling.
use crate::model::Update;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::pin::Pin;
use std::time::Duration;
use zbus::export::futures_core::Stream;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "me.olenik.Notifications";

pub fn spawn_worker(tx: Sender<Update>) {
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => return eprintln!("statusbar: notifications runtime: {e}"),
        };
        rt.block_on(async {
            loop {
                match watch(&tx).await {
                    Ok(false) => break, // the bar is gone
                    Ok(true) => {}
                    Err(e) => eprintln!("statusbar: notifications: {e}"),
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    });
}

/// Follows the state until the bus drops; `Ok(false)` once the bar stops listening.
async fn watch(tx: &Sender<Update>) -> zbus::Result<bool> {
    let conn = zbus::Connection::session().await?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(IFACE)?
        .member("StateChanged")?
        .path(PATH)?
        .build();
    let mut stream = zbus::MessageStream::for_match_rule(rule, &conn, None).await?;
    let send = |state: (u32, bool)| tx.send(Update::Notifications(Some(state))).is_ok();
    // Starts the daemon through D-Bus activation if it isn't running, which is fine.
    if let Ok(reply) = conn.call_method(Some(NAME), PATH, Some(IFACE), "GetState", &()).await
        && let Ok(state) = reply.body().deserialize()
        && !send(state)
    {
        return Ok(false);
    }
    while let Some(msg) = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
        if let Ok(state) = msg?.body().deserialize()
            && !send(state)
        {
            return Ok(false);
        }
    }
    Ok(true)
}
