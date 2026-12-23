//! The programs of this machine, for the export.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;
use themed::export::update::Tools;

pub struct Installed;

impl Tools for Installed {
    fn run(&self, args: &[&str], limit: Duration) -> io::Result<String> {
        let mut child = Command::new(args[0])
            .args(&args[1..])
            // systemd starts `themed` before there is a display, and without one
            // `plasma-apply-colorscheme` aborts.
            .env("QT_QPA_PLATFORM", "offscreen")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdout = child.stdout.take().expect("it is piped");
        let pid = child.id();
        let (tx, ended) = channel();
        std::thread::spawn(move || {
            let mut printed = Vec::new();
            let read = stdout.read_to_end(&mut printed);
            wait_without_reaping(pid);
            let _ = tx.send(read.map(|_| printed));
        });
        let Ok(printed) = ended.recv_timeout(limit) else {
            // Not reaped yet, so the pid is still its own.
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::ErrorKind::TimedOut.into());
        };
        let status = child.wait()?;
        if !status.success() {
            return Err(io::Error::other(status.to_string()));
        }
        Ok(String::from_utf8_lossy(&printed?).into_owned())
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }

    fn has(&self, program: &str) -> bool {
        on_path(program, &std::env::var_os("PATH").unwrap_or_default())
    }

    fn connects(&self, socket: &Path) -> bool {
        UnixStream::connect(socket).is_ok()
    }

    fn wait_closed(&self, socket: &Path) {
        if let Ok(mut stream) = UnixStream::connect(socket) {
            let _ = io::copy(&mut stream, &mut io::sink());
        }
    }
}

/// Returns once the child has ended, and leaves it for `Child::wait`.
fn wait_without_reaping(pid: u32) {
    // SAFETY: `info` is plain data that `waitid` fills and that outlives the call.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT);
    }
}

fn on_path(program: &str, path: &OsStr) -> bool {
    std::env::split_paths(path).any(|folder| {
        std::fs::metadata(folder.join(program))
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::io::Write;
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn a_program_gives_its_output() {
        let printed = Installed.run(&["printf", "%s|", "a b", "$HOME"], LONG);
        assert_eq!(printed.unwrap(), "a b|$HOME|");
        assert_eq!(Installed.run(&["true"], LONG).unwrap(), "");
        // More than a pipe holds.
        let zeros = Installed.run(&["head", "-c", "300000", "/dev/zero"], LONG);
        assert_eq!(zeros.unwrap().len(), 300_000);
    }

    #[test]
    fn a_qt_program_needs_no_display() {
        let platform = Installed.run(&["printenv", "QT_QPA_PLATFORM"], LONG);
        assert_eq!(platform.unwrap(), "offscreen\n");
    }

    #[test]
    fn failing_and_missing_programs_are_errors() {
        assert!(Installed.run(&["false"], LONG).is_err());
        let missing = Installed.run(&["no-such-program"], LONG).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_program_is_killed_at_the_limit() {
        // Not a duration any other `sleep` on the machine is likely to have.
        let args = ["sleep", "98.7654"];
        let start = Instant::now();
        let e = Installed.run(&args, Duration::from_millis(200));
        let took = start.elapsed();
        assert_eq!(e.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(took >= Duration::from_millis(200), "{took:?}");
        assert!(took < Duration::from_secs(1), "{took:?}");
        let running = std::fs::read_dir("/proc").unwrap().flatten().any(|p| {
            let line = std::fs::read(p.path().join("cmdline")).unwrap_or_default();
            line == b"sleep\098.7654\0"
        });
        assert!(!running);
    }

    #[test]
    fn a_socket_connects_and_is_waited_for() {
        let dir = std::env::temp_dir().join(format!("ts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("socket");
        assert!(!Installed.connects(&path));
        Installed.wait_closed(&path);

        let listener = UnixListener::bind(&path).unwrap();
        let (tx, closed) = channel();
        let socket = path.clone();
        std::thread::spawn(move || {
            Installed.wait_closed(&socket);
            let _ = tx.send(());
        });
        let (mut accepted, _) = listener.accept().unwrap();
        // Something said unasked is not the end.
        accepted.write_all(b"x").unwrap();
        let early = closed.recv_timeout(Duration::from_millis(200));
        assert_eq!(early, Err(RecvTimeoutError::Timeout));
        drop(accepted);
        closed.recv_timeout(LONG).unwrap();

        assert!(Installed.connects(&path));
        drop(listener);
        assert!(!Installed.connects(&path));
        Installed.wait_closed(&path);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn has_wants_an_executable_file() {
        let dir = std::env::temp_dir().join(format!("tt-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("plain"), "").unwrap();
        std::os::unix::fs::symlink("/bin/sh", dir.join("tool")).unwrap();
        let mut path = OsString::from("/nonexistent:");
        path.push(&dir);
        let found = ["folder", "plain", "tool", "absent"].map(|name| on_path(name, &path));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, [false, false, true, false]);
        assert!(Installed.has("true") && !Installed.has("no-such-program"));
    }
}
