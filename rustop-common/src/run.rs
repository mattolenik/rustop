//! Run a command with a time limit.
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Runs `argv` with C-locale messages, so its output reads the same on every machine, and
/// kills it at `limit`. Stdout on success. `Err` is "timed out" or the command's last line
/// of output.
pub fn run(argv: &[impl AsRef<OsStr>], limit: Duration) -> Result<String, String> {
    run_as(argv, limit, false)
}

/// As `run`, of a command that is of no use once the thread that runs it is gone: the system then kills it, where
/// `run`'s goes on to its end (as a setting that was being written when the window closed must).
pub fn run_tied(argv: &[impl AsRef<OsStr>], limit: Duration) -> Result<String, String> {
    run_as(argv, limit, true)
}

/// Has the system kill `command` when the thread that starts it is gone.
pub fn tied(command: &mut Command) -> &mut Command {
    // SAFETY: `prctl` may be called between fork and exec.
    unsafe { command.pre_exec(|| if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) }
}

fn run_as(argv: &[impl AsRef<OsStr>], limit: Duration, tied: bool) -> Result<String, String> {
    let deadline = Instant::now() + limit;
    let name = argv[0].as_ref().display();
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .env("LC_MESSAGES", "C")
        .env("LANGUAGE", "C")
        // It would override LC_MESSAGES.
        .env_remove("LC_ALL")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if tied {
        self::tied(&mut command);
    }
    let mut child = command.spawn().map_err(|e| format!("{name}: {e}"))?;
    // Readers report over a channel, so a grandchild holding a pipe open can't outlast the limit.
    let (tx, rx) = mpsc::channel();
    let pipes: [Option<Box<dyn Read + Send>>; 2] =
        [child.stdout.take().map(|p| Box::new(p) as _), child.stderr.take().map(|p| Box::new(p) as _)];
    for (i, pipe) in pipes.into_iter().enumerate() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut b);
            }
            let _ = tx.send((i, String::from_utf8_lossy(&b).into_owned()));
        });
    }
    let mut out = [None, None];
    let mut timed_out = false;
    while out.iter().any(Option::is_none) {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((i, s)) => out[i] = Some(s),
            Err(_) => {
                timed_out = true;
                break;
            }
        }
    }
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if !timed_out && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => break None,
        }
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("timed out".into());
    };
    let [stdout, stderr] = out.map(Option::unwrap_or_default);
    if status.success() {
        return Ok(stdout);
    }
    Err(last_line(&stderr).or_else(|| last_line(&stdout)).unwrap_or_else(|| format!("{name} failed")))
}

/// The line tagged `ERROR]` (sunsetr's style), else the last line with any text; no ANSI colour escapes.
fn last_line(s: &str) -> Option<String> {
    let mut plain = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI sequence: ESC [ … final letter
            for e in chars.by_ref() {
                if e.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    let tagged = plain.lines().find_map(|l| l.split_once("ERROR]").map(|(_, rest)| rest));
    let line = tagged.or_else(|| plain.lines().rev().find(|l| l.chars().any(char::is_alphanumeric)))?;
    Some(line.trim().trim_end_matches(':').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn only_a_command_that_is_tied_to_its_runner_ends_with_it() {
        const INSIDE: &str = "RUSTOP_COMMON_TEST_RUNS";
        // This test once more, as a program of its own that is killed while its command runs.
        if let Ok(mark) = std::env::var(INSIDE) {
            let argv = ["sleep", &mark];
            let _ = if mark.ends_with('1') { run_tied(&argv, Duration::from_secs(600)) } else { run(&argv, Duration::from_secs(600)) };
            return;
        }
        let name = "run::tests::only_a_command_that_is_tied_to_its_runner_ends_with_it";
        // How many of the command are left once its program is killed.
        let left = |tied: bool| {
            let mark = format!("600.{}{}", std::process::id(), u8::from(tied));
            let has = |args: Vec<u8>| args.split(|&b| b == 0).any(|arg| arg == mark.as_bytes());
            let sleeps = || -> Vec<i32> {
                let all = std::fs::read_dir("/proc").unwrap().flatten();
                all.filter(|p| std::fs::read(p.path().join("cmdline")).is_ok_and(has)).filter_map(|p| p.file_name().to_str()?.parse().ok()).collect()
            };
            // (The program itself has the mark too: in its environment, not in its arguments.)
            let mut inside = Command::new(std::env::current_exe().unwrap()).args(["--exact", name]).env(INSIDE, &mark).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            let until = |there: bool, within: Duration| {
                let begun = Instant::now();
                while sleeps().is_empty() == there && begun.elapsed() < within {
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            until(true, Duration::from_secs(10));
            assert_eq!(sleeps().len(), 1, "the command runs");
            inside.kill().unwrap();
            inside.wait().unwrap();
            until(false, Duration::from_secs(if tied { 10 } else { 1 }));
            let left = sleeps();
            // SAFETY: only sends a signal, to the test's own command.
            left.iter().for_each(|&pid| _ = unsafe { libc::kill(pid, libc::SIGKILL) });
            left.len()
        };
        // A plain one goes on: a window that closes does not cut short what it was having done.
        assert_eq!((left(false), left(true)), (1, 0));
    }

    #[test]
    fn run_returns_stdout() {
        assert_eq!(run(&["printf", "hi"], Duration::from_secs(2)).unwrap(), "hi");
    }

    #[test]
    fn run_kills_at_the_limit() {
        let t = Instant::now();
        assert_eq!(run(&["sleep", "5"], Duration::from_millis(200)), Err("timed out".into()));
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn run_reports_the_last_error_line() {
        assert_eq!(
            run(&["sh", "-c", "echo a >&2; printf '\\033[31mbad\\033[0m\\n' >&2; exit 3"], Duration::from_secs(2)),
            Err("bad".into())
        );
    }

    #[test]
    fn run_prefers_the_line_tagged_error() {
        // sunsetr prints its errors on stdout inside box-drawing decoration.
        let script = "printf '\u{250f} sunsetr v0.12.8\n\u{2523}[\\033[31mERROR\\033[0m] Preset nosuch not found at:\n\u{2503}   ~/x\n\u{2579}\n'; exit 1";
        assert_eq!(run(&["sh", "-c", script], Duration::from_secs(2)), Err("Preset nosuch not found at".into()));
    }

    #[test]
    fn run_uses_c_messages_and_drops_lc_all() {
        // The test process may well have LC_ALL set.
        let out = run(&["sh", "-c", "echo \"$LC_MESSAGES [$LC_ALL]\""], Duration::from_secs(2)).unwrap();
        assert_eq!(out, "C []\n");
    }

    #[test]
    fn run_missing_binary_is_an_error() {
        assert!(run(&["no-such-binary-xyz"], Duration::from_secs(1)).is_err());
    }
}
