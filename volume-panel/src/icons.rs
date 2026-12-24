//! App icon lookup (desktop file -> icon name -> file) and rasterising.
use eframe::egui::{self, ColorImage};
pub use rustop_common::icons::*;
use std::collections::HashMap;
use std::fs;
use std::sync::mpsc;

pub const SIZE: u32 = 24;

/// Resolves and rasterises icons off the UI thread; one lookup per key (cached).
/// The key is tried as a desktop-file app id, then as an icon name, then lowercased.
pub fn spawn_loader(
    ctx: egui::Context,
) -> (mpsc::Sender<String>, mpsc::Receiver<(String, Option<ColorImage>)>) {
    let (req_tx, req_rx) = mpsc::channel::<String>();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (apps, roots) = (app_dirs(), icon_roots());
        let mut cache: HashMap<String, Option<ColorImage>> = HashMap::new();
        for key in req_rx {
            let img = cache
                .entry(key.clone())
                .or_insert_with(|| {
                    let from_desktop = find_desktop(&key, &apps)
                        .and_then(|d| icon_name(&fs::read_to_string(d).ok()?));
                    [from_desktop, Some(key.clone()), Some(key.to_lowercase())]
                        .into_iter()
                        .flatten()
                        .find_map(|n| find_app_icon(&n, &roots, &["breeze", "hicolor"], SIZE).and_then(|p| load(&p, SIZE)))
                })
                .clone();
            if tx.send((key, img)).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    (req_tx, rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn loader_replies_none_for_unknown() {
        let (tx, rx) = spawn_loader(egui::Context::default());
        tx.send("no-such-app-xyz".into()).unwrap();
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got.0, "no-such-app-xyz");
        assert!(got.1.is_none());
    }

}
