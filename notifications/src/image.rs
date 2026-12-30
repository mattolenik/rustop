//! The notification's picture: image-data pixels, or an icon looked up the way the statusbar
//! does it (desktop file -> icon name -> file in a theme), rasterised to a square.
//! Lookup code copied from ~/widgets/rustop/statusbar/src/icons.rs.
use crate::store::Image;
use rustop_common::icons::{app_dirs, find_desktop, find_icon, icon_name, icon_roots};
use resvg::tiny_skia::{ColorU8, IntSize, Pixmap, PixmapPaint, Transform};
use std::fs;
use std::path::Path;

/// Rasterise an SVG or PNG into a `size`x`size` image, scaled to fit.
pub fn load(path: &Path, size: u32) -> Option<Image> {
    let data = fs::read(path).ok()?;
    if path.extension().is_some_and(|e| e == "svg") {
        let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
        let s = tree.size();
        let k = (size as f32 / s.width()).min(size as f32 / s.height());
        let mut p = Pixmap::new(size, size)?;
        let (dx, dy) = ((size as f32 - s.width() * k) / 2.0, (size as f32 - s.height() * k) / 2.0);
        resvg::render(&tree, Transform::from_scale(k, k).post_translate(dx, dy), &mut p.as_mut());
        Some(image(&p))
    } else {
        fit(&Pixmap::decode_png(&data).ok()?, size)
    }
}

