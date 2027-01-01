//! Files on the clipboard, in the forms Dolphin, Nautilus and Thunar read and write. What speaks to the
//! compositor blocks, for `LIMIT` at the most: call it on the worker.

use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

use rustop_common::dialog::files::places::{from_uri, to_uri};
use wl_clipboard_rs::{copy, paste};

pub const URI_LIST: &str = "text/uri-list";
pub const GNOME: &str = "x-special/gnome-copied-files";
pub const KDE_CUT: &str = "application/x-kde-cutselection";

/// How long another program gets to hand over what it copied.
const LIMIT: Duration = Duration::from_secs(2);
/// How many bytes of it are taken.
const MOST: u64 = 64 << 20;

/// The files in every form, each with its MIME type.
pub fn encode(paths: &[PathBuf], cut: bool) -> Vec<(&'static str, Vec<u8>)> {
    let uris: Vec<String> = paths.iter().map(|path| to_uri(path)).collect();
    // A name's own bytes, also where they are no text.
    let plain = paths.iter().map(|path| path.as_os_str().as_bytes()).collect::<Vec<_>>().join(&b'\n');
    vec![
        (URI_LIST, uris.iter().map(|uri| format!("{uri}\r\n")).collect::<String>().into_bytes()),
        (GNOME, format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.join("\n")).into_bytes()),
        (KDE_CUT, if cut { "1" } else { "0" }.into()),
        ("text/plain;charset=utf-8", plain.clone()),
        ("text/plain", plain),
    ]
}

/// The local files among what is offered as `types`, and whether they were cut. `get` reads one type.
pub fn decode(get: &dyn Fn(&str) -> Option<Vec<u8>>, types: &[String]) -> Option<(Vec<PathBuf>, bool)> {
    let read = |mime: &str| types.iter().any(|t| t == mime).then(|| get(mime)).flatten();
    let gnome = || {
        let data = read(GNOME)?;
        let end = data.iter().position(|&b| b == b'\n')?;
        let cut = match data[..end].trim_ascii_end() {
            b"cut" => true,
            b"copy" => false,
            _ => return None,
        };
        Some((files(&data[end..])?, cut))
    };
    gnome().or_else(|| Some((files(&read(URI_LIST)?)?, read(KDE_CUT).is_some_and(|data| data.starts_with(b"1")))))
}

/// The local files in a list of URIs, a line each; a comment is no `file://` URI either. None if there are none.
fn files(list: &[u8]) -> Option<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = list.split(|&b| b == b'\n').filter_map(|line| from_uri(std::str::from_utf8(line).ok()?.trim_end())).collect();
    (!paths.is_empty()).then_some(paths)
}

/// All of it; None if it is more than `MOST`, since a list cut short would end in the path of another file.
fn capped(from: impl Read) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    from.take(MOST + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= MOST).then_some(data)
}

/// Runs it on a thread of its own. None if that takes too long or panics.
fn limited<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, result) = channel();
    // shortcut: a program that never hands over its files keeps this thread until it ends; read with `poll` if such threads ever add up.
    std::thread::Builder::new().spawn(move || done.send(work())).ok()?;
    result.recv_timeout(LIMIT).ok()
}

const SILENT: &str = "The clipboard doesn't answer";

/// Those of the files that are still at their place; all of them if the disk takes too long to say.
pub fn still_there(paths: &[PathBuf]) -> Vec<PathBuf> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let mut all = paths.to_vec();
    let there = limited(move || {
        all.retain(|path| !path.symlink_metadata().is_err_and(|e| matches!(e.kind(), NotFound | NotADirectory)));
        all
    });
    there.unwrap_or_else(|| paths.to_vec())
}

fn offer(work: impl FnOnce() -> Result<(), copy::Error> + Send + 'static) -> Result<(), String> {
    limited(work).ok_or(SILENT)?.map_err(|e| e.to_string())
}

/// Puts files on the clipboard. They are on it until something else is, or this program ends.
// shortcut: without the portal's key (`application/vnd.portal.filetransfer`), which a drag offers: wl-clipboard-rs
// wants every type's bytes as the copy is made, and a key made then is a transfer begun for each copy, pasted or
// not. Offer it once the clipboard is this program's own `wl_data_source`, which is asked as something pastes.
pub fn set(paths: &[PathBuf], cut: bool) -> Result<(), String> {
    let sources = encode(paths, cut).into_iter().map(|(mime, data)| copy::MimeSource { source: copy::Source::Bytes(data.into()), mime_type: copy::MimeType::Specific(mime.into()) }).collect();
    let mut options = copy::Options::new();
    // They would be the list of URIs, the first that is a kind of text.
    options.omit_additional_text_mime_types(true);
    offer(move || options.copy_multi(sources))
}

