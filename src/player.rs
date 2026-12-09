use eframe::egui::Context;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying { pub playing: bool, pub artist: String, pub title: String }

pub const FORMAT: &str = "{{status}}\t{{artist}}\t{{title}}";

/// None for an empty line (last player went away); a stopped player stays so it can be resumed.
pub fn parse_line(line: &str) -> Option<NowPlaying> {
    let mut it = line.trim_end_matches(['\n', '\r']).splitn(3, '\t');
    let (status, artist, title) = (it.next()?, it.next()?, it.next()?);
    Some(NowPlaying { playing: status == "Playing", artist: artist.into(), title: title.into() })
}

/// Kills and reaps the child when the reader thread ends.
struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// shortcut: playerctl restarts aren't followed; reopen the panel.
pub fn spawn(ctx: Context) -> Arc<Mutex<Option<NowPlaying>>> {
    let state = Arc::new(Mutex::new(None));
    let s = state.clone();
    let mut cmd = Command::new("playerctl");
    cmd.args(["--follow", "metadata", "--format", FORMAT])
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // SAFETY: prctl is async-signal-safe; the child dies with the panel.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    let Ok(mut child) = cmd.spawn() else { return state };
    let Some(out) = child.stdout.take() else { return state };
    let guard = Guard(child);
    std::thread::spawn(move || {
        read_lines(BufReader::new(out), |np| {
            *s.lock().unwrap() = np;
            ctx.request_repaint();
        });
        drop(guard);
        *s.lock().unwrap() = None;
        ctx.request_repaint();
    });
    state
}

fn read_lines(r: impl BufRead, mut on: impl FnMut(Option<NowPlaying>)) {
    for line in r.lines() {
        let Ok(line) = line else { break };
        on(parse_line(&line));
    }
}

/// "previous" | "play-pause" | "next"; fire and forget.
pub fn control(verb: &str) {
    if let Ok(mut c) = Command::new("playerctl").arg(verb)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    {
        std::thread::spawn(move || { let _ = c.wait(); });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines() {
        assert_eq!(parse_line("Playing\tBoards of Canada\tRoygbiv"),
            Some(NowPlaying { playing: true, artist: "Boards of Canada".into(), title: "Roygbiv".into() }));
        assert_eq!(parse_line("Paused\t\tSome video\n"),
            Some(NowPlaying { playing: false, artist: "".into(), title: "Some video".into() }));
        assert_eq!(parse_line(""), None);
        assert_eq!(parse_line("Stopped\t\t"),
            Some(NowPlaying { playing: false, artist: "".into(), title: "".into() }));
        assert_eq!(parse_line("garbage"), None);
    }
    #[test]
    fn read_lines_reports_each_line() {
        let mut got = vec![];
        read_lines("Playing\ta\tb\n\n".as_bytes(), |n| got.push(n));
        assert_eq!(got.len(), 2);
        assert!(got[0].is_some() && got[1].is_none());
    }
}
