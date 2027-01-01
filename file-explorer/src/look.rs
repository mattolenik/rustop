//! What Quick Look shows of a file or folder, read on a thread of its own that ends when it closes.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Vec2};
use rustop_common::dialog::picture::{self, Tiles, fit};

use crate::{svg, thumbs, trash, worker};

/// So much of a text is shown.
pub const TEXT: u64 = 256_000;
/// How often a folder's size is said while it is still being summed.
const EVERY: Duration = Duration::from_millis(100);

/// What to look at.
pub struct Ask {
    pub path: PathBuf,
    /// Its type by its name.
    pub mime: String,
    /// A folder, and no link to one.
    pub folder: bool,
    /// The pixels there are for a picture.
    pub room: Vec2,
}

pub enum Look {
    /// The picture's own size in pixels, and the picture, no larger than there was room for.
    Picture(Vec2, Tiles),
    /// The start of a text, and whether that is not all of it.
    Text(String, bool),
    Folder(Sum),
    /// There is nothing to show but what is known of any file; and what is said of it, if something went wrong.
    Nothing(Option<String>),
}

/// What is in a folder, as far as it has been counted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sum {
    /// Right in it; None until that is known, or if it can't be read. Of several things, how many they are.
    pub items: Option<u64>,
    /// In it and in the folders in it, and the bytes of the files; several things themselves are among them.
    pub all: u64,
    pub bytes: u64,
    /// The folders not gone into: another volume is mounted there, or they can't be read.
    pub left_out: u64,
    pub done: bool,
}

/// The way to the thread. Of what is asked only the last counts, and dropped it ends the work.
// shortcut: a file on a mount that hangs keeps the thread, so nothing more is shown until Quick Look is opened again; give each question a thread if that is met.
pub struct Looker {
    asks: Sender<(u64, Ask)>,
    looks: Receiver<(u64, Look)>,
    last: Arc<AtomicU64>,
}

impl Looker {
    pub fn new(ctx: &egui::Context) -> Looker {
        let (asks, asked) = channel();
        let (found, looks) = channel();
        let last = Arc::new(AtomicU64::new(0));
        let (ctx, of) = (ctx.clone(), last.clone());
        std::thread::spawn(move || serve(&ctx, &asked, &found, &of));
        Looker { asks, looks, last }
    }

    pub fn ask(&self, ask: Ask) {
        let n = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.asks.send((n, ask)); // the thread ends only with this
    }

    /// What has been found since, of the last thing asked for.
    pub fn found(&self) -> Option<Look> {
        let last = self.last.load(Ordering::Relaxed);
        self.looks.try_iter().filter(|(n, _)| *n == last).map(|(_, look)| look).last()
    }
}

impl Drop for Looker {
    fn drop(&mut self) {
        self.last.fetch_add(1, Ordering::Relaxed);
    }
}

fn serve(ctx: &egui::Context, asked: &Receiver<(u64, Ask)>, found: &Sender<(u64, Look)>, last: &AtomicU64) {
    while let Ok(first) = asked.recv() {
        let (n, ask) = asked.try_iter().last().unwrap_or(first);
        let go_on = || last.load(Ordering::Relaxed) == n;
        let say = |look| {
            let _ = found.send((n, look)); // closed meanwhile
            ctx.request_repaint();
        };
        // A picture that makes the decoder panic.
        let work = std::panic::AssertUnwindSafe(|| look(ctx, &ask, &go_on, &say));
        if std::panic::catch_unwind(work).is_err() {
            say(Look::Nothing(Some("It can't be shown: it can't be read".into())));
        }
    }
}

fn look(ctx: &egui::Context, ask: &Ask, go_on: &dyn Fn() -> bool, say: &dyn Fn(Look)) {
    if ask.folder {
        return sum(std::slice::from_ref(&ask.path), go_on, &mut |sum| say(Look::Folder(sum.clone())));
    }
    // Reading a pipe or a device could go on for ever.
    let Some(facts) = fs::metadata(&ask.path).ok().filter(fs::Metadata::is_file) else { return say(Look::Nothing(None)) };
    if thumbs::PICTURES.contains(&ask.mime.as_str()) {
        return match load(ctx, &ask.path, ask.room, go_on) {
            Ok(picture) => picture.into_iter().for_each(say),
            Err(_) if picture::is_svg(&ask.path) => say(Look::Nothing(Some("This picture can't be drawn".into()))),
            // The path is on the screen already.
            Err(e) => say(Look::Nothing(Some(format!("It can't be shown: {}", crate::names::reason(e.strip_prefix(&format!("{}: ", ask.path.display())).unwrap_or(&e)))))),
        };
    }
    say(match worker::text(&ask.path, &ask.mime, TEXT) {
        Some(text) => Look::Text(text, facts.len() > TEXT),
        None => Look::Nothing(None),
    });
}

