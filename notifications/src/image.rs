//! The notification's picture: image-data pixels, or an icon looked up the way the statusbar
//! does it (desktop file -> icon name -> file in a theme), rasterised to a square.
//! Lookup code copied from ~/widgets/rustop/statusbar/src/icons.rs.
use crate::store::Image;
use resvg::tiny_skia::{ColorU8, IntSize, Pixmap, PixmapPaint, Transform};
use std::fs;
use std::path::{Path, PathBuf};

/// Value of `key` in the `[Desktop Entry]` section.
fn entry_value(desktop: &str, key: &str) -> Option<String> {
    let mut in_entry = false;
    for line in desktop.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some((k, v)) = line.split_once('=') && k.trim() == key {
            return Some(v.trim().to_string());
        }
    }
    None
}

pub fn icon_name(desktop: &str) -> Option<String> {
    entry_value(desktop, "Icon").filter(|s| !s.is_empty())
}

/// `<app_id>.desktop` (case-insensitive) in any dir, else a `StartupWMClass` match.
pub fn find_desktop(app_id: &str, app_dirs: &[PathBuf]) -> Option<PathBuf> {
    let files: Vec<PathBuf> = app_dirs
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
        .collect();
    let want = format!("{app_id}.desktop").to_lowercase();
    let by_name = files.iter().find(|p| {
        p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == want)
    });
    by_name
        .or_else(|| {
            files.iter().find(|p| {
                // fs::read_to_string fails on non-UTF-8, which skips the file.
                fs::read_to_string(p)
                    .ok()
                    .and_then(|s| entry_value(&s, "StartupWMClass"))
                    .is_some_and(|c| c.eq_ignore_ascii_case(app_id))
            })
        })
        .cloned()
}

/// Icon files of `name` under one theme dir, as (size, path); size 0 = scalable.
fn theme_candidates(theme_dir: &Path, name: &str) -> Vec<(u32, PathBuf)> {
    // Layouts: <theme>/<size>/<context> (hicolor: 48x48/apps), <theme>/<context>/<size> (breeze: apps/48).
    // Every context, not only apps: tray icons live in status/, panel/ and the like.
    let mut dirs = Vec::new();
    for top in fs::read_dir(theme_dir).into_iter().flatten().flatten() {
        let t = top.file_name().to_string_lossy().into_owned();
        let top_is_size = t == "scalable" || t.starts_with(|c: char| c.is_ascii_digit());
        for sub in fs::read_dir(top.path()).into_iter().flatten().flatten() {
            let size = if top_is_size { t.clone() } else { sub.file_name().to_string_lossy().into_owned() };
            dirs.push((size, sub.path()));
        }
    }
    let mut out = Vec::new();
    for (sz, dir) in dirs {
        let size = if sz == "scalable" {
            0
        } else {
            match sz.split('x').next().and_then(|n| n.parse().ok()) {
                Some(n) if !sz.contains('@') => n,
                _ => continue,
            }
        };
        for ext in ["svg", "png"] {
            let p = dir.join(format!("{name}.{ext}"));
            if p.is_file() {
                out.push((size, p));
            }
        }
    }
    out
}

pub fn find_icon(name: &str, roots: &[PathBuf], themes: &[&str], size: u32) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Path::new(name).is_file().then(|| PathBuf::from(name));
    }
    for theme in themes {
        let cands: Vec<_> = roots
            .iter()
            .flat_map(|r| theme_candidates(&r.join(theme), name))
            .collect();
        if let Some((_, p)) = cands.iter().find(|(s, _)| *s == 0) {
            return Some(p.clone());
        }
        // Smallest size >= requested, else the largest available.
        let best = cands
            .iter()
            .filter(|(s, _)| *s >= size)
            .min_by_key(|(s, _)| *s)
            .or_else(|| cands.iter().max_by_key(|(s, _)| *s));
        if let Some((_, p)) = best {
            return Some(p.clone());
        }
    }
    ["svg", "png"]
        .iter()
        .map(|e| Path::new("/usr/share/pixmaps").join(format!("{name}.{e}")))
        .find(|p| p.is_file())
}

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

/// Dark first: bubbles are dark, and breeze's status icons are drawn for light panels.
const THEMES: [&str; 3] = ["breeze-dark", "breeze", "hicolor"];

/// An `app_icon` / `image-path` value (file:// URI, absolute path or theme icon name), or the
/// icon of desktop entry `desktop` (a file name without `.desktop`), as an image.
pub fn lookup(icon: &str, desktop: &str, size: u32) -> Option<Image> {
    let home = std::env::var("HOME").unwrap_or_default();
    let roots = [format!("{home}/.local/share/icons"), "/usr/share/icons".into()].map(PathBuf::from);
    let name = if !icon.is_empty() {
        icon.strip_prefix("file://").unwrap_or(icon).to_string()
    } else if !desktop.is_empty() {
        let apps = [format!("{home}/.local/share/applications"), "/usr/share/applications".into()].map(PathBuf::from);
        find_desktop(desktop, &apps).and_then(|d| icon_name(&fs::read_to_string(d).ok()?))?
    } else {
        return None;
    };
    load(&find_icon(&name, &roots, &THEMES, size)?, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32" fill="red"/></svg>"#;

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
