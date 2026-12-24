//! The bar's icon loader; lookup and rasterising are `rustop_common::icons`.
use crate::model::Update;
use egui::ColorImage;
pub use rustop_common::icons::*;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use std::fs;
use std::sync::mpsc;

pub const SIZE: u32 = 24;
/// The preview popup's icon, shown until (or instead of) a thumbnail.
pub const BIG: u32 = crate::wl::PREVIEW_ICON;

/// Resolves and rasterises icons off the UI thread; one request per app_id (cached).
pub fn spawn_loader(rx: mpsc::Receiver<String>, tx: Sender<Update>) {
    std::thread::spawn(move || {
        let (apps, roots) = (app_dirs(), icon_roots());
        let mut cache: HashMap<String, (Option<ColorImage>, Option<ColorImage>)> = HashMap::new();
        for id in rx {
            let (img, big) = cache
                .entry(id.clone())
                .or_insert_with(|| {
                    let name = find_desktop(&id, &apps)
                        .and_then(|d| icon_name(&fs::read_to_string(d).ok()?))
                        .unwrap_or_else(|| id.clone());
                    let at = |size| find_icon(&name, &roots, &["breeze", "hicolor"], size).and_then(|p| load(&p, size));
                    (at(SIZE), at(BIG))
                })
                .clone();
            if tx.send(Update::Icon(id, img, big)).is_err() {
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn loader_replies_and_caches() {
        use smithay_client_toolkit::reexports::calloop::channel;
        let (req_tx, req_rx) = mpsc::channel();
        let (tx, rx) = channel::channel();
        spawn_loader(req_rx, tx);
        req_tx.send("no-such-app-xyz".into()).unwrap();
        let got = crate::test_util::drain(rx, 1, Duration::from_secs(5));
        assert_eq!(got, vec![Update::Icon("no-such-app-xyz".into(), None, None)]);
    }

}