/// None if it is no longer wanted.
fn load(ctx: &egui::Context, path: &Path, room: Vec2, go_on: &dyn Fn() -> bool) -> Result<Option<Look>, String> {
    let size = Vec2::from(picture::size(path, u32::MAX)?);
    let side = fit(size, room).max_elem().ceil().max(1.0) as u32;
    if !go_on() {
        return Ok(None);
    }
    let image = svg::load(path, side)?;
    Ok(Some(Look::Picture(size, Tiles::new(ctx, &image))))
}

/// Counts what is in a folder, or several things with what is in the folders among them, and says how far it is
/// now and then, and at the end. It follows no link and goes into no other mount than each is on. A file with
/// several names counts once.
pub fn sum(things: &[PathBuf], go_on: &dyn Fn() -> bool, say: &mut dyn FnMut(&Sum)) {
    let several = things.len() as u64;
    let mut sum = if several == 1 { Sum::default() } else { Sum { items: Some(several), all: several, ..Sum::default() } };
    let (mut todo, mut seen, mut said) = (Vec::new(), HashSet::new(), Instant::now());
    let mut bytes = |facts: &fs::Metadata| if facts.nlink() < 2 || seen.insert((facts.dev(), facts.ino())) { facts.len() } else { 0 };
    for thing in things {
        if !go_on() {
            return;
        }
        match thing.symlink_metadata() {
            Ok(facts) if !facts.is_dir() => sum.bytes = sum.bytes.saturating_add(bytes(&facts)),
            // (What is not there can't be read below.)
            _ => todo.push((thing.clone(), trash::mount_at(thing).ok())),
        }
    }
    while let Some((dir, mount)) = todo.pop() {
        let Ok(found) = fs::read_dir(&dir) else {
            sum.left_out += 1;
            continue;
        };
        for entry in found.flatten() {
            if !go_on() {
                return;
            }
            sum.all += 1;
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if mount.is_some() && trash::mount_at(&path).ok() == mount {
                    todo.push((path, mount));
                } else {
                    sum.left_out += 1;
                }
            } else if let Ok(facts) = path.symlink_metadata() {
                // (Files that take no room can say any size: together, more than a number holds.)
                sum.bytes = sum.bytes.saturating_add(bytes(&facts));
            }
            if said.elapsed() >= EVERY {
                said = Instant::now();
                say(&sum);
            }
        }
        // The folder itself is the first.
        sum.items.get_or_insert(sum.all);
    }
    sum.done = true;
    say(&sum);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Dir;
    use crate::trash::tests::{mount, namespace, unmount};
    use std::os::unix::fs::symlink;

    /// A folder of this module's tests.
    fn dir(tag: &str) -> Dir {
        Dir::new(&format!("look-{tag}"))
    }

    fn summed(folder: &Path) -> Sum {
        let mut last = Sum::default();
        sum(&[folder.into()], &|| true, &mut |sum| last = sum.clone());
        last
    }

    /// `a/` with a file of 10 bytes under two names, one of 5 in `deep/`, and links to a folder
    /// beside it and to itself: 2 + 4 letters.
    fn tree(dir: &Path) -> PathBuf {
        let a = dir.join("a");
        fs::create_dir_all(a.join("deep")).unwrap();
        fs::create_dir(dir.join("beside")).unwrap();
        fs::write(dir.join("beside/large"), [0; 1000]).unwrap();
        fs::write(a.join("ten"), [0; 10]).unwrap();
        fs::hard_link(a.join("ten"), a.join("deep/again")).unwrap();
        fs::write(a.join("deep/five"), [0; 5]).unwrap();
        symlink("..", a.join("deep/up")).unwrap();
        symlink("/tmp", a.join("out")).unwrap();
        a
    }

    #[test]
    fn a_folder_is_summed_without_following_links() {
        let dir = dir("sum");
        let a = tree(&dir.0);
        assert_eq!(summed(&a), Sum { items: Some(3), all: 6, bytes: 10 + 5 + 2 + 4, left_out: 0, done: true });
        assert_eq!(summed(&dir.0.join("missing")), Sum { left_out: 1, done: true, ..Sum::default() });
        fs::create_dir(dir.0.join("empty")).unwrap();
        assert_eq!(summed(&dir.0.join("empty")), Sum { items: Some(0), done: true, ..Sum::default() });
        // No longer wanted: it stops there, and says nothing more.
        let left = std::cell::Cell::new(2);
        sum(std::slice::from_ref(&a), &|| left.replace(left.get() - 1) > 0, &mut |_| panic!("it went on"));
        // Several things: they are counted too, a file under two of their names once, and a link is itself.
        let mut last = Sum::default();
        sum(&["a", "a/ten", "a/deep/up", "beside", "missing"].map(|name| dir.0.join(name)), &|| true, &mut |sum| last = sum.clone());
        // (A link that is chosen and also in a folder that is chosen counts for both.)
        assert_eq!(last, Sum { items: Some(5), all: 5 + 6 + 1, bytes: 21 + 2 + 1000, left_out: 1, done: true });
    }

    #[test]
    fn files_larger_than_any_number_holds_together_are_summed_to_the_largest() {
        let dir = dir("huge");
        // Three that take no room and are nearly 8 EiB each, where the file system has files that large.
        let huge = (0..3).all(|n| fs::File::create(dir.0.join(n.to_string())).and_then(|file| file.set_len((1 << 63) - (1 << 20))).is_ok());
        if !huge {
            eprintln!("skipped: no files of 8 EiB here");
            return;
        }
        assert_eq!(summed(&dir.0), Sum { items: Some(3), all: 3, bytes: u64::MAX, left_out: 0, done: true });
    }

    #[test]
    fn a_folder_is_summed_without_another_mount_in_it() {
        if !namespace("look::tests::a_folder_is_summed_without_another_mount_in_it") {
            return;
        }
        let dir = dir("mount");
        let a = tree(&dir.0);
        let on = a.join("deep/on");
        fs::create_dir(&on).unwrap();
        mount(&on, "");
        fs::write(on.join("elsewhere"), [0; 500]).unwrap();
        assert_eq!(summed(&a), Sum { items: Some(3), all: 7, bytes: 21, left_out: 1, done: true });
        // It is itself gone into.
        assert_eq!(summed(&on), Sum { items: Some(1), all: 1, bytes: 500, left_out: 0, done: true });
        unmount(&on);
    }

    #[test]
    fn what_there_is_to_see_of_a_file() {
        let dir = dir("files");
        let looker = Looker::new(&egui::Context::default());
        let ask = |name: &str, mime: &str| looker.ask(Ask { path: dir.0.join(name), mime: mime.into(), folder: false, room: Vec2::new(100.0, 50.0) });
        let found = || {
            for _ in 0..1000 {
                if let Some(look) = looker.found() {
                    return look;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no answer")
        };
        let look = |name: &str, mime: &str| {
            ask(name, mime);
            found()
        };
        let no_uri = thumbs::Meta { uri: String::new(), mtime: 0, size: None };
        thumbs::write(&dir.0.join("p.png"), &egui::ColorImage::filled([300, 200], egui::Color32::RED), &no_uri).unwrap();
        let Look::Picture(size, _) = look("p.png", "image/png") else { panic!("no picture") };
        assert_eq!(size, Vec2::new(300.0, 200.0));
        fs::write(dir.0.join("bad.png"), "no picture").unwrap();
        fs::File::create(dir.0.join("big.png")).unwrap().set_len((64 << 20) + 1).unwrap();
        for (name, why) in [("bad.png", "It can't be shown: "), ("big.png", "It can't be shown: larger than 64 MiB")] {
            let Look::Nothing(Some(e)) = look(name, "image/png") else { panic!("{name} was shown") };
            assert!(e.starts_with(why) && !e.contains(name), "{e}");
        }

        fs::write(dir.0.join("bad.svg"), "no picture").unwrap();
        assert!(matches!(look("bad.svg", "image/svg+xml"), Look::Nothing(Some(e)) if e == "This picture can't be drawn"));

        fs::write(dir.0.join("t"), "ab\n".repeat(100_000)).unwrap();
        let Look::Text(text, true) = look("t", "application/octet-stream") else { panic!("no text") };
        assert_eq!(text.len() as u64, TEXT);
        fs::write(dir.0.join("short.txt"), "short").unwrap();
        let Look::Text(text, false) = look("short.txt", "text/plain") else { panic!("no text") };
        assert_eq!(text, "short");
        fs::write(dir.0.join("binary"), [0, 1, 2]).unwrap();
        for name in ["binary", "missing", "."] {
            assert!(matches!(look(name, "application/octet-stream"), Look::Nothing(None)), "{name}");
        }

        // Of several asked for at once only the last is answered.
        ["p.png", "big.png", "short.txt"].iter().for_each(|name| ask(name, "text/plain"));
        assert!(matches!(found(), Look::Text(text, _) if text == "short"));
        std::thread::sleep(Duration::from_millis(100));
        assert!(looker.found().is_none());
    }
}