/// The files on the clipboard, and whether they were cut. An error if whoever filled it doesn't answer.
pub fn get() -> Result<Option<(Vec<PathBuf>, bool)>, String> {
    use paste::{ClipboardType::Regular, MimeType::Specific, Seat::Unspecified};
    limited(|| {
        let types = paste::get_mime_types_ordered(Regular, Unspecified).ok()?;
        let read = |mime: &str| capped(paste::get_contents(Regular, Unspecified, Specific(mime)).ok()?.0);
        decode(&read, &types)
    })
    .ok_or_else(|| SILENT.into())
}

/// The text on the clipboard. None too if it cannot be read.
pub fn get_text() -> Option<String> {
    use paste::{ClipboardType::Regular, MimeType::Text, Seat::Unspecified};
    let data = limited(|| capped(paste::get_contents(Regular, Unspecified, Text).ok()?.0))??;
    Some(String::from_utf8_lossy(&data).into_owned())
}

pub fn set_text(text: &str) -> Result<(), String> {
    let source = copy::Source::Bytes(text.as_bytes().into());
    offer(|| copy::Options::new().copy(source, copy::MimeType::Text))
}

/// Empties the clipboard, whoever filled it.
pub fn clear() {
    // Failing, it leaves what was there: nothing to tell the user.
    let _ = offer(|| copy::clear(copy::ClipboardType::Regular, copy::Seat::All));
}

