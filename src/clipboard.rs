//! Clipboard contents: what is copied and recorded.
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum ClipData {
    Text(String),
    Png(Arc<[u8]>),
}
