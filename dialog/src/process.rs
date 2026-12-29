//! What each front-end needs of the process it runs in.

use chrono::Datelike;
use std::io::Write;

/// To stderr, as it is. Whoever reads it may be gone.
pub fn complain(text: &str) {
    let _ = std::io::stderr().write_all(text.as_bytes());
}

/// To stdout. Whoever reads it may be gone.
pub fn print(bytes: &[u8]) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(bytes).and_then(|()| stdout.flush());
}

pub fn today() -> (i32, u32, u32) {
    let now = chrono::Local::now();
    (now.year(), now.month(), now.day())
}
