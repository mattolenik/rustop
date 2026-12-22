//! Starts every data worker on the shared update channel.
use crate::model::Update;
use crate::{brightness, net, notif, sway, sys, volume, weather};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// Returns the brightness worker's sender.
pub fn spawn_all(tx: Sender<Update>) -> std::sync::mpsc::Sender<brightness::Msg> {
    sway::spawn_worker(tx.clone());
    sys::spawn_worker(tx.clone());
    net::spawn_worker(tx.clone());
    volume::spawn_worker(tx.clone());
    weather::spawn_worker(tx.clone());
    notif::spawn_worker(tx.clone());
    brightness::spawn_worker(tx)
}
