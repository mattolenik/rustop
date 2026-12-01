//! Test helper: collect `Update`s from a calloop channel.
use crate::model::Update;
use smithay_client_toolkit::reexports::calloop::{EventLoop, channel};
use std::time::{Duration, Instant};

/// Dispatches `rx` until `n` updates arrive or `deadline` passes.
pub fn drain(rx: channel::Channel<Update>, n: usize, deadline: Duration) -> Vec<Update> {
    let mut ev: EventLoop<Vec<Update>> = EventLoop::try_new().unwrap();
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
