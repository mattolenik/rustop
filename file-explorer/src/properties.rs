//! What Properties says of files and folders, read on a thread of its own that ends when the sheet closes; and the
//! arithmetic of its permission boxes.

use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use rustop_common::dialog::files::places;

use crate::entry::{self, Entry, Kind};
use crate::look::{self, Sum};
use crate::{mime, trash, volumes};

/// So much of a file is looked at where its name does not tell its type.
const HEAD: u64 = 4096;

pub enum Found {
    Facts(Box<Facts>),
    /// How much is in the folder, or in all of several things.
    Sum(Sum),
}

#[derive(Debug, Default, PartialEq)]
pub struct Facts {
    /// As they are now, without those that can't be read.
    pub entries: Vec<Entry>,
    /// How many can't, and what the system says of the first.
    pub lost: usize,
    pub error: Option<String>,
    /// Of one: its type, by what is in it if its name does not tell, and that in words.
    pub mime: String,
    pub kind: String,
    /// Of one link that leads somewhere: the mode, the owner and the group of what it leads to.
    pub target: Option<(u32, u32, u32)>,
    pub volume: Option<Volume>,
}

/// What is mounted at a folder.
#[derive(Debug, PartialEq)]
pub struct Volume {
    /// As the table of mounts calls it.
    pub system: Option<String>,
    /// Free, and in all; None of one that has no room of its own, as /proc.
    pub space: Option<(u64, u64)>,
}

impl Facts {
    /// What a listing already tells.
    pub fn listed(entries: Vec<Entry>) -> Facts {
        let (mime, kind) = match &entries[..] {
            [e] => (mime::of(e), mime::kind(e)),
            _ => Default::default(),
        };
        Facts { entries, mime, kind, ..Facts::default() }
    }
}

/// The way to the thread, which ends its work when this goes.
pub struct Reader {
    pub found: Receiver<Found>,
    _wanted: Arc<()>,
}

impl Reader {
    pub fn new(listed: Vec<Entry>, wake: impl Fn() + Send + 'static) -> Reader {
        let (tell, found) = channel();
        let wanted = Arc::new(());
        let still = Arc::downgrade(&wanted);
        std::thread::spawn(move || {
            let go_on = || still.strong_count() > 0;
            let say = |news| {
                let _ = tell.send(news); // closed meanwhile
                wake();
            };
            let paths: Vec<_> = listed.iter().map(|e| e.path.clone()).collect();
            let Some(facts) = facts(listed, &go_on) else { return };
            let summed = match &facts.entries[..] {
                [e] if paths.len() == 1 => e.kind == Kind::Folder && e.link.is_none(),
                entries => !entries.is_empty(),
            };
            say(Found::Facts(Box::new(facts)));
            if summed {
                look::sum(&paths, &go_on, &mut |sum| say(Found::Sum(sum.clone())));
            }
        });
        Reader { found, _wanted: wanted }
    }
}

/// None if it is no longer wanted.
fn facts(listed: Vec<Entry>, go_on: &dyn Fn() -> bool) -> Option<Facts> {
    entry::group(0); // the names are read here, before the window asks for one
    let (mut entries, mut lost, mut error) = (Vec::new(), 0, None);
    for was in listed {
        if !go_on() {
            return None;
        }
        match entry::read_itself(&was.path) {
            // In the Trash it is called what it was, and only the listing knows where that was.
            Ok(now) => entries.push(Entry { name: was.name, hidden: was.hidden, origin: was.origin, deleted: was.deleted, ..now }),
            Err(e) => {
                lost += 1;
                error.get_or_insert(e.to_string());
            }
        }
    }
    let mut facts = Facts { lost, error, ..Facts::listed(entries) };
    if let ([e], 0) = (&facts.entries[..], lost) {
        if facts.mime == mime::UNKNOWN && e.kind == Kind::File && !e.broken {
            facts.mime = sniffed(&e.path).unwrap_or(mime::UNKNOWN).into();
        }
        if let Some(text) = mime::describe(&facts.mime) {
            mime::described(facts.mime.clone(), text);
        }
        facts.kind = mime::kind_as(e, facts.mime.clone());
        if e.link.is_some() {
            facts.target = fs::metadata(&e.path).ok().map(|m| (m.mode(), m.uid(), m.gid()));
        } else if e.kind == Kind::Folder {
            facts.volume = volume(&e.path, &volumes::mount_table());
        }
    }
    Some(facts)
}

fn sniffed(path: &Path) -> Option<&'static str> {
    // Reading a pipe or a device could go on for ever.
    fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    let mut head = Vec::new();
    fs::File::open(path).ok()?.take(HEAD).read_to_end(&mut head).ok()?;
    Some(mime::sniff(&head))
}

/// What is mounted at `folder`, if anything is.
fn volume(folder: &Path, table: &str) -> Option<Volume> {
    let folder = fs::canonicalize(folder).ok()?;
    if let Some(above) = folder.parent()
        && trash::mount_at(above).ok()? == trash::mount_at(&folder).ok()?
    {
        return None;
    }
    // The last one at a place lies over the others.
    let system = places::mounts(table).filter(|(at, _)| *at == folder).last().map(|(_, system)| system.to_owned());
    Some(Volume { system, space: volumes::free(&folder).filter(|(_, total)| *total > 0) })
}

/// The boxes of the grid: read, write and execute of the owner, then of the group, then of the others. A click sets
/// or clears one for all the files; one that was not clicked stays as each file has it.
pub type Boxes = [Option<bool>; 9];

fn bit(nth: usize) -> u32 {
    0o400 >> nth
}

