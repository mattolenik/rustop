//! App icon lookup (desktop file -> icon name -> file) and rasterising.
use egui::ColorImage;
use resvg::tiny_skia::{Pixmap, PixmapPaint, Transform};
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

pub fn app_name(desktop: &str) -> Option<String> {
    entry_value(desktop, "Name").filter(|s| !s.is_empty())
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
/// Which folders of a theme are searched.
#[derive(Clone, Copy, PartialEq)]
enum Context {
    /// Every context: tray icons live in status/, panel/ and the like.
    Any,
    /// Only apps/: an app's own icon, never an action or status icon of the same name.
    Apps,
}

fn theme_candidates(theme_dir: &Path, name: &str, context: Context) -> Vec<(u32, PathBuf)> {
    // Layouts: <theme>/<size>/<context> (hicolor: 48x48/apps), <theme>/<context>/<size> (breeze: apps/48).
    let mut dirs = Vec::new();
    for top in fs::read_dir(theme_dir).into_iter().flatten().flatten() {
        let t = top.file_name().to_string_lossy().into_owned();
        if context == Context::Apps {
            if t == "apps" {
                for sz in fs::read_dir(top.path()).into_iter().flatten().flatten() {
                    dirs.push((sz.file_name().to_string_lossy().into_owned(), sz.path()));
                }
            } else {
                dirs.push((t, top.path().join("apps")));
            }
            continue;
        }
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

/// The icon themes to look in for a light or a dark fill, for `find_icon`. Breeze's icons are lines of one colour,
/// light in breeze-dark and dark in breeze: the set that shows on the fill comes first, then the other, then what
/// other programs bring.
pub fn themes(dark: bool) -> [&'static str; 3] {
    if dark { ["breeze-dark", "breeze", "hicolor"] } else { ["breeze", "breeze-dark", "hicolor"] }
}

/// The file of icon `name` (or `name` itself if it is a path) in the first of `themes` that
/// has it in any context, at the smallest size that is at least `size`.
pub fn find_icon(name: &str, roots: &[PathBuf], themes: &[&str], size: u32) -> Option<PathBuf> {
    find(name, roots, themes, size, Context::Any)
}

/// [`find_icon`], looking only in the themes' apps folders.
pub fn find_app_icon(name: &str, roots: &[PathBuf], themes: &[&str], size: u32) -> Option<PathBuf> {
    find(name, roots, themes, size, Context::Apps)
}

fn find(name: &str, roots: &[PathBuf], themes: &[&str], size: u32, context: Context) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Path::new(name).is_file().then(|| PathBuf::from(name));
    }
    for theme in themes {
        let cands: Vec<_> = roots
            .iter()
            .flat_map(|r| theme_candidates(&r.join(theme), name, context))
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

/// The largest file that is read as a picture.
pub const LARGEST: u64 = 64 << 20;

/// Whether a file is read as an SVG: by its ending, in whatever capitals (`LOGO.SVG`).
pub fn is_svg(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("svg"))
}

/// The most pixels of a PNG that is decoded: 64 megapixels, as `dialog::picture` takes of any picture. Not so many a
/// side: a program may name a whole screenshot as its notification's icon, and a screen is wide.
pub const MOST_PIXELS: u64 = 64 << 20;

/// Width and height from a PNG's IHDR chunk.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        return None;
    }
    let n = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap_or_default());
    Some((n(16), n(20)))
}

