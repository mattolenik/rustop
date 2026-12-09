//! The resident daemon; later tasks add the Daemon struct and more messages.
use crate::{apps, ctl, windows};
use egui::ColorImage;
use std::path::PathBuf;

#[derive(Debug, PartialEq)]
pub enum Msg {
    /// Icon name or path, then its 24 px and 96 px renderings.
    Icon(String, Option<ColorImage>, Option<ColorImage>),
    Sway(windows::Snapshot),
    SwayGone,
    Apps(Vec<apps::App>),
    /// A PATH directory and the executable names now in it.
    CommandsDir(PathBuf, Vec<String>),
    Ctl(ctl::Cmd),
}
