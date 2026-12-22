//! Test helper: collect messages from a calloop channel.
use smithay_client_toolkit::reexports::calloop::{EventLoop, channel};
use std::time::{Duration, Instant};

/// Dispatches `rx` until `n` messages arrive or `deadline` passes.
pub fn drain<T: 'static>(rx: channel::Channel<T>, n: usize, deadline: Duration) -> Vec<T> {
    let mut ev: EventLoop<Vec<T>> = EventLoop::try_new().unwrap();
    ev.handle()
        .insert_source(rx, |e, _, out| {
            if let channel::Event::Msg(u) = e {
                out.push(u);
            }
        })
        .unwrap();
    let mut out = Vec::new();
    let end = Instant::now() + deadline;
    while out.len() < n && Instant::now() < end {
        ev.dispatch(Duration::from_millis(20), &mut out).unwrap();
    }
    out
}
