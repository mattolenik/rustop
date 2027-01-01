//! The one thread that reads folders and decodes pictures, so the window never waits.

use crate::folder::{self, Listing};
use crate::view;
use eframe::egui::{self, TextureHandle, TextureOptions};
use rustop_common::dialog::picture::{self, Tiles};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};

/// How many thumbnails are kept, and asked for, each side of the picture shown: more than fit
/// across the widest strip. At `THUMB` px a side that is 8 MiB at the most.
pub const KEEP: usize = 64;
/// A thumbnail's longer side in px: the strip's 64 points on a screen scaled by two.
const THUMB: u32 = 128;
/// An svg has no pixels of its own: it is drawn once into a square of this side.
// shortcut: an svg is not drawn again as one zooms in, so it blurs past 100 %; render per zoom if that matters.
const SVG_SIDE: f32 = 2048.0;

/// One picture of the listing numbered `listing`, which every answer names again.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub listing: u64,
    pub index: usize,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    /// A file or a folder to show. Whatever was asked before it no longer counts.
    Open(PathBuf),
    /// The picture now shown, to zoom into. Only the last one asked for is decoded.
    Full(Item),
    Thumb(Item),
}

pub enum Reply {
    Opened(Result<Listing, String>),
    Full(Item, Result<Picture, String>),
    /// None for a file with no picture in it.
    Thumb(Item, Option<Thumb>),
}

/// A picture ready to draw.
pub struct Picture {
    /// The file's own width and height in px, which 100 % refers to.
    pub size: view::V,
    /// As loaded, which is smaller for a picture over `view::FULL_PIXELS`.
    pub tiles: Tiles,
}

pub struct Thumb {
    /// Of the file, as `Picture::size`: the thumbnail stands in for the picture while that loads.
    pub size: view::V,
    pub texture: TextureHandle,
}

pub fn spawn(ctx: egui::Context) -> (Sender<Req>, Receiver<Reply>) {
    let (req_tx, req_rx) = std::sync::mpsc::channel();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut queue = Queue::default();
        loop {
            // With nothing left to do, sleep until asked; otherwise take only what has come.
            if queue.is_empty() {
                let Ok(req) = req_rx.recv() else { return };
                queue.push(req);
            }
            req_rx.try_iter().for_each(|req| queue.push(req));
            let Some(req) = queue.next() else { continue };
            let reply = match req {
                Req::Open(path) => Reply::Opened(folder::open(&path)),
                Req::Full(item) => {
                    let picture = full(&ctx, &item.path);
                    Reply::Full(item, picture)
                }
                Req::Thumb(item) => {
                    let thumb = thumb(&ctx, &item.path);
                    Reply::Thumb(item, thumb)
                }
            };
            if reply_tx.send(reply).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    (req_tx, reply_rx)
}

/// What is still to do. Of a burst of requests only some are worth the work.
#[derive(Default)]
struct Queue {
    open: Option<PathBuf>,
    full: Option<Item>,
    thumbs: Vec<Item>,
    /// The index of the picture last asked for in full.
    centre: usize,
}

impl Queue {
    fn is_empty(&self) -> bool {
        self.open.is_none() && self.full.is_none() && self.thumbs.is_empty()
    }

    fn push(&mut self, req: Req) {
        match req {
            Req::Open(path) => *self = Queue { open: Some(path), ..Queue::default() },
            Req::Full(item) => {
                // The window forgets the thumbnails this far from the picture shown, by the same rule.
                self.thumbs.retain(|t| t.listing == item.listing && t.index.abs_diff(item.index) <= KEEP);
                self.centre = item.index;
                self.full = Some(item);
            }
            Req::Thumb(item) => self.thumbs.push(item),
        }
    }

    /// The folder first, then the picture shown, then the thumbnails from that one outwards.
    fn next(&mut self) -> Option<Req> {
        if let Some(path) = self.open.take() {
            return Some(Req::Open(path));
        }
        if let Some(item) = self.full.take() {
            return Some(Req::Full(item));
        }
        let nearest = (0..self.thumbs.len()).min_by_key(|i| self.thumbs[*i].index.abs_diff(self.centre))?;
        Some(Req::Thumb(self.thumbs.swap_remove(nearest)))
    }
}

fn own_size(path: &Path) -> Result<view::V, String> {
    if picture::is_svg(path) { Ok([SVG_SIDE; 2]) } else { picture::size(path, u32::MAX) }
}

fn full(ctx: &egui::Context, path: &Path) -> Result<Picture, String> {
    let size = own_size(path)?;
    let image = picture::load(path, view::detail_side(size))?;
    Ok(Picture { size, tiles: Tiles::new(ctx, &image) })
}

fn thumb(ctx: &egui::Context, path: &Path) -> Option<Thumb> {
    let size = own_size(path).ok()?;
    let image = picture::load(path, THUMB).ok()?;
    Some(Thumb { size, texture: ctx.load_texture("thumbnail", image, TextureOptions::LINEAR) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(listing: u64, index: usize) -> Item {
        Item { listing, index, path: PathBuf::from(format!("/p/{index}.png")) }
    }

    fn drain(queue: &mut Queue) -> Vec<Req> {
        std::iter::from_fn(|| queue.next()).collect()
    }

    #[test]
    fn an_svg_has_the_side_it_is_drawn_at_in_whatever_capitals() {
        // (Nothing is read for it: the file need not be there.)
        for name in ["/nowhere/logo.svg", "/nowhere/LOGO.SVG"] {
            assert_eq!(own_size(Path::new(name)), Ok([SVG_SIDE; 2]), "{name}");
        }
    }

    #[test]
    fn only_the_last_picture_asked_for_is_decoded() {
        let mut q = Queue::default();
        assert!(q.is_empty());
        for i in 0..5 {
            q.push(Req::Full(item(1, i)));
        }
        assert_eq!(drain(&mut q), [Req::Full(item(1, 4))]);
        assert!(q.is_empty());
    }

    #[test]
    fn thumbnails_come_after_the_picture_nearest_first() {
        let mut q = Queue::default();
        q.push(Req::Thumb(item(1, 0)));
        q.push(Req::Full(item(1, 5)));
        // Most are asked for after the picture, as the strip is drawn.
        for i in [9, 4, 7, 2] {
            q.push(Req::Thumb(item(1, i)));
        }
        let order: Vec<Req> = [5, 4, 7, 2, 9, 0].into_iter().map(|i| if i == 5 { Req::Full(item(1, i)) } else { Req::Thumb(item(1, i)) }).collect();
        assert_eq!(drain(&mut q), order);
    }

    #[test]
    fn thumbnails_left_far_behind_are_dropped() {
        let mut q = Queue::default();
        for i in [0, 1, 100, 164, 165] {
            q.push(Req::Thumb(item(1, i)));
        }
        q.push(Req::Thumb(item(0, 100))); // of an older listing
        q.push(Req::Full(item(1, 100)));
        assert_eq!(q.thumbs, [item(1, 100), item(1, 164)]);
    }

    #[test]
    fn opening_voids_what_was_asked_before() {
        let mut q = Queue::default();
        q.push(Req::Thumb(item(1, 1)));
        q.push(Req::Full(item(1, 0)));
        q.push(Req::Open("/a".into()));
        q.push(Req::Open("/b".into()));
        q.push(Req::Full(item(1, 3)));
        assert_eq!(drain(&mut q), [Req::Open("/b".into()), Req::Full(item(1, 3))]);
    }
}