/// Rasterise an SVG or PNG into a `size`x`size` image, scaled to fit. Only a plain file of a sane size: the path can
/// be one that a desktop file or another program names, and a pipe never answers. A PNG of at most `MOST_PIXELS`:
/// it is decoded whole, at the size its first bytes claim, and memory that is not to be had ends the program.
pub fn load(path: &Path, size: u32) -> Option<ColorImage> {
    fs::metadata(path).ok().filter(|file| file.is_file() && file.len() <= LARGEST)?;
    let data = fs::read(path).ok()?;
    let mut out = Pixmap::new(size, size)?;
    let src = if is_svg(path) {
        // Packed (svgz), usvg would unpack it to whatever size: megabytes become gigabytes. No icon is packed.
        if data.starts_with(&[0x1f, 0x8b]) {
            return None;
        }
        // A file that the picture names (`<image href="/dev/zero">`) is not read: it could be a pipe, or anything of
        // any size, and looking at a picture is not to read what it says. One that is in it (`data:`) is drawn.
        let mut options = resvg::usvg::Options::default();
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = resvg::usvg::Tree::from_data(&data, &options).ok()?;
        let s = tree.size();
        let k = (size as f32 / s.width()).min(size as f32 / s.height());
        let mut p = Pixmap::new(size, size)?;
        let (dx, dy) = ((size as f32 - s.width() * k) / 2.0, (size as f32 - s.height() * k) / 2.0);
        resvg::render(&tree, Transform::from_scale(k, k).post_translate(dx, dy), &mut p.as_mut());
        p
    } else {
        png_size(&data).filter(|(w, h)| u64::from(*w) * u64::from(*h) <= MOST_PIXELS)?;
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

/// `sub` in the user's data folder, then in the system's: `system` is `$XDG_DATA_DIRS`, Flatpak's among them.
/// The system's own folder is there whatever the environment says.
fn in_data_dirs(own: PathBuf, system: Option<String>, sub: &str) -> Vec<PathBuf> {
    let system = system.filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs: Vec<PathBuf> = std::iter::once(own).chain(system.split(':').filter(|s| !s.is_empty()).map(PathBuf::from)).map(|d| d.join(sub)).collect();
    let usr = Path::new("/usr/share").join(sub);
    if !dirs.contains(&usr) {
        dirs.push(usr);
    }
    dirs
}

/// The folders that `sub` is looked for in: the user's own first, then the system's.
pub fn data_dirs(sub: &str) -> Vec<PathBuf> {
    in_data_dirs(crate::data_dir(), std::env::var("XDG_DATA_DIRS").ok(), sub)
}

/// Where desktop files live.
pub fn app_dirs() -> Vec<PathBuf> {
    data_dirs("applications")
}

/// Where icon themes live.
pub fn icon_roots() -> Vec<PathBuf> {
    data_dirs("icons")
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let t = std::env::temp_dir().join(format!("rustop-common-icons-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(t.join("apps")).unwrap();
        fs::create_dir_all(t.join("icons/hicolor/48x48/apps")).unwrap();
        fs::write(t.join("apps/firefox.desktop"), "[Desktop Entry]\nName=Firefox\nIcon=firefox\n").unwrap();
        fs::write(t.join("apps/org.foo.Bar.desktop"), "[Desktop Entry]\nIcon=bar\nStartupWMClass=bar\n").unwrap();
        fs::write(t.join("icons/hicolor/48x48/apps/firefox.png"), PNG).unwrap();
        Tree(t)
    }

    #[test]
    fn a_light_fill_takes_breeze_s_dark_icons_first() {
        assert_eq!((themes(false), themes(true)), (["breeze", "breeze-dark", "hicolor"], ["breeze-dark", "breeze", "hicolor"]));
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
        assert_eq!(app_name("[Desktop Action x]\nName=no\n[Desktop Entry]\nName[de]=nein\nName=Firefox\n"), Some("Firefox".into()));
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
        assert_eq!(find_app_icon("nm-signal-75", &[t.0.join("icons")], &["breeze", "hicolor"], 24), None);
        // An app's own icon is found either way.
        let app = Some(t.0.join("icons/hicolor/48x48/apps/firefox.png"));
        assert_eq!(find_app_icon("firefox", &[t.0.join("icons")], &["breeze", "hicolor"], 24), app);
        assert_eq!(find_icon("firefox", &[t.0.join("icons")], &["breeze", "hicolor"], 24), app);
    }

    #[test]
    fn the_data_folders() {
        let dirs = |system: Option<&str>| in_data_dirs("/home/m/share".into(), system.map(Into::into), "icons").iter().map(|d| d.display().to_string()).collect::<Vec<_>>();
        assert_eq!(dirs(Some("/flatpak/share/::/usr/share")), ["/home/m/share/icons", "/flatpak/share/icons", "/usr/share/icons"]);
        for none in [None, Some("")] {
            assert_eq!(dirs(none), ["/home/m/share/icons", "/usr/local/share/icons", "/usr/share/icons"]);
        }
        // The system's own is there whatever the environment says, for every kind of folder.
        assert_eq!(dirs(Some("/flatpak/share")), ["/home/m/share/icons", "/flatpak/share/icons", "/usr/share/icons"]);
        assert!(icon_roots().contains(&"/usr/share/icons".into()) && app_dirs().contains(&"/usr/share/applications".into()));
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
        // By its ending, in whatever capitals.
        for name in ["a.svg", "LOGO.SVG", "b.Svg"] {
            let p = t.0.join(name);
            fs::write(&p, SVG).unwrap();
            assert_eq!(load(&p, 24).unwrap().resolution(), [24, 24], "{name}");
        }
    }

    /// The checksum of a PNG's chunk and of a gzip's data.
    fn crc(bytes: &[u8]) -> u32 {
        let step = |crc: u32, _| (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        !bytes.iter().fold(!0, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), step))
    }

    /// Bytes as deflate has them when nothing is packed: in blocks of what one holds, the last marked so.
    fn stored(raw: &[u8]) -> Vec<u8> {
        let blocks: Vec<&[u8]> = if raw.is_empty() { vec![raw] } else { raw.chunks(0xffff).collect() };
        let block = |(i, piece): (usize, &&[u8])| {
            let len = piece.len() as u16;
            [&[u8::from(i + 1 == blocks.len())][..], &len.to_le_bytes(), &(!len).to_le_bytes(), piece].concat()
        };
        blocks.iter().enumerate().flat_map(block).collect()
    }

    /// A black PNG that says it is `w` by `h`, with so many `rows` of pixels in it.
    fn png(w: u32, h: u32, rows: u32) -> Vec<u8> {
        let chunk = |kind: &[u8; 4], data: &[u8]| {
            let body = [kind, data].concat();
            [&(data.len() as u32).to_be_bytes()[..], &body, &crc(&body).to_be_bytes()].concat()
        };
        let raw = vec![0; (rows * (w + 1)) as usize];
        // (Of zeros, zlib's own checksum is how many there are, above a one.)
        let packed = [&[0x78, 1][..], &stored(&raw), &((raw.len() as u32 % 65521) << 16 | 1).to_be_bytes()].concat();
        let head = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 0, 0, 0, 0]].concat();
        [b"\x89PNG\r\n\x1a\n".to_vec(), chunk(b"IHDR", &head), chunk(b"IDAT", &packed), chunk(b"IEND", &[])].concat()
    }

    #[test]
    fn a_png_is_decoded_only_if_its_pixels_are_not_too_many() {
        let t = tree("claims");
        let path = t.0.join("a.png");
        // A screenshot of a wide screen is a picture like any other, as a notification shows it: the pixels count,
        // not a side. What only claims its size is refused before anything is set aside for it.
        for (w, h, rows, loads) in [(5120, 1440, 1440, true), (8193, 8192, 0, false), (30_000, 30_000, 0, false), (200_000, 200_000, 0, false)] {
            fs::write(&path, png(w, h, rows)).unwrap();
            assert_eq!(load(&path, 8).is_some(), loads, "{w} by {h}");
        }
    }

    #[test]
    fn a_packed_svg_is_not_unpacked() {
        let t = tree("gzip");
        let path = t.0.join("a.svg");
        // As `gzip` writes it: usvg would unpack it, to whatever size.
        let packed = [&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3][..], &stored(SVG.as_bytes()), &crc(SVG.as_bytes()).to_le_bytes(), &(SVG.len() as u32).to_le_bytes()].concat();
        assert!(resvg::usvg::Tree::from_data(&packed, &resvg::usvg::Options::default()).is_ok(), "the test's own packing");
        fs::write(&path, packed).unwrap();
        assert!(load(&path, 8).is_none());
    }

    /// `load` on a thread: what would never come back fails the test instead of holding it.
    fn loaded(path: PathBuf) -> Option<ColorImage> {
        let (done, loaded) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(load(&path, 8)));
        loaded.recv_timeout(std::time::Duration::from_secs(10)).expect("it reads what never ends")
    }

    #[test]
    fn an_svg_has_nothing_read_that_it_names() {
        let t = tree("href");
        let pipe = t.0.join("pipe");
        let c = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: a C string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let picture = |href: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image width="8" height="8" href="{href}"/></svg>"#);
        // A pipe never answers and /dev/zero never ends. (The pipe first: were it read, the test would fail there, and
        // not go on to fill the memory.)
        for href in [pipe.to_str().unwrap(), "/dev/zero"] {
            let path = t.0.join("names.svg");
            fs::write(&path, picture(href)).unwrap();
            assert!(loaded(path).unwrap().as_raw().as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0), "{href}");
        }
        // A picture that is in the file itself is drawn.
        let inner = SVG.replace('<', "%3C").replace('>', "%3E").replace('"', "'");
        let path = t.0.join("holds.svg");
        fs::write(&path, picture(&format!("data:image/svg+xml,{inner}"))).unwrap();
        assert!(loaded(path).unwrap().as_raw().as_chunks::<4>().0.iter().all(|pixel| *pixel == [255, 0, 0, 255]));
        // Nor is an icon read that is no plain file, whatever named it.
        assert!(loaded(pipe).is_none());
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
    #[ignore]
    fn live_icons_resolve() {
        let (apps, roots) = (app_dirs(), icon_roots());
        for id in ["firefox", "signal", "herdr-app"] {
            let d = find_desktop(id, &apps).unwrap_or_else(|| panic!("no desktop for {id}"));
            let n = icon_name(&fs::read_to_string(d).unwrap()).unwrap();
            let p = find_icon(&n, &roots, &["breeze", "hicolor"], 24).unwrap_or_else(|| panic!("no icon {n}"));
            assert!(p.exists());
            assert!(load(&p, 24).is_some(), "{p:?} failed to load");
        }
    }
}
