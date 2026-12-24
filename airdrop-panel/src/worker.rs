//! The one thread that runs `systemctl` and `bluetoothctl`, so the UI never waits.

use crate::bt::{self, Snapshot};
use eframe::egui;
use std::sync::mpsc::{Receiver, Sender};

/// Each `()` sent asks for a fresh snapshot; a burst gets one.
pub fn spawn(ctx: egui::Context) -> (Sender<()>, Receiver<Snapshot>) {
    let (req_tx, req_rx) = std::sync::mpsc::channel::<()>();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while req_rx.recv().is_ok() {
            req_rx.try_iter().for_each(drop);
            if reply_tx.send(rustop_common::bt::snapshot(bt::parse_show)).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    (req_tx, reply_rx)
}