/// Stands in for the clipboard in the window's tests: one for each thread, so one for each window.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    thread_local!(static HELD: RefCell<Option<(Vec<PathBuf>, bool)>> = const { RefCell::new(None) });
    thread_local!(static TEXT: RefCell<Option<String>> = const { RefCell::new(None) });
    /// Every text that any window put on its own.
    pub static TEXTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// The program that put the text `FROZEN` there hands it over only once this is false.
    pub static IS_FROZEN: AtomicBool = AtomicBool::new(true);
    pub const FROZEN: &str = "of a frozen program";

    pub fn get_text() -> Option<String> {
        let text = TEXT.with_borrow(Clone::clone);
        while text.as_deref() == Some(FROZEN) && IS_FROZEN.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(2));
        }
        text
    }

    pub fn set(paths: &[PathBuf], cut: bool) -> Result<(), String> {
        HELD.set(Some((paths.to_vec(), cut)));
        Ok(())
    }

    pub fn get() -> Result<Option<(Vec<PathBuf>, bool)>, String> {
        // Held by a program that is frozen.
        let held = HELD.with_borrow(Clone::clone);
        if held.as_ref().is_some_and(|(paths, _)| paths[0].ends_with(FROZEN)) { Err(SILENT.into()) } else { Ok(held) }
    }

    pub fn set_text(text: &str) -> Result<(), String> {
        HELD.set(None);
        TEXT.set(Some(text.into()));
        TEXTS.lock().unwrap().push(text.into());
        Ok(())
    }

    pub fn clear() {
        HELD.set(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    fn odd() -> PathBuf {
        OsStr::from_bytes(b"/\xff\n%-x").into()
    }

    /// What `decode` makes of a clipboard that holds these.
    fn decoded(held: &[(&str, &[u8])]) -> Option<(Vec<PathBuf>, bool)> {
        let types: Vec<String> = held.iter().map(|(mime, _)| mime.to_string()).collect();
        decode(&|mime| held.iter().find(|(m, _)| *m == mime).map(|(_, data)| data.to_vec()), &types)
    }

    #[test]
    fn the_formats() {
        for (cut, gnome, kde) in [(true, "cut\nfile:///a%20b\nfile:///c", "1"), (false, "copy\nfile:///a%20b\nfile:///c", "0")] {
            let expected: [(&str, &str); 5] = [
                (URI_LIST, "file:///a%20b\r\nfile:///c\r\n"),
                (GNOME, gnome),
                (KDE_CUT, kde),
                ("text/plain;charset=utf-8", "/a b\n/c"),
                ("text/plain", "/a b\n/c"),
            ];
            assert_eq!(encode(&["/a b".into(), "/c".into()], cut), expected.map(|(mime, data)| (mime, data.as_bytes().to_vec())));
        }
    }

    #[test]
    fn decode_prefers_gnome_then_kde() {
        let uris: (&str, &[u8]) = (URI_LIST, b"file:///u\r\n");
        assert_eq!(decoded(&[uris, (KDE_CUT, b"0"), (GNOME, b"cut\nfile:///g")]), Some((vec!["/g".into()], true)));
        assert_eq!(decoded(&[uris, (KDE_CUT, b"1"), (GNOME, b"copy\nfile:///g")]), Some((vec!["/g".into()], false)));
        assert_eq!(decoded(&[uris, (KDE_CUT, b"1")]), Some((vec!["/u".into()], true)));
        assert_eq!(decoded(&[uris, (KDE_CUT, b"0")]), Some((vec!["/u".into()], false)));
        assert_eq!(decoded(&[uris]), Some((vec!["/u".into()], false)));
        // One that says neither cut nor copy is not that format.
        assert_eq!(decoded(&[uris, (GNOME, b"file:///g")]), Some((vec!["/u".into()], false)));
    }

    #[test]
    fn decode_drops_comments_and_other_schemes() {
        assert_eq!(decoded(&[(URI_LIST, b"#x\r\nsftp://h/a\r\nfile:///b\r\n")]), Some((vec!["/b".into()], false)));
        assert_eq!(decoded(&[(URI_LIST, b"file:///\xff\nfile:///b")]), Some((vec!["/b".into()], false)));
    }

    #[test]
    fn odd_names_round_trip() {
        let paths = vec![odd(), "/-rf".into(), format!("/{}", "é".repeat(127)).into()];
        for cut in [true, false] {
            let held = encode(&paths, cut);
            let held: Vec<(&str, &[u8])> = held.iter().map(|(mime, data)| (*mime, &data[..])).collect();
            assert_eq!(decoded(&held), Some((paths.clone(), cut)));
            let without_gnome: Vec<_> = held.into_iter().filter(|(mime, _)| *mime != GNOME).collect();
            assert_eq!(decoded(&without_gnome), Some((paths.clone(), cut)));
        }
    }

    #[test]
    fn no_files_is_none() {
        assert_eq!(decoded(&[]), None);
        assert_eq!(decoded(&[("text/plain", b"file:///a")]), None);
        assert_eq!(decoded(&[(URI_LIST, b"https://a/b\r\n"), (GNOME, b"cut\n"), (KDE_CUT, b"1")]), None);
        // Offered, but it could not be read.
        assert_eq!(decode(&|_| None, &[GNOME.into(), URI_LIST.into()]), None);
    }

    #[test]
    fn a_stream_without_an_end_is_not_read() {
        assert_eq!(capped(std::io::repeat(b'x')), None);
        assert_eq!(capped(std::io::repeat(b'x').take(MOST)).map(|data| data.len() as u64), Some(MOST));
    }

    /// Only in a shell that `dev/offscreen.sh` set up: it writes to the clipboard.
    #[test]
    #[ignore]
    fn set_then_get() {
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        let test_dir = var("STATUSBAR_HEADLESS_DIR").expect("not off screen");
        assert!(var("XDG_RUNTIME_DIR").is_some_and(|dir| dir.starts_with(test_dir)), "not off screen");
        let paste = |arg: &str| String::from_utf8(std::process::Command::new("wl-paste").arg(arg).output().unwrap().stdout).unwrap();

        let paths = vec!["/a b".into(), odd()];
        for cut in [true, false] {
            set(&paths, cut).unwrap();
            assert_eq!(get(), Ok(Some((paths.clone(), cut))));
            assert_eq!(get(), Ok(Some((paths.clone(), cut))), "pasted a second time");
        }
        let listed = paste("--list-types");
        let mut types: Vec<&str> = listed.lines().collect();
        types.sort();
        assert_eq!(types, [KDE_CUT, "text/plain", "text/plain;charset=utf-8", URI_LIST, GNOME]);

        set_text("/é\n/b").unwrap();
        assert_eq!((paste("--no-newline"), get(), get_text()), ("/é\n/b".into(), Ok(None), Some("/é\n/b".into())));
        set(&paths, true).unwrap();
        clear();
        assert_eq!((paste("--list-types"), get(), get_text()), (String::new(), Ok(None), None));

        // Another program's files, and then that program frozen.
        let mut other = std::process::Command::new("wl-copy").args(["--foreground", "--type", URI_LIST, "file:///other"]).spawn().unwrap();
        let read = (0..100).find_map(|_| {
            std::thread::sleep(Duration::from_millis(20));
            get().ok().flatten()
        });
        // SAFETY: the test's own child, which has not been waited for.
        unsafe { libc::kill(other.id() as i32, libc::SIGSTOP) };
        let start = std::time::Instant::now();
        let frozen = get();
        let frozen_text = get_text();
        other.kill().unwrap();
        other.wait().unwrap();
        assert_eq!((read, frozen, frozen_text), (Some((vec!["/other".into()], false)), Err(SILENT.into()), None));
        assert!(start.elapsed() < LIMIT * 3);
    }
}
