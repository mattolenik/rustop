//! Single-instance guard: an exclusive, non-blocking `flock` on a lock file.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

/// Takes the lock at `path`. `Some(file)` means we own it for as long as the
/// `File` lives; `None` means another instance holds it.
pub fn acquire(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    // SAFETY: the fd is valid for the lifetime of `file`.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Some(file));
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(None)
    } else {
        Err(err)
    }
}

/// The lock of the program `name`, `<name>.lock` in [`crate::runtime_dir`], held for as long
/// as the `File` lives. `None` means another instance runs: exit quietly, so a double click
/// in the bar or a repeated keybinding can't stack windows. Exits with 1 if the lock can't
/// be taken at all.
pub fn single_instance(name: &str) -> Option<File> {
    acquire(&crate::runtime_dir().join(format!("{name}.lock"))).unwrap_or_else(|e| {
        eprintln!("{name}: cannot take lock: {e}");
        std::process::exit(1);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_is_refused() {
        let p = std::env::temp_dir().join(format!("rustop-common-lock-{}", std::process::id()));
        let a = acquire(&p).unwrap();
        assert!(a.is_some());
        assert!(acquire(&p).unwrap().is_none());
        drop(a);
        // Another test thread spawning a process can hold a copy of our fd
        // for an instant (fork before exec), so allow a moment for release.
        let reacquired = (0..100).any(|_| {
            let got = acquire(&p).unwrap().is_some();
            if !got {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            got
        });
        assert!(reacquired);
    }
}
