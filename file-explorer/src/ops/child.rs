//! Running `bsdtar`, which packs and unpacks archives.

use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Names are text in this locale, and in `BYTES` whatever bytes they are.
pub const TEXT: &str = "C.UTF-8";
pub const BYTES: &str = "C";

/// Its last words are kept, not all of them: it has one for every file it fails at.
const KEPT: usize = 64 << 10;

/// Runs it to its end. `go_on` is told, many times a second, how many bytes it has read: false kills it
/// (`ErrorKind::Interrupted`), and it stands still for as long as the answer takes. A failure is its last error
/// line; a success comes with what it warned of.
pub fn run(argv: &[OsString], locale: &str, go_on: &mut dyn FnMut(u64) -> bool) -> io::Result<Vec<String>> {
    let (success, said) = run_in(argv, locale, go_on)?;
    // Each begins with its name, but not all of those about a file being unpacked; a name in one can have a newline.
    let lines = format!("\n{said}").split("\nbsdtar: ").map(|line| line.trim().to_owned()).filter(|line| !line.is_empty()).collect::<Vec<_>>();
    if success {
        // Two that lose nothing: it stores such a name as its bytes, and unpacks below the folder it is given.
        return Ok(lines.into_iter().filter(|line| !line.contains("Can't translate pathname") && !line.starts_with("Removing leading")).collect());
    }
    let why = lines.iter().rfind(|line| !line.starts_with("Error exit delayed")).and_then(|line| line.lines().last());
    Err(io::Error::other(why.unwrap_or("bsdtar failed").trim_end_matches(": Unknown error -1")))
}

/// Whether it succeeded, and what it said.
fn run_in(argv: &[OsString], locale: &str, go_on: &mut dyn FnMut(u64) -> bool) -> io::Result<(bool, String)> {
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]).env("LC_ALL", locale).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // A session of its own: a password is not asked for in the terminal this program was started from. In that
    // session no signal reaches it when this program is killed, and stopped as it is while a job is paused it would
    // stay so for ever: the system kills it when the thread that runs it is gone.
    // shortcut: a program that it runs itself (for a rare compression) is not killed with it; kill the session from a process that watches this one if that is met.
    // SAFETY: both may be called between fork and exec.
    unsafe { command.pre_exec(|| if libc::setsid() < 0 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }) };
    let mut child = command.spawn().map_err(|e| if e.kind() == ErrorKind::NotFound { io::Error::other("bsdtar is not installed") } else { e })?;

    let said = Arc::new(Mutex::new(Vec::new()));
    let (mut stderr, keep) = (child.stderr.take(), said.clone());
    let reader = std::thread::spawn(move || {
        let mut piece = [0; 4096];
        while let Some(n) = stderr.as_mut().and_then(|stderr| stderr.read(&mut piece).ok()).filter(|&n| n > 0) {
            let mut said = keep.lock().unwrap_or_else(PoisonError::into_inner);
            said.extend_from_slice(&piece[..n]);
            let over = said.len().saturating_sub(KEPT);
            said.drain(..over);
        }
    });
    let so_far = || String::from_utf8_lossy(&said.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();

    // Its session, so also a program that it runs for a rare compression. It is not waited for yet, so the number is its own.
    let group = -(child.id() as i32);
    // SAFETY: only sends a signal.
    let signal = |signal| unsafe { libc::kill(group, signal) };
    let io = format!("/proc/{}/io", child.id());
    let asks = || so_far().contains("Enter passphrase");
    let (on, success) = loop {
        if let Some(status) = child.try_wait()? {
            break (true, status.success());
        }
        let read = fs::read_to_string(&io).ok().and_then(|io| io.lines().next()?.strip_prefix("rchar: ")?.parse().ok());
        signal(libc::SIGSTOP);
        let on = go_on(read.unwrap_or(0));
        signal(libc::SIGCONT);
        if !on || asks() {
            signal(libc::SIGKILL);
            child.wait()?;
            break (on, false);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let _ = reader.join();
    if !on {
        return Err(ErrorKind::Interrupted.into());
    } else if asks() {
        return Err(io::Error::other("it is protected by a password, which is not supported"));
    }
    Ok((success, so_far()))
}
