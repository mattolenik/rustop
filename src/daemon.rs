//! The resident daemon; later tasks add the Daemon struct and more messages.
use egui::ColorImage;

#[derive(Debug, PartialEq)]
pub enum Msg {
    /// Icon name or path, then its 24 px and 96 px renderings.
    Icon(String, Option<ColorImage>, Option<ColorImage>),
}
