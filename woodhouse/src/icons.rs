//! Icon lookup (icon name or absolute path -> file) and rasterising.
use crate::daemon::Msg;
use egui::ColorImage;
pub use rustop_common::icons::find_app_icon as find_icon;
use resvg::tiny_skia::{Pixmap, PixmapPaint, Transform};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Icons are tiny; refuse huge files and PNGs that would decode to a huge bitmap.
fn icon_ok(len: u64, head: &[u8]) -> bool {
    len <= 4 << 20 && crate::clipboard::png_size(head).is_none_or(|(w, h)| w <= 4096 && h <= 4096)
}

/// Rasterise an SVG or PNG into a `size`x`size` image, scaled to fit.
pub fn load(path: &Path, size: u32) -> Option<ColorImage> {
    let mut head = [0u8; 24];
    let n = std::io::Read::read(&mut fs::File::open(path).ok()?, &mut head).ok()?;
    if !icon_ok(fs::metadata(path).ok()?.len(), &head[..n]) {
        return None;
    }
    rustop_common::icons::load(path, size)
}

/// A PNG scaled down (never up) to fit `max_w`x`max_h`, aspect kept. Decodes: not on the event loop.
pub fn decode_fit(data: &[u8], max_w: u32, max_h: u32) -> Option<ColorImage> {
    // A small file can claim a huge image: refuse past 64 megapixels before decoding.
    let (w, h) = crate::clipboard::png_size(data)?;
    if u64::from(w) * u64::from(h) > 64 << 20 {
        return None;
    }
    let png = Pixmap::decode_png(data).ok()?;
    let k = (max_w as f32 / png.width() as f32).min(max_h as f32 / png.height() as f32).min(1.0);
    let (w, h) = (((png.width() as f32 * k).round() as u32).max(1), ((png.height() as f32 * k).round() as u32).max(1));
    let mut out = Pixmap::new(w, h)?;
    let paint = PixmapPaint { quality: resvg::tiny_skia::FilterQuality::Bilinear, ..Default::default() };
    out.draw_pixmap(0, 0, png.as_ref(), &paint, Transform::from_scale(k, k), None);
    Some(ColorImage::from_rgba_premultiplied([w as usize, h as usize], out.data()))
}

pub const SIZE: u32 = 24;
/// The large icon, shown in the switcher.
pub const BIG: u32 = 96;

/// Resolves and rasterises icons off the UI thread, one reply per request (the UI keeps the
/// textures and asks once per name, see `Requests`).
pub fn spawn_loader(rx: mpsc::Receiver<String>, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let roots = rustop_common::icons::icon_roots();
        for name in rx {
            let at = |size| find_icon(&name, &roots, &["breeze", "hicolor"], size).and_then(|p| load(&p, size));
            let (img, big) = (at(SIZE), at(BIG));
            if tx.send(Msg::Icon(name, img, big)).is_err() {
                break;
            }
        }
    });
}

/// Clipboard image previews decode on one thread; a request that others overtook is skipped.
pub fn spawn_decoder(rx: mpsc::Receiver<(u64, PathBuf)>, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let (id, path) = newest(first, &rx);
            if let Some(img) = fs::read(&path).ok().and_then(|b| decode_fit(&b, 420, 260))
                && tx.send(Msg::ClipImage(id, img)).is_err()
            {
                break;
            }
        }
    });
}

/// The latest request queued behind `first`: the selection has moved on from the older ones.
fn newest<T>(first: T, rx: &mpsc::Receiver<T>) -> T {
    rx.try_iter().last().unwrap_or(first)
}

/// Icon names already asked for. Names that came back without an image are asked again
/// after `retry` (an app's icons may be installed after its .desktop file).
#[derive(Default)]
pub struct Requests {
    sent: HashSet<String>,
    missing: HashSet<String>,
}

impl Requests {
    /// Whether `name` still needs asking; it then counts as asked.
    pub fn ask(&mut self, name: &str) -> bool {
        self.sent.insert(name.to_string())
    }

    pub fn missing(&mut self, name: String) {
        self.missing.insert(name);
    }

    pub fn retry(&mut self) {
        for n in self.missing.drain() {
            self.sent.remove(&n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_fit_scales_into_the_box() {
        let mut p = Pixmap::new(400, 100).unwrap();
        p.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let png = p.encode_png().unwrap();
        let img = decode_fit(&png, 200, 200).unwrap();
        assert_eq!(img.resolution(), [200, 50], "aspect kept, never upscaled past the box");
        assert_eq!(decode_fit(&png, 1000, 1000).unwrap().resolution(), [400, 100], "small images stay small");
        assert!(decode_fit(b"not a png", 10, 10).is_none());
        let mut huge = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        huge.extend(100_000u32.to_be_bytes());
        huge.extend(100_000u32.to_be_bytes());
        assert!(decode_fit(&huge, 10, 10).is_none(), "refused before decoding 10 gigapixels");
    }
    use std::time::Duration;

    // 1x1 red PNG
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1,
        8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf,
        0xc0, 0xf0, 0x1f, 0, 0x05, 0, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae,
        0x42, 0x60, 0x82,
    ];
    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn tree(tag: &str) -> Tree {
        let t = std::env::temp_dir().join(format!("wh-icons-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
                fs::create_dir_all(t.join("icons/hicolor/48x48/apps")).unwrap();
        fs::write(t.join("icons/hicolor/48x48/apps/firefox.png"), PNG).unwrap();
        Tree(t)
    }

    #[test]
    fn load_png_resizes_to_24() {
        let t = tree("png");
        let img = load(&t.0.join("icons/hicolor/48x48/apps/firefox.png"), 24).unwrap();
        assert_eq!(img.resolution(), [24, 24]);
    }

    #[test]
    fn icon_ok_caps_size_and_png_dimensions() {
        let head = |w: u32, h: u32| {
            let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            v.extend(w.to_be_bytes());
            v.extend(h.to_be_bytes());
            v
        };
        assert!(!icon_ok(5 << 20, b""));
        assert!(!icon_ok(1000, &head(100000, 100000)));
        assert!(icon_ok(1000, &head(256, 256)));
        assert!(icon_ok(1000, b"<svg"));
    }

    #[test]
    fn newest_skips_to_the_last_queued() {
        let (tx, rx) = mpsc::channel();
        for i in 1..=3 {
            tx.send(i).unwrap();
        }
        assert_eq!(newest(0, &rx), 3);
        assert_eq!(newest(7, &rx), 7, "nothing queued");
    }

    #[test]
    fn loader_replies() {
        use smithay_client_toolkit::reexports::calloop::channel;
        let (req_tx, req_rx) = mpsc::channel();
        let (tx, rx) = channel::channel();
        spawn_loader(req_rx, tx);
        req_tx.send("no-such-app-xyz".into()).unwrap();
        let got = crate::test_util::drain(rx, 1, Duration::from_secs(5));
        assert_eq!(got, vec![Msg::Icon("no-such-app-xyz".into(), None, None)]);
    }

    #[test]
    fn missing_icons_asked_again_after_retry() {
        let mut r = Requests::default();
        assert!(r.ask("a") && r.ask("b"));
        assert!(!r.ask("a"));
        r.missing("a".into());
        assert!(!r.ask("a"), "not before a retry");
        r.retry();
        assert!(r.ask("a") && !r.ask("b"));
        r.retry();
        assert!(!r.ask("a"), "once per miss");
    }

}
