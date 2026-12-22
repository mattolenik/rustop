//! signald as a process: started with the stand-in signal-cli (scripts/fake-signal-cli,
//! which needs python3) in scratch directories, and talked to over its socket.

use signal_panel::wire::{self, Ask, Status, Store, Told};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const ALEX: &str = "11111111-1111-4111-8111-111111111111";
const CREW: &str = "Pmpi+EfPWmsxiomLe9Nx2XF9HOE483p6iKiFj65iMwI=";

struct Signald {
    child: Child,
    dir: PathBuf,
}

impl Signald {
    fn command(dir: &std::path::Path) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_signald"));
        cmd.env("SIGNAL_CLI", concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/fake-signal-cli"))
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        cmd
    }

    fn start() -> Signald {
        let dir = std::env::temp_dir().join(format!("signald-it-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["run", "data"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        Signald { child: Self::command(&dir).spawn().unwrap(), dir }
    }

    /// Signals signal-cli's stand-in, signald's only child.
    fn signal_cli(&self, signal: &str) {
        let ok = Command::new("pkill").args([signal, "-P", &self.child.id().to_string()]).status().unwrap().success();
        assert!(ok, "no signal-cli under signald");
    }
}

impl Drop for Signald {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the panel is to signald: it applies what it is told.
struct Client {
    lines: BufReader<UnixStream>,
    out: UnixStream,
    store: Store,
    status: Option<Status>,
    answers: Vec<(i64, Result<(), String>)>,
}

impl Client {
    fn connect(d: &Signald) -> Client {
        let sock = d.dir.join("run/signald.sock");
        let begun = Instant::now();
        let out = loop {
            match UnixStream::connect(&sock) {
                Ok(s) => break s,
                Err(e) if begun.elapsed() > Duration::from_secs(10) => panic!("signald never listened: {e}"),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        // A wait that never ends fails the test instead of hanging it.
        out.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        Client { lines: BufReader::new(out.try_clone().unwrap()), out, store: Store::default(), status: None, answers: Vec::new() }
    }

    fn until(&mut self, what: &str, done: impl Fn(&Client) -> bool) {
        while !done(self) {
            let mut line = String::new();
            match self.lines.read_line(&mut line) {
                Ok(0) => panic!("signald hung up before {what}"),
                Ok(_) => {}
                Err(e) => panic!("no {what}: {e}"),
            }
            match wire::parse_told(&line) {
                Some(Told::Record(rec)) => self.store.apply(&rec),
                Some(Told::Status(s)) => self.status = Some(s),
                Some(Told::Answer { id, result }) => self.answers.push((id, result)),
                None => panic!("not a line of signald's: {line}"),
            }
        }
    }

    fn ask(&mut self, ask: Ask) {
        writeln!(self.out, "{}", ask.line()).unwrap();
    }

    /// Sends and waits for the answer.
    fn send(&mut self, id: i64, body: &str) -> Result<(), String> {
        self.ask(Ask::Send { id, chat: ALEX.into(), body: body.into() });
        self.until("answer to a send", |c| c.answers.iter().any(|(i, _)| *i == id));
        self.answers.iter().find(|(i, _)| *i == id).unwrap().1.clone()
    }

    fn last(&self, chat: &str) -> (bool, &str) {
        let m = self.store.chat(chat).unwrap().messages.last().unwrap();
        (m.outgoing, &m.body)
    }
}

#[test]
fn clients_get_the_log_then_every_change() {
    let d = Signald::start();
    let mut a = Client::connect(&d);
    a.until("the fixture's messages and the names", |c| {
        c.status == Some(Status::Connected)
            && c.store.chat(ALEX).is_some_and(|alex| alex.messages.len() == 4)
            && c.store.chat(CREW).is_some_and(|crew| c.store.sender_name(&crew.messages[0]) == "Sam Lee")
    });
    let names: Vec<_> = a.store.recent().iter().map(|c| a.store.name(c)).collect();
    assert_eq!(names, ["Crew", "Alex Rivera"]);

    // A second signald leaves the first alone and exits quietly.
    assert!(Signald::command(&d.dir).status().unwrap().success());

    // Reading marks the conversation read, for every client.
    assert!(a.store.chat(ALEX).unwrap().unread());
    a.ask(Ask::Read { chat: ALEX.into() });
    a.until("the read record", |c| !c.store.chat(ALEX).unwrap().unread());

    // A send is answered after its record, so the message is there when the answer is.
    assert_eq!(a.send(1, "hi"), Ok(()));
    assert_eq!(a.last(ALEX), (true, "hi"));
    let refused = a.send(2, "fail").unwrap_err();
    assert!(refused.contains("not registered"), "{refused}");
    assert_eq!(a.last(ALEX), (true, "hi"));

    // A message arrives with no client asking.
    d.signal_cli("-USR1");
    a.until("the incoming message", |c| c.last(ALEX) == (false, "On my way"));
    assert!(a.store.chat(ALEX).unwrap().unread());

    // A client that connects now is sent all of it before the status.
    let mut b = Client::connect(&d);
    b.until("the status that ends the log", |c| c.status.is_some());
    assert_eq!(b.status, Some(Status::Connected));
    assert_eq!(b.store, a.store);

    // signal-cli dies: both hear it, signald starts it again, and sending works again.
    d.signal_cli("-KILL");
    for c in [&mut a, &mut b] {
        c.until("signal-cli's end", |c| matches!(c.status, Some(Status::Failed(_))));
        c.until("signal-cli's return", |c| c.status == Some(Status::Connected));
    }
    assert_eq!(b.send(3, "back"), Ok(()));
    a.until("the other client's message", |c| c.last(ALEX) == (true, "back"));
    // The stand-in delivered its messages once: nothing came twice.
    assert_eq!(a.store.chat(ALEX).unwrap().messages.len(), 7);
}