/// `src` scaled to fit a `size`x`size` square, centred.
fn fit(src: &Pixmap, size: u32) -> Option<Image> {
    let mut out = Pixmap::new(size, size)?;
    let k = (size as f32 / src.width() as f32).min(size as f32 / src.height() as f32);
    let (w, h) = (src.width() as f32 * k, src.height() as f32 * k);
    let paint = PixmapPaint { quality: resvg::tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    let at = Transform::from_scale(k, k).post_translate((size as f32 - w) / 2.0, (size as f32 - h) / 2.0);
    out.draw_pixmap(0, 0, src.as_ref(), &paint, at, None);
    Some(image(&out))
}

/// Premultiplied RGBA, as egui's `ColorImage::from_rgba_premultiplied` takes it.
fn image(p: &Pixmap) -> Image {
    Image { size: [p.width() as usize, p.height() as usize], rgba: p.data().to_vec() }
}

/// The spec's `(iiibiiay)` image: width, height, rowstride, has_alpha, bits_per_sample,
/// channels, RGB(A) bytes.
pub type RawImage = (i32, i32, i32, bool, i32, i32, Vec<u8>);

/// A `RawImage` fitted to `size`; `None` if its fields don't describe its data.
pub fn from_data(raw: &RawImage, size: u32) -> Option<Image> {
    let (w, h, stride, alpha, bits, channels, data) = raw;
    let (alpha, bits) = (*alpha, *bits);
    let (w, h, stride, ch) = (usize::try_from(*w).ok()?, usize::try_from(*h).ok()?, usize::try_from(*stride).ok()?, usize::try_from(*channels).ok()?);
    if bits != 8 || ch != if alpha { 4 } else { 3 } || w == 0 || h == 0 || stride < w * ch {
        return None;
    }
    // The last row may be unpadded.
    if data.len() < stride.checked_mul(h - 1)?.checked_add(w * ch)? {
        return None;
    }
    let mut px = Vec::with_capacity(w * h * 4);
    for row in data.chunks(stride).take(h) {
        for p in row[..w * ch].chunks_exact(ch) {
            let c = ColorU8::from_rgba(p[0], p[1], p[2], if alpha { p[3] } else { 255 }).premultiply();
            px.extend([c.red(), c.green(), c.blue(), c.alpha()]);
        }
    }
    let src = Pixmap::from_vec(px, IntSize::from_wh(w as u32, h as u32)?)?;
    fit(&src, size)
}

/// Breeze's status icons are lines of one colour, light in breeze-dark and dark in breeze: the
/// set that shows on the bubble's fill comes first.
// shortcut: decided when the notification arrives, so one kept across a change between light and
// dark keeps the icon it got; look it up again on a palette change if that shows.
fn themes(dark: bool) -> [&'static str; 3] {
    if dark { ["breeze-dark", "breeze", "hicolor"] } else { ["breeze", "breeze-dark", "hicolor"] }
}

/// An `app_icon` / `image-path` value (file:// URI, absolute path or theme icon name), or the
/// icon of desktop entry `desktop` (a file name without `.desktop`), as an image.
pub fn lookup(icon: &str, desktop: &str, size: u32) -> Option<Image> {
    let name = if !icon.is_empty() {
        icon.strip_prefix("file://").unwrap_or(icon).to_string()
    } else if !desktop.is_empty() {
        find_desktop(desktop, &app_dirs()).and_then(|d| icon_name(&fs::read_to_string(d).ok()?))?
    } else {
        return None;
    };
    load(&find_icon(&name, &icon_roots(), &themes(rustop_common::cur().dark), size)?, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32" fill="red"/></svg>"#;

    #[test]
    fn a_light_theme_takes_breeze_s_dark_icons_first() {
        assert_eq!(themes(false)[0], "breeze");
        assert_eq!(themes(true)[0], "breeze-dark");
    }

    #[test]
    fn image_data_rgb_with_padded_rows() {
        // 2x2 RGB, rowstride 8 (2 bytes of padding), last row unpadded.
        let data = [255, 0, 0, 0, 255, 0, 9, 9, 0, 0, 255, 255, 255, 255];
        let img = from_data(&(2, 2, 8, false, 8, 3, data.to_vec()), 2).unwrap();
        assert_eq!(img.size, [2, 2]);
        assert_eq!(&img.rgba[..4], &[255, 0, 0, 255]);
        assert_eq!(&img.rgba[12..], &[255, 255, 255, 255]);
    }

    #[test]
    fn image_data_rejects_bad_fields() {
        assert!(from_data(&(2, 2, 8, false, 8, 3, vec![0; 10]), 2).is_none()); // too short
        assert!(from_data(&(2, 2, 8, true, 8, 3, vec![0; 16]), 2).is_none()); // alpha needs 4 channels
        assert!(from_data(&(-1, 2, 8, false, 8, 3, vec![0; 16]), 2).is_none());
        assert!(from_data(&(2, 2, 2, false, 8, 3, vec![0; 16]), 2).is_none()); // stride < row
        assert!(from_data(&(2, 2, 6, false, 16, 3, vec![0; 16]), 2).is_none());
    }

    #[test]
    fn lookup_takes_paths_and_file_uris() {
        let p = std::env::temp_dir().join(format!("notif-icon-{}.svg", std::process::id()));
        fs::write(&p, SVG).unwrap();
        let a = lookup(p.to_str().unwrap(), "", 16).unwrap();
        let b = lookup(&format!("file://{}", p.display()), "", 16).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.size, [16, 16]);
        // 64x32 fitted into 16x16: the top row is transparent, the middle is red.
        assert_eq!(a.rgba[3], 0);
        assert_eq!(&a.rgba[8 * 16 * 4..8 * 16 * 4 + 4], &[255, 0, 0, 255]);
        assert!(lookup("", "", 16).is_none());
        let _ = fs::remove_file(p);
    }

    #[test]
    fn desktop_and_icon_name() {
        let t = std::env::temp_dir().join(format!("notif-apps-{}", std::process::id()));
        fs::create_dir_all(&t).unwrap();
        fs::write(t.join("org.foo.Bar.desktop"), "[Desktop Entry]\nIcon=bar\nStartupWMClass=bar\n").unwrap();
        assert_eq!(find_desktop("org.foo.bar", std::slice::from_ref(&t)), Some(t.join("org.foo.Bar.desktop")));
        assert_eq!(find_desktop("Bar", std::slice::from_ref(&t)), Some(t.join("org.foo.Bar.desktop")));
        assert_eq!(icon_name("[Desktop Action x]\nIcon=no\n[Desktop Entry]\nIcon=firefox\n"), Some("firefox".into()));
        let _ = fs::remove_dir_all(t);
    }
}
