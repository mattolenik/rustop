//! Emoji in colour, from the system's Noto Color Emoji, wherever egui draws text. What it lacks, and everything
//! where it isn't installed, is drawn from egui's own fonts in one colour, as in a program that doesn't ask for this.

use crate::fonts::bytes;
use egui::epaint::text::{FontPriority, GlyphBitmap, GlyphRasterizer, GlyphRasterizerRequest, RasterizedGlyph, has_emoji_presentation};
use egui::{Color32, ColorImage, Context};
use harfrust::font::{Blob, glyph::bitmap::{BitmapGlyph, Pixels}};
use harfrust::{Buffer, Font, GlyphId, ShapeOptions, ShaperFont, shape};
use image::imageops::{FilterType, resize};
use std::path::Path;
use std::sync::OnceLock;

const FONT_PATH: &str = "/usr/share/fonts/noto/NotoColorEmoji.ttf";

fn font() -> Option<&'static Font> {
    static FONT: OnceLock<Option<Font>> = OnceLock::new();
    FONT.get_or_init(|| Font::new(Blob::from(bytes(Path::new(FONT_PATH))?), 0)).as_ref()
}

/// The font's picture of an emoji, which may be several characters joined into one.
fn picture(emoji: &str) -> Option<BitmapGlyph<'static>> {
    // Digits and signs such as ✔ are text unless they are marked as emoji.
    if !has_emoji_presentation(emoji) {
        return None;
    }
    let font = font()?;
    let mut buffer = Buffer::new();
    // The font joins emoji without the mark, and has no glyph for it.
    buffer.push_str(&emoji.replace('\u{fe0f}', ""));
    buffer.guess_segment_properties();
    shape(&ShaperFont::new(font), &mut buffer, ShapeOptions::new()).ok()?;
    // More than one glyph is a sequence this font doesn't know.
    let [glyph] = buffer.glyph_infos() else { return None };
    font.bitmap_strikes().select_bitmap(GlyphId::new(glyph.glyph_id), None).filter(|picture| matches!(picture.pixels(), Pixels::Png(_)))
}

/// Whether an emoji is drawn in colour once [`colour_emoji`] is on. egui's `has_glyph` doesn't know of these.
pub fn draws(emoji: &str) -> bool {
    picture(emoji).is_some()
}

fn rasterize(request: &GlyphRasterizerRequest<'_>) -> Option<RasterizedGlyph> {
    let picture = picture(request.cluster)?;
    let Pixels::Png(png) = picture.pixels() else { return None };
    let mut pixels = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
    // Scaled with its alpha multiplied in, or the colour of what is see-through would show at the edges.
    for p in pixels.pixels_mut() {
        p.0 = Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]).to_array();
    }
    let scale = request.font_size_px / f32::from(picture.ppem());
    let side = |pixels: u32| (pixels as f32 * scale).round().max(1.0) as u32;
    let scaled = resize(&pixels, side(pixels.width()), side(pixels.height()), FilterType::Triangle);
    let colours = scaled.pixels().map(|p| Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3])).collect();
    Some(RasterizedGlyph {
        bitmap: GlyphBitmap {
            image: ColorImage::new([scaled.width() as usize, scaled.height() as usize], colours),
            offset_px: (egui::vec2(picture.inner_x_bearing() as f32, -picture.inner_y_bearing() as f32) * scale).round(),
            is_color: true,
        },
        advance_px: picture.h_advance().unwrap_or(picture.width()) as f32 * scale,
    })
}

/// Has egui draw emoji in colour. Call it once; the font is opened when the first emoji is drawn.
pub fn colour_emoji(ctx: &Context) {
    ctx.add_glyph_rasterizer(GlyphRasterizer::new("rustop_common::colour_emoji", rasterize).with_priority(FontPriority::Highest));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_stays_text() {
        for text in ["a", "1", "#", "✔", "❤", "☺", "❤\u{fe0e}"] {
            assert!(!draws(text), "{text}");
        }
    }

    #[test]
    fn emoji_have_a_picture() {
        // Nothing to check where the font isn't installed.
        if font().is_none() {
            return;
        }
        for emoji in ["👍", "❤️", "❤️‍🔥", "👍🏽", "🇨🇦", "1️⃣", "👨‍👩‍👧", "🫠"] {
            assert!(draws(emoji), "{emoji}");
        }
        let request = GlyphRasterizerRequest { cluster: "❤️‍🔥", family: &egui::FontFamily::Proportional, font_size_px: 26.0, subpixel_offset_px: 0.0 };
        let drawn = rasterize(&request).unwrap();
        let [width, height] = drawn.bitmap.image.resolution();
        assert!((26..=36).contains(&width) && (26..=36).contains(&height), "{width}x{height}");
        assert!(drawn.bitmap.image.pixels().iter().any(|p| p.r() > 200 && p.b() < 100), "red or orange");
        assert!(drawn.bitmap.offset_px.y < 0.0 && drawn.advance_px >= 26.0);
    }

    #[cfg(feature = "emoji")]
    #[test]
    #[ignore = "depends on how new the installed font is"]
    fn every_emoji_has_a_picture() {
        let missing: Vec<&str> = crate::emoji::search("", &|_| 0).into_iter().map(|(e, _)| e).filter(|e| !draws(e)).collect();
        assert_eq!(missing, Vec::<&str>::new());
    }
}
