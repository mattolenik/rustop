//! App icon lookup (desktop file -> icon name -> file) and rasterising.
use crate::model::Update;
use egui::ColorImage;
use resvg::tiny_skia::{Pixmap, PixmapPaint, Transform};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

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
pub fn load(path: &Path, size: u32) -> Option<ColorImage> {
    let data = fs::read(path).ok()?;
    let mut out = Pixmap::new(size, size)?;
    let src = if path.extension().is_some_and(|e| e == "svg") {
        let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
        let s = tree.size();
        let k = (size as f32 / s.width()).min(size as f32 / s.height());
        let mut p = Pixmap::new(size, size)?;
        let (dx, dy) = ((size as f32 - s.width() * k) / 2.0, (size as f32 - s.height() * k) / 2.0);
        resvg::render(&tree, Transform::from_scale(k, k).post_translate(dx, dy), &mut p.as_mut());
        p
    } else {
        let png = Pixmap::decode_png(&data).ok()?;
        let k = (size as f32 / png.width() as f32).min(size as f32 / png.height() as f32);
        let (w, h) = (png.width() as f32 * k, png.height() as f32 * k);
        let paint = PixmapPaint { quality: resvg::tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        out.draw_pixmap(
            0, 0, png.as_ref(), &paint,
            Transform::from_scale(k, k).post_translate((size as f32 - w) / 2.0, (size as f32 - h) / 2.0),
            None,
        );
        out
    };
    Some(ColorImage::from_rgba_premultiplied([size as usize; 2], src.data()))
}

/// Nerd-font glyph shown while (or instead of) an icon; table from scratchpad.sh.
pub fn fallback_glyph(app_id: &str) -> &'static str {
    let id = app_id.to_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| id.contains(k));
    if has(&["firefox", "librewolf", "zen"]) {
        "\u{f0239}"
    } else if has(&["chrom"]) {
        "\u{f268}"
    } else if has(&["foot", "kitty", "alacritty", "ghostty", "wezterm", "terminal"]) {
        "\u{f120}"
    } else if has(&["code", "codium"]) {
        "\u{f0a1e}"
    } else if has(&["thunar", "nautilus", "nemo", "dolphin", "files"]) {
        "\u{f024b}"
    } else {
        "\u{f08c6}"
    }
}

pub const SIZE: u32 = 24;
/// The preview popup's icon, shown until (or instead of) a thumbnail.
pub const BIG: u32 = crate::wl::PREVIEW_ICON;

/// Resolves and rasterises icons off the UI thread; one request per app_id (cached).
pub fn spawn_loader(rx: mpsc::Receiver<String>, tx: Sender<Update>) {
    std::thread::spawn(move || {
        let home = std::env::var("HOME").unwrap_or_default();
        let apps = [format!("{home}/.local/share/applications"), "/usr/share/applications".into()].map(PathBuf::from);
        let roots = [format!("{home}/.local/share/icons"), "/usr/share/icons".into()].map(PathBuf::from);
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

    // 1x1 red PNG
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1,
        8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf,
        0xc0, 0xf0, 0x1f, 0, 0x05, 0, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae,
        0x42, 0x60, 0x82,
    ];
    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="red"/></svg>"#;

    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn tree(tag: &str) -> Tree {
        let t = std::env::temp_dir().join(format!("sb-icons-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(t.join("apps")).unwrap();
        fs::create_dir_all(t.join("icons/hicolor/48x48/apps")).unwrap();
        fs::write(t.join("apps/firefox.desktop"), "[Desktop Entry]\nName=Firefox\nIcon=firefox\n").unwrap();
        fs::write(t.join("apps/org.foo.Bar.desktop"), "[Desktop Entry]\nIcon=bar\nStartupWMClass=bar\n").unwrap();
        fs::write(t.join("icons/hicolor/48x48/apps/firefox.png"), PNG).unwrap();
        Tree(t)
    }

    #[test]
    fn desktop_by_filename() {
        let t = tree("fn");
        assert_eq!(find_desktop("Firefox", &[t.0.join("apps")]), Some(t.0.join("apps/firefox.desktop")));
    }

    #[test]
    fn desktop_by_wmclass() {
        let t = tree("wm");
        assert_eq!(find_desktop("Bar", &[t.0.join("apps")]), Some(t.0.join("apps/org.foo.Bar.desktop")));
    }

    #[test]
    fn icon_name_from_entry() {
        assert_eq!(icon_name("[Desktop Action x]\nIcon=no\n[Desktop Entry]\nIcon=firefox\n"), Some("firefox".into()));
        assert_eq!(icon_name("[Desktop Entry]\nName=x\n"), None);
    }

    #[test]
    fn icon_found_in_hicolor() {
        let t = tree("hi");
        let got = find_icon("firefox", &[t.0.join("icons")], &["breeze", "hicolor"], 24);
        assert_eq!(got, Some(t.0.join("icons/hicolor/48x48/apps/firefox.png")));
    }

    #[test]
    fn icon_found_in_breeze_status_context() {
        let t = tree("ctx");
        let dir = t.0.join("icons/breeze/status/22");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("nm-signal-75.svg"), SVG).unwrap();
        let got = find_icon("nm-signal-75", &[t.0.join("icons")], &["breeze", "hicolor"], 24);
        assert_eq!(got, Some(dir.join("nm-signal-75.svg")));
    }

    #[test]
    fn missing_icon_none() {
        let t = tree("miss");
        assert_eq!(find_icon("nope-xyz", &[t.0.join("icons")], &["hicolor"], 24), None);
    }

    #[test]
    fn load_png_resizes_to_24() {
        let t = tree("png");
        let img = load(&t.0.join("icons/hicolor/48x48/apps/firefox.png"), 24).unwrap();
        assert_eq!(img.resolution(), [24, 24]);
    }

    #[test]
    fn load_svg() {
        let t = tree("svg");
        let p = t.0.join("a.svg");
        fs::write(&p, SVG).unwrap();
        assert_eq!(load(&p, 24).unwrap().resolution(), [24, 24]);
    }

    #[test]
    fn broken_svg_is_none() {
        let t = tree("bad");
        let p = t.0.join("a.svg");
        fs::write(&p, "<svg").unwrap();
        assert!(load(&p, 24).is_none());
    }

    #[test]
    fn fallback_table() {
        assert_eq!(fallback_glyph("Firefox"), "\u{f0239}");
        assert_eq!(fallback_glyph("chromium"), "\u{f268}");
        assert_eq!(fallback_glyph("foot"), "\u{f120}");
        assert_eq!(fallback_glyph("code-oss"), "\u{f0a1e}");
        assert_eq!(fallback_glyph("Thunar"), "\u{f024b}");
        assert_eq!(fallback_glyph("zzz"), "\u{f08c6}");
    }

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

    #[test]
    #[ignore]
    fn live_icons_resolve() {
        let home = std::env::var("HOME").unwrap();
        let apps = [PathBuf::from(format!("{home}/.local/share/applications")), "/usr/share/applications".into()];
        let roots = [PathBuf::from(format!("{home}/.local/share/icons")), "/usr/share/icons".into()];
        for id in ["firefox", "signal", "herdr-app"] {
            let d = find_desktop(id, &apps).unwrap_or_else(|| panic!("no desktop for {id}"));
            let n = icon_name(&fs::read_to_string(d).unwrap()).unwrap();
            let p = find_icon(&n, &roots, &["breeze", "hicolor"], 24).unwrap_or_else(|| panic!("no icon {n}"));
            assert!(p.exists());
            assert!(load(&p, 24).is_some(), "{p:?} failed to load");
        }
    }
}
