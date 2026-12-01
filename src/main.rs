#![allow(dead_code)]
mod actions;
mod clock;
mod lock;
mod model;
mod net;
mod sway;
mod sys;
mod theme;
mod volume;
#[cfg(test)]
mod test_util;

use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let Some(_lock) = lock::acquire(&dir.join("statusbar.lock"))? else {
        return Ok(());
    };
    println!("statusbar: scaffold");
    Ok(())
}
