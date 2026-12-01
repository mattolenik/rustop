#![allow(dead_code)] // removed in Task 11
//! Default-sink volume via `pactl` (initial read + `pactl subscribe` events).
use crate::model::{Update, Volume};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

pub fn parse_volume(s: &str) -> Option<u32> {
    let end = s.find('%')?;
    let digits = &s[..end];
    let start = digits.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    digits[start..].parse().ok()
}

pub fn parse_mute(s: &str) -> Option<bool> {
    match s.strip_prefix("Mute:")?.trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

pub fn is_relevant_event(line: &str) -> bool {
    line.contains(" on sink ") || line.contains(" on server")
}

fn pactl() -> Command {
    let mut c = Command::new("pactl");
    c.env("LC_MESSAGES", "C").env("LANGUAGE", "C");
    c
}

fn pactl_out(arg: &str) -> Option<String> {
    let out = pactl().arg(arg).arg("@DEFAULT_SINK@").stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read_volume() -> Option<Volume> {
    let percent = parse_volume(&pactl_out("get-sink-volume")?)?;
    let muted = parse_mute(&pactl_out("get-sink-mute")?)?;
    Some(Volume { percent, muted })
}

/// Kills the `pactl subscribe` child when the worker loop ends.
struct Child(std::process::Child);
impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn spawn_worker(tx: Sender<Update>) {
    std::thread::spawn(move || {
        let mut last: Option<Option<Volume>> = None;
        // Returns false when the receiver is gone.
        let mut publish = |v: Option<Volume>| {
            if last.as_ref() == Some(&v) {
                return true;
            }
            last = Some(v.clone());
            tx.send(Update::Volume(v)).is_ok()
        };
        loop {
            // Subscribe first so no event is lost between the read and the listen.
            let mut cmd = pactl();
            cmd.arg("subscribe").stdout(Stdio::piped()).stderr(Stdio::null());
            // SAFETY: prctl is async-signal-safe; the child dies with the bar.
            unsafe {
                cmd.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    Ok(())
                });
            }
            if let Ok(mut child) = cmd.spawn() {
                let out = child.stdout.take();
                let _guard = Child(child);
                if !publish(read_volume()) {
                    return;
                }
                for line in BufReader::new(out.unwrap()).lines().map_while(Result::ok) {
                    if is_relevant_event(&line) && !publish(read_volume()) {
                        return;
                    }
                }
            }
            if !publish(None) {
                return;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_first_percent() {
        let l = "Volume: front-left: 16381 /  25% / -36.13 dB,   front-right: 16381 /  25% / -36.13 dB";
        assert_eq!(parse_volume(l), Some(25));
    }

    #[test]
    fn mute_yes_no() {
        assert_eq!(parse_mute("Mute: yes"), Some(true));
        assert_eq!(parse_mute("Mute: no\n"), Some(false));
    }

    #[test]
    fn relevant_events() {
        assert!(is_relevant_event("Event 'change' on sink #56"));
        assert!(is_relevant_event("Event 'change' on server #-1"));
        assert!(!is_relevant_event("Event 'change' on source-output #3"));
    }

    #[test]
    fn pactl_garbage_is_none() {
        assert_eq!(parse_volume(""), None);
        assert_eq!(parse_volume("Failed to get…"), None);
        assert_eq!(parse_mute(""), None);
        assert_eq!(parse_mute("Failed to get…"), None);
    }
}
