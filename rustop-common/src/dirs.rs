//! The folders programs keep their files in, by the XDG rules: a variable that is unset or
//! not an absolute path counts as unset. And writing a file there safely.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute())
}

fn under_home(var: &str, folder: &str) -> PathBuf {
    env_dir(var).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(folder))
}

/// `$HOME`, or `/` when that is no absolute path.
pub fn home_dir() -> PathBuf {
    env_dir("HOME").unwrap_or_else(|| "/".into())
}

/// `$XDG_RUNTIME_DIR`, or `/tmp`: sockets and lock files.
pub fn runtime_dir() -> PathBuf {
    env_dir("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into())
}

/// `$XDG_STATE_HOME`, or `~/.local/state`.
pub fn state_dir() -> PathBuf {
    under_home("XDG_STATE_HOME", ".local/state")
}

/// `$XDG_CONFIG_HOME`, or `~/.config`.
pub fn config_dir() -> PathBuf {
    under_home("XDG_CONFIG_HOME", ".config")
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
pub fn data_dir() -> PathBuf {
    under_home("XDG_DATA_HOME", ".local/share")
}

/// `$XDG_CACHE_HOME`, or `~/.cache`.
pub fn cache_dir() -> PathBuf {
    under_home("XDG_CACHE_HOME", ".cache")
}

/// Replaces `path` by writing a temporary file beside it and renaming that, so a reader
/// never sees half a file; creates the folder if needed. A link at `path` is itself replaced by
/// the file, and one at the temporary name too: nothing is ever written through a link.
/// Of two threads that write at once each has a temporary file of its own, and the last one's stays.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    write_by(path, Path::new(&temp), contents.as_ref())
}

/// The same by way of `temp`, which nothing else that runs uses.
fn write_by(path: &Path, temp: &Path, contents: &[u8]) -> io::Result<()> {
    // What is there already is a killed program's, or somebody's link to a file they want written over.
    _ = std::fs::remove_file(temp);
    // If this fails the file there is not this call's to remove.
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(temp)?;
    // Closed before it gets its name: closed after, a watcher of `path` would hear of two changes for one.
    let done = file.write_all(contents).and_then(|()| {
        drop(file);
        std::fs::rename(temp, path)
    });
    if done.is_err() {
        _ = std::fs::remove_file(temp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_writes_through_no_link() {
        let dir = std::env::temp_dir().join(format!("rustop-common-dirs-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (path, outside) = (dir.join("file"), dir.join("outside"));
        let temp = dir.join("file.tmp");
        std::fs::write(&outside, "kept").unwrap();
        // At the temporary name, and at the file's own, which is replaced.
        for link in [&temp, &path] {
            std::os::unix::fs::symlink(&outside, link).unwrap();
            write_by(&path, &temp, b"new").unwrap();
            assert_eq!((std::fs::read_to_string(&outside).unwrap(), std::fs::read_to_string(&path).unwrap()), ("kept".into(), "new".into()));
            assert!(path.symlink_metadata().unwrap().is_file() && temp.symlink_metadata().is_err());
            std::fs::remove_file(&path).unwrap();
        }
        // What a program that was killed left there is in nobody's way.
        std::fs::write(&temp, "half of it, and longer").unwrap();
        write_by(&path, &temp, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_threads_that_write_one_file_both_do_and_a_reader_sees_one_of_them_whole() {
        let dir = std::env::temp_dir().join(format!("rustop-common-dirs-threads-{}", std::process::id()));
        let path = dir.join("file");
        let texts = ["a", "b", "c", "d"].map(|letter| letter.repeat(100_000));
        write_atomic(&path, &texts[0]).unwrap();
        std::thread::scope(|scope| {
            let path = &path;
            let writers: Vec<_> = texts.iter().map(|text| scope.spawn(move || (0..200).try_for_each(|_| write_atomic(path, text)))).collect();
            while writers.iter().any(|writer| !writer.is_finished()) {
                let read = std::fs::read_to_string(path).unwrap();
                assert!(texts.contains(&read), "{} bytes", read.len());
            }
            for writer in writers {
                writer.join().unwrap().unwrap();
            }
        });
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // A name that can't be made: what is at the temporary one is not this call's, and stays.
        let temp = dir.join("file.tmp");
        std::fs::create_dir(&temp).unwrap();
        assert!(write_by(&path, &temp, b"x").is_err() && temp.is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_atomic_replaces_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("rustop-common-dirs-{}", std::process::id()));
        let path = dir.join("sub/file");
        write_atomic(&path, "one").unwrap();
        write_atomic(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(std::fs::read_dir(dir.join("sub")).unwrap().count(), 1);
        // A folder in the way: the write fails and the temporary file is removed.
        assert!(write_atomic(&dir.join("sub"), "x").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
