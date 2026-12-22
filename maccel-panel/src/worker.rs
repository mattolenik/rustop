//! The `maccel` calls, off the UI thread.
use crate::maccel::{self, Set, State};
use eframe::egui;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// `set` is None for "just read".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cmd {
    pub seq: u32,
    pub set: Option<Set>,
}

/// The driver after a batch of commands: `seq` is the last command's, `error` a failed write.
#[derive(Debug, Clone, PartialEq)]
pub struct Msg {
    pub seq: u32,
    pub state: Result<State, String>,
    pub error: Option<String>,
}

/// Only the last change to the mode and to each parameter survives, at its first position: a
/// dragged slider asks for more values than are worth a process each.
pub fn coalesce(sets: impl IntoIterator<Item = Set>) -> Vec<Set> {
    let same = |a: &Set, b: &Set| match (a, b) {
        (Set::Mode(_), Set::Mode(_)) => true,
        (Set::Param(p, _), Set::Param(q, _)) => p == q,
        _ => false,
    };
    let mut out: Vec<Set> = Vec::new();
    for s in sets {
        match out.iter().position(|o| same(o, &s)) {
            Some(i) => out[i] = s,
            None => out.push(s),
        }
    }
    out
}

/// The first line of what `maccel` printed on failure, without its `Error: `.
pub fn error_line(stderr: &str) -> String {
    let line = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("maccel failed");
    line.strip_prefix("Error: ").unwrap_or(line).to_string()
}

fn maccel(args: &[String]) -> Result<(), String> {
    let out = Command::new("maccel").args(args).stdin(Stdio::null()).output().map_err(|e| format!("maccel: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(error_line(&String::from_utf8_lossy(&out.stderr))) }
}

/// Writes each batch of queued changes, then reports what the driver holds. Returns when every
/// sender is gone, after the changes queued before that.
fn serve(inbox: Receiver<Cmd>, out: &dyn Fn(Msg), write: &dyn Fn(&[String]) -> Result<(), String>, read: &dyn Fn() -> Result<State, String>) {
    while let Ok(first) = inbox.recv() {
        let batch: Vec<Cmd> = std::iter::once(first).chain(inbox.try_iter()).collect();
        let seq = batch.last().map_or(0, |c| c.seq);
        let mut error = None;
        for set in coalesce(batch.iter().filter_map(|c| c.set)) {
            if let Err(e) = write(&maccel::argv(set)) {
                error = Some(e);
            }
        }
        out(Msg { seq, state: read(), error });
    }
}

pub struct Worker {
    tx: Option<Sender<Cmd>>,
    pub rx: Receiver<Msg>,
    done: Receiver<()>,
}

impl Worker {
    pub fn send(&self, cmd: Cmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(cmd);
        }
    }

    /// Waits up to `limit` for the queued changes to be written; nothing can be sent afterwards.
    pub fn finish(&mut self, limit: Duration) {
        self.tx = None;
        let _ = self.done.recv_timeout(limit); // the thread ending drops its end
    }
}

pub fn spawn(ctx: egui::Context) -> Worker {
    let (tx, inbox) = channel();
    let (msg_tx, rx) = channel();
    let (done_tx, done) = channel::<()>();
    std::thread::spawn(move || {
        let _done = done_tx;
        let dir = maccel::params_dir();
        let out = |m| {
            let _ = msg_tx.send(m);
            ctx.request_repaint();
        };
        serve(inbox, &out, &maccel, &|| maccel::read(&dir));
    });
    Worker { tx: Some(tx), rx, done }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maccel::{Mode, Param};
    use std::cell::RefCell;

    #[test]
    fn coalesce_keeps_the_last_of_each() {
        let sets = [
            Set::Param(Param::SensMult, 1.0),
            Set::Mode(Mode::Linear),
            Set::Param(Param::Gamma, 2.0),
            Set::Param(Param::SensMult, 1.1),
            Set::Mode(Mode::Natural),
            Set::Param(Param::SensMult, 1.2),
        ];
        assert_eq!(coalesce(sets), [Set::Param(Param::SensMult, 1.2), Set::Mode(Mode::Natural), Set::Param(Param::Gamma, 2.0)]);
        assert!(coalesce([]).is_empty());
    }

    #[test]
    fn error_line_is_the_first_line() {
        assert_eq!(error_line("Error: Motivity must be greater than 1\n"), "Motivity must be greater than 1");
        assert_eq!(error_line("\nError: Failed to set 'X'.\n\nCaused by:\n    Permission denied\n"), "Failed to set 'X'.");
        assert_eq!(error_line(""), "maccel failed");
    }

    fn state() -> State {
        State { mode: Mode::Linear, vals: [1.0; 13] }
    }

    /// Queued before the worker starts, so it is one batch.
    fn run(cmds: &[Cmd], fail: bool) -> (Vec<Vec<String>>, Vec<Msg>) {
        let (tx, inbox) = channel();
        cmds.iter().for_each(|&c| tx.send(c).unwrap());
        drop(tx);
        let (calls, msgs) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let write = |a: &[String]| {
            calls.borrow_mut().push(a.to_vec());
            if fail { Err("no".to_string()) } else { Ok(()) }
        };
        serve(inbox, &|m| msgs.borrow_mut().push(m), &write, &|| Ok(state()));
        (calls.into_inner(), msgs.into_inner())
    }

    #[test]
    fn writes_the_newest_values_then_reports() {
        let cmds = [
            Cmd { seq: 1, set: Some(Set::Param(Param::SensMult, 1.0)) },
            Cmd { seq: 2, set: Some(Set::Param(Param::SensMult, 1.5)) },
            Cmd { seq: 2, set: None },
            Cmd { seq: 3, set: Some(Set::Mode(Mode::NoAccel)) },
        ];
        let (calls, msgs) = run(&cmds, false);
        assert_eq!(calls, [vec!["set", "param", "sens-mult", "--", "1.5"], vec!["set", "mode", "no-accel"]]);
        assert_eq!(msgs, [Msg { seq: 3, state: Ok(state()), error: None }]);
    }

    #[test]
    fn a_read_writes_nothing_and_a_failure_is_reported_with_the_state() {
        let (calls, msgs) = run(&[Cmd { seq: 7, set: None }], false);
        assert!(calls.is_empty());
        assert_eq!(msgs, [Msg { seq: 7, state: Ok(state()), error: None }]);

        let (calls, msgs) = run(&[Cmd { seq: 8, set: Some(Set::Mode(Mode::Linear)) }], true);
        assert_eq!(calls.len(), 1);
        assert_eq!(msgs, [Msg { seq: 8, state: Ok(state()), error: Some("no".into()) }]);
    }
}