/// What all the files have in a box; None if some have it and some not.
pub fn shared(modes: impl IntoIterator<Item = u32>, nth: usize) -> Option<bool> {
    let mut has = modes.into_iter().map(|mode| mode & bit(nth) != 0);
    let first = has.next()?;
    has.all(|other| other == first).then_some(first)
}

/// The bits of the boxes that were clicked, and those of them that are to be set. What has no box (setuid, setgid,
/// sticky) is never among them.
pub fn clicked_bits(clicked: &Boxes) -> (u32, u32) {
    let bits = |which: fn(&Option<bool>) -> bool| (0..9).filter(|&nth| which(&clicked[nth])).map(bit).sum();
    (bits(Option::is_some), bits(|set| *set == Some(true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trash::tests::{mount, namespace, unmount};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::time::Duration;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("file-explorer-properties-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn read(paths: &[PathBuf]) -> Facts {
        facts(paths.iter().map(|path| Entry::bare(path.clone(), Kind::File)).collect(), &|| true).unwrap()
    }

    #[test]
    fn a_box_is_what_all_have_and_only_a_clicked_one_changes() {
        assert_eq!([0, 1, 2, 3, 8].map(|nth| shared([0o644, 0o755], nth)), [Some(true), Some(true), None, Some(true), None]);
        assert_eq!(shared([], 0), None);
        let mut clicked = Boxes::default();
        assert_eq!(clicked_bits(&clicked), (0, 0));
        (clicked[2], clicked[6]) = (Some(true), Some(false));
        assert_eq!(clicked_bits(&clicked), (0o104, 0o100));
    }

    #[test]
    fn what_there_is_to_say_of_one() {
        let dir = Dir::new("one");
        let at = |name: &str| dir.0.join(name);
        fs::write(at("script"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(at("script"), fs::Permissions::from_mode(0o751)).unwrap();
        fs::write(at("a.txt"), "#!/bin/sh\n").unwrap();
        symlink("script", at("link")).unwrap();
        symlink("nowhere", at("broken")).unwrap();
        let script = read(&[at("script")]);
        assert_eq!((script.mime.as_str(), script.entries[0].mode & 0o7777, script.target, script.lost), ("text/x-shellscript", 0o751, None, 0));
        // By the name the MIME database has for it, so that it is said in words wherever there is a database.
        assert!(mime::describe("text/x-shellscript").is_none_or(|words| script.kind == words), "{}", script.kind);
        assert_eq!(read(&[at("a.txt")]).mime, "text/plain", "its name tells");
        // A link: its target's mode, and its own nowhere.
        let link = read(&[at("link")]);
        assert_eq!((link.mime.as_str(), link.target.map(|(mode, ..)| mode & 0o7777), link.kind.starts_with("Link to ")), ("text/x-shellscript", Some(0o751), true));
        let broken = read(&[at("broken")]);
        assert_eq!((broken.kind.as_str(), broken.target), ("Broken link", None));
        let gone = read(&[at("missing"), at("script")]);
        assert_eq!((gone.lost, gone.entries.len(), gone.error.is_some()), (1, 1, true));
        // A pipe is not read, which would wait for ever.
        let pipe = std::ffi::CString::new(at("pipe").to_str().unwrap()).unwrap();
        // SAFETY: a C string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        symlink("pipe", at("to pipe")).unwrap();
        assert_eq!((read(&[at("pipe")]).mime.as_str(), read(&[at("to pipe")]).mime.as_str()), (mime::UNKNOWN, mime::UNKNOWN));
    }

    #[test]
    fn a_mount_point_is_a_volume() {
        if !namespace("properties::tests::a_mount_point_is_a_volume") {
            return;
        }
        let dir = Dir::new("mount");
        let on = dir.0.join("on it");
        fs::create_dir_all(on.join("sub")).unwrap();
        assert_eq!(volume(&on, ""), None);
        mount(&on, "");
        fs::create_dir(on.join("sub")).unwrap();
        let table = format!("1 0 0:1 / {0} rw - autofs a rw\n2 1 0:2 / {0} rw - tmpfs b rw\n", on.display().to_string().replace(' ', "\\040"));
        let found = volume(&on, &table).unwrap();
        assert_eq!(found.system.as_deref(), Some("tmpfs"));
        assert!(found.space.is_none_or(|(free, total)| free <= total));
        assert_eq!((volume(&on.join("sub"), &table), volume(&on, "").unwrap().system), (None, None));
        // The top of all is one, by whatever path.
        assert!(volume("/".as_ref(), "").is_some_and(|root| root.space.is_some()));
        unmount(&on);
    }

    #[test]
    fn the_thread_ends_when_nobody_wants_it() {
        let dir = Dir::new("thread");
        for i in 0..50 {
            fs::write(dir.0.join(format!("{i}")), "12345").unwrap();
        }
        let folder = || vec![Entry::bare(dir.0.clone(), Kind::Folder)];
        let reader = Reader::new(folder(), || {});
        let sums: Vec<Sum> = reader.found.iter().filter_map(|found| if let Found::Sum(sum) = found { Some(sum) } else { None }).collect();
        assert_eq!(sums.last(), Some(&Sum { items: Some(50), all: 50, bytes: 250, left_out: 0, done: true }));
        // Dropped, it drops what it wakes the window with, though what it sums has no end in sight.
        let (held, gone) = channel::<()>();
        drop(Reader::new(vec![Entry::bare("/usr".into(), Kind::Folder)], move || {
            let _ = &held;
        }));
        assert_eq!(gone.recv_timeout(Duration::from_secs(5)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    }
}
