//! Starts every data worker on the shared update channel.
use crate::model::Update;
use crate::{net, sway, sys, volume};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

pub fn spawn_all(tx: Sender<Update>) {
    sway::spawn_worker(tx.clone());
    sys::spawn_worker(tx.clone());
    net::spawn_worker(tx.clone());
    volume::spawn_worker(tx);
}
