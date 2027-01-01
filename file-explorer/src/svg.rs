//! An SVG that the user merely looks at (a thumbnail, the preview pane, Quick Look) is drawn by a child of the program:
//! a file of a few bytes can ask for work without end or for all the memory there is, and in the program itself that
//! would be the window's. The child is the program, started with `args::DRAWS`: it sets its own limits, reads the one
//! file, writes the pixels to its standard output and ends. Icons of the theme and of applications are the system's
//! files, and stay with `icons::load`.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use eframe::egui::ColorImage;
use rustop_common::dialog::picture;
use rustop_common::{icons, pipe, run};

use crate::args;

/// How much processor time the child may take, and how much memory.
pub const LIMIT: Duration = Duration::from_secs(10);
const MEMORY: u64 = 1 << 30;
/// How long it is waited for: on a busy machine it does not get a processor all the time, and is to be ended by its own
/// limit, which tells that it is the file's fault.
pub const WAIT: Duration = LIMIT.saturating_mul(2);
/// What `load` says where that is not known: the child could not be started, or was stopped while still at it.
pub const UNSURE: &str = "it could not be drawn in time";
/// The most pixels a side that an SVG is drawn at: its pixels, three times over, are well within that memory.
const WIDEST: u32 = 4096;

/// The child's whole work: `path` drawn into a square of `side` pixels, as its side and then its pixels.
pub fn draw(path: &Path, side: u32) -> ! {
    // Before the file is read. Its processor time as well as the time its parent waits; and it leaves no core file.
    for (of, most) in [(libc::RLIMIT_AS, MEMORY), (libc::RLIMIT_CPU, LIMIT.as_secs()), (libc::RLIMIT_CORE, 0)] {
        let limit = libc::rlimit { rlim_cur: most, rlim_max: most };
        // SAFETY: a struct that outlives the call.
        if unsafe { libc::setrlimit(of, &limit) } != 0 {
            std::process::exit(1);
        }
    }
    let written = icons::load(path, side).is_some_and(|image| {
        let mut out = std::io::stdout().lock();
        out.write_all(&side.to_le_bytes()).and_then(|()| out.write_all(image.as_raw())).and_then(|()| out.flush()).is_ok()
    });
    std::process::exit(if written { 0 } else { 1 })
}

/// A picture as `picture::load` gives it; an SVG, which is a square of `side` pixels, by way of the child. Slow: call it on a thread.
pub fn load(path: &Path, side: u32) -> Result<ColorImage, String> {
    if !picture::is_svg(path) {
        return picture::load(path, side);
    }
    drawn(path, side.min(WIDEST)).ok_or(UNSURE)?.ok_or_else(|| format!("{}: it can't be drawn as an svg picture", path.display()))
}

/// None if the child fails, is ended by one of its limits, or says anything but a picture of that size; and None at all
/// if it did not come to an end of its own (`UNSURE`).
fn drawn(path: &Path, side: u32) -> Option<Option<ColorImage>> {
    // The program as it runs, also once its file has been replaced by a newer one.
    let mut command = Command::new("/proc/self/exe");
    command.arg(args::DRAWS).arg(side.to_string()).arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // (Tied to this thread: drawn for a window that is gone, it is for nobody.)
    let mut child = run::tied(&mut command).spawn().ok()?;
    let pixels = 4 * side as usize * side as usize;
    let said = child.stdout.take().and_then(|out| pipe::read_capped(out.into(), 4 + pixels, WAIT.as_millis() as i32));
    let _ = child.kill();
    let _ = child.wait();
    let picture = Some(said?).filter(|said| said.len() == 4 + pixels && said[..4] == side.to_le_bytes());
    Some(picture.map(|said| ColorImage::from_rgba_premultiplied([side as usize; 2], &said[4..])))
}
