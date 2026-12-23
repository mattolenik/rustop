//! The pictures in messages: read from signal-cli's attachments directory and scaled down
//! off the UI thread, then held as textures while their conversation is open.

use eframe::egui::{self, ColorImage, TextureHandle};
use signal_panel::daemon::attachments_dir;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};

pub enum Pic {
    Loading,
    Ready(TextureHandle),
    /// No file (signald deleted it, or it came before pictures were downloaded) or not a
    /// picture that can be read.
    Failed,
}

pub struct Pics {
    /// By file name.
    cache: HashMap<String, Pic>,
    tx: Sender<String>,
    rx: Receiver<(String, Option<ColorImage>)>,
}

impl Pics {
    /// `max` is the largest a picture gets, in pixels: bigger ones are scaled down to fit.
    pub fn new(ctx: egui::Context, max: [u32; 2]) -> Pics {
        let (tx, names) = std::sync::mpsc::channel::<String>();
        let (done, rx) = std::sync::mpsc::channel();
        let dir = attachments_dir();
        std::thread::spawn(move || {
            for name in names {
                // A sender chooses these bytes: a decoder that panics on them costs one picture.
                let image = std::panic::catch_unwind(|| decode(&dir.join(&name), max)).ok().flatten();
                if done.send((name, image)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Pics { cache: HashMap::new(), tx, rx }
    }

    /// Takes in what has been decoded since the last frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        for (name, image) in self.rx.try_iter() {
            // Only what is still waited for: the conversation may have been left meanwhile.
            if let Some(pic @ Pic::Loading) = self.cache.get_mut(&name) {
                *pic = match image {
                    Some(image) => Pic::Ready(ctx.load_texture(&name, image, egui::TextureOptions::LINEAR)),
                    None => Pic::Failed,
                };
            }
        }
    }

    /// A picture as it stands, without asking for it.
    pub fn peek(&self, name: &str) -> Option<&Pic> {
        self.cache.get(name)
    }

    /// A picture that is on screen: decoding starts with the first call.
    pub fn get(&mut self, name: &str) -> &Pic {
        if !self.cache.contains_key(name) {
            let _ = self.tx.send(name.to_owned());
        }
        self.cache.entry(name.to_owned()).or_insert(Pic::Loading)
    }

    /// Frees the textures.
    // shortcut: every picture scrolled past in the open conversation stays in memory until
    // it is left (about 1 MB each at most); drop the ones far off screen if that adds up.
    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

pub fn path(name: &str) -> PathBuf {
    attachments_dir().join(name)
}

fn decode(path: &Path, max: [u32; 2]) -> Option<ColorImage> {
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    // A small file can claim to be a huge picture.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let mut picture = reader.decode().ok()?;
    if picture.width() > max[0] || picture.height() > max[1] {
        picture = picture.thumbnail(max[0], max[1]);
    }
    let rgba = picture.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_scales_down_only() {
        let dir = std::env::temp_dir().join(format!("signal-panel-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The name says nothing: signal-cli takes the extension from the sender.
        let (wide, small, junk) = (dir.join("wide.jpg"), dir.join("small"), dir.join("junk.png"));
        image::RgbaImage::new(1000, 500).save_with_format(&wide, image::ImageFormat::Png).unwrap();
        image::RgbaImage::new(40, 30).save_with_format(&small, image::ImageFormat::Png).unwrap();
        std::fs::write(&junk, "not a picture").unwrap();

        assert_eq!(decode(&wide, [500, 640]).unwrap().resolution(), [500, 250]);
        assert_eq!(decode(&small, [500, 640]).unwrap().resolution(), [40, 30]);
        assert!(decode(&junk, [500, 640]).is_none());
        assert!(decode(&dir.join("missing.png"), [500, 640]).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
