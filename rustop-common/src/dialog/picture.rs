//! Picture files: svg, png, jpg, webp and gif (its first frame).

use crate::icons;
use egui::{Color32, ColorImage, Vec2};
use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};
use std::path::Path;

/// Of the file, and of the picture in memory.
const LARGEST: u64 = 64 << 20;
const DECODED: u64 = 256 << 20;

/// The picture, scaled down to `max_side`, never up; an svg is drawn into a square of that size.
/// Slow: call it on a thread.
pub fn load(path: &Path, max_side: u32) -> Result<ColorImage, String> {
    check(path)?;
    if is_svg(path) {
        return icons::load(path, max_side).ok_or_else(|| unreadable(path, "not an svg picture"));
    }
    let mut decoder = decoder(path)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| unreadable(path, e))?;
    if image.width().max(image.height()) > max_side {
        image = image.thumbnail(max_side, max_side);
    }
    image.apply_orientation(orientation);
    let image = image.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let pixels = image.pixels().map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])).collect();
    Ok(ColorImage::new(size, pixels))
}

/// The width and height `load` will give, to within a pixel: reads only the start of the file.
pub fn size(path: &Path, max_side: u32) -> Result<[f32; 2], String> {
    check(path)?;
    if is_svg(path) {
        return Ok([max_side as f32; 2]);
    }
    let mut decoder = decoder(path)?;
    let (w, h) = decoder.dimensions();
    let scale = (max_side as f32 / w.max(h).max(1) as f32).min(1.0);
    let (w, h) = (w as f32 * scale, h as f32 * scale);
    use Orientation::*;
    let turned = matches!(decoder.orientation(), Ok(Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH));
    Ok(if turned { [h, w] } else { [w, h] })
}

/// The size to draw a picture of `size` at: all of it within `most`, and never larger than it is.
pub fn fit(size: Vec2, most: Vec2) -> Vec2 {
    size * (most / size.max(Vec2::splat(1.0))).min_elem().min(1.0)
}

/// As `icons::load` tells them apart.
fn is_svg(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "svg")
}

fn unreadable(path: &Path, why: impl std::fmt::Display) -> String {
    format!("{}: {why}", path.display())
}

/// Reading a pipe or a device could go on for ever.
fn check(path: &Path) -> Result<(), String> {
    let file = std::fs::metadata(path).map_err(|e| unreadable(path, e))?;
    if !file.is_file() {
        return Err(unreadable(path, "not a file"));
    }
    if file.len() > LARGEST {
        return Err(unreadable(path, "larger than 64 MiB"));
    }
    Ok(())
}

/// Refuses a picture that is too large before memory is reserved for it: that failing would end
/// the program, and a file of a few bytes can claim any size.
fn decoder(path: &Path) -> Result<impl ImageDecoder, String> {
    let reader = ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| unreadable(path, e))?;
    let decoder = reader.into_decoder().map_err(|e| unreadable(path, e))?;
    if decoder.total_bytes() > DECODED {
        let (w, h) = decoder.dimensions();
        return Err(unreadable(path, format!("too large: {w} × {h} pixels")));
    }
    Ok(decoder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_picture_fits_whole_and_never_grows() {
        let fit = |w, h| fit(egui::vec2(w, h), egui::vec2(100.0, 50.0));
        assert_eq!([fit(200.0, 50.0), fit(100.0, 200.0), fit(10.0, 5.0), fit(0.0, 0.0)], [[100.0, 25.0], [25.0, 50.0], [10.0, 5.0], [0.0, 0.0]].map(egui::Vec2::from));
    }

    #[test]
    fn pictures_are_scaled_down_only() {
        let dir = Dir(std::env::temp_dir().join(format!("rustop-common-picture-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let file = |name: &str| dir.0.join(name);
        let red = image::RgbImage::from_pixel(200, 50, image::Rgb([255, 0, 0]));
        for name in ["a.png", "a.jpg", "a.webp", "a.gif"] {
            red.save(file(name)).unwrap();
            let small = load(&file(name), 100).unwrap();
            assert_eq!(small.resolution(), [100, 25], "{name}");
            assert!(small.pixels()[0].r() > 240 && small.pixels()[0].g() < 15, "{name}");
            assert_eq!(size(&file(name), 100), Ok([100.0, 25.0]), "{name}");
            assert_eq!(load(&file(name), 1000).unwrap().resolution(), [200, 50], "{name}");
        }
        std::fs::write(file("a.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="red"/></svg>"#).unwrap();
        assert_eq!(load(&file("a.svg"), 40).unwrap().resolution(), [40, 40]);

        std::fs::write(file("bad.png"), "no picture").unwrap();
        std::fs::File::create(file("big.png")).unwrap().set_len(LARGEST + 1).unwrap();
        std::fs::write(file("huge.png"), claims_200000_a_side()).unwrap();
        for f in [|p: &Path| load(p, 10).map(drop), |p: &Path| size(p, 10).map(drop)] {
            let error = f(&file("huge.png")).unwrap_err();
            assert!(error.ends_with("too large: 200000 × 200000 pixels"), "{error}");
        }
        for bad in ["bad.png", "big.png", "missing.png", "."] {
            assert!(load(&file(bad), 10).is_err() && size(&file(bad), 10).is_err(), "{bad}");
        }
    }

    /// A PNG of 69 bytes: an IHDR, a short IDAT and an IEND.
    fn claims_200000_a_side() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |name: &[u8], data: &[u8]| {
            let body = [name, data].concat();
            let crc = body.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())));
            png.extend((data.len() as u32).to_be_bytes());
            png.extend(body);
            png.extend((!crc).to_be_bytes());
        };
        let side = 200_000u32.to_be_bytes();
        chunk(b"IHDR", &[&side[..], &side, &[8, 6, 0, 0, 0]].concat());
        chunk(b"IDAT", &[0x78, 0x9c, 0x63, 0, 0, 0, 0, 0xff, 0xff, 0, 1, 0]);
        chunk(b"IEND", &[]);
        png
    }
}
