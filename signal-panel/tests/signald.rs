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
const CLUB: &str = "Qm9vayBjbHViOiBhIGdyb3VwIHdpdGggbm8gbWVzc2FnZXM=";
const DANA: &str = "33333333-3333-4333-8333-333333333333";

struct Signald {
    child: Child,
    dir: PathBuf,
}

impl Signald {
    fn command(dir: &std::path::Path) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_signald"));
        cmd.env("SIGNAL_CLI", concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/fake-signal-cli"))
            .env("SIGNALD_NOTIFY", dir.join("notify"))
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
        // In place of notify-send: what is announced goes to a file, not to the desktop.
        use std::os::unix::fs::OpenOptionsExt;
        let mut notify = std::fs::File::options().create(true).write(true).truncate(true).mode(0o755).open(dir.join("notify")).unwrap();
        writeln!(notify, "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/announced\"").unwrap();
        drop(notify);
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
    directory: Vec<wire::Entry>,
    answers: Vec<(i64, Result<String, String>)>,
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
        Client { lines: BufReader::new(out.try_clone().unwrap()), out, store: Store::default(), status: None, directory: Vec::new(), answers: Vec::new() }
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
                Some(Told::Record(rec)) => drop(self.store.apply(&rec)),
                Some(Told::Status(s)) => self.status = Some(s),
                Some(Told::Directory(entries)) => self.directory = entries,
                Some(Told::Answer { id, result }) => self.answers.push((id, result)),
                None => panic!("not a line of signald's: {line}"),
            }
        }
    }

    fn ask(&mut self, ask: Ask) {
        writeln!(self.out, "{}", ask.line()).unwrap();
    }

    /// Sends and waits for the answer.
    fn send(&mut self, id: i64, chat: &str, body: &str) -> Result<String, String> {
        self.ask(Ask::Send { id, chat: chat.into(), body: body.into(), pictures: Vec::new(), quote: None });
        self.answer(id)
    }

    fn react(&mut self, id: i64, chat: &str, ts: i64, emoji: &str) -> Result<String, String> {
        self.ask(Ask::React { id, chat: chat.into(), ts, emoji: emoji.into(), remove: false });
        self.answer(id)
    }

    fn answer(&mut self, id: i64) -> Result<String, String> {
        self.until("answer", |c| c.answers.iter().any(|(i, _)| *i == id));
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
    // Of what signal-cli downloaded, the picture is there for a client and the PDF is gone.
    let saved = d.dir.join("data/signal-cli/attachments");
    assert_eq!(a.store.chat(ALEX).unwrap().messages[3].images[0].id, "abc.png");
    assert!(saved.join("abc.png").exists() && !saved.join("def.pdf").exists());

    // A second signald leaves the first alone and exits quietly.
    assert!(Signald::command(&d.dir).status().unwrap().success());

    // Reading marks the conversation read, for every client.
    assert!(a.store.chat(ALEX).unwrap().unread());
    a.ask(Ask::Read { chat: ALEX.into() });
    a.until("the read record", |c| !c.store.chat(ALEX).unwrap().unread());

    // A send is answered after its record, so the message is there when the answer is.
    assert_eq!(a.send(1, ALEX, "hi"), Ok(ALEX.into()));
    assert_eq!(a.last(ALEX), (true, "hi"));
    let refused = a.send(2, ALEX, "fail").unwrap_err();
    assert!(refused.contains("not registered"), "{refused}");
    assert_eq!(a.last(ALEX), (true, "hi"));

    // A message arrives with no client asking.
    d.signal_cli("-USR1");
    a.until("the incoming message", |c| c.last(ALEX) == (false, "On my way"));
    assert!(a.store.chat(ALEX).unwrap().unread());
    // It is announced, after the fixture's, by the program that stands in for notify-send.
    let announced = || std::fs::read_to_string(d.dir.join("announced")).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !announced().ends_with("--app-name=Signal -- Alex Rivera On my way\n") {
        assert!(Instant::now() < deadline, "announced: {:?}", announced());
        std::thread::sleep(Duration::from_millis(20));
    }

    // New conversations. The directory lists who there is: Dana by number only, a group
    // with nothing said in it yet.
    a.until("the directory", |c| c.directory.len() == 5);
    let listed: Vec<_> = wire::search(&a.directory, "").iter().map(|e| (e.name.as_str(), e.group)).collect();
    assert_eq!(listed, [("Alex Rivera", false), ("Book club", true), ("Crew", true), ("Dana Kim", false), ("Sam Lee", false)]);
    assert_eq!(a.send(10, CLUB, "first!"), Ok(CLUB.into()));
    assert!(a.store.chat(CLUB).unwrap().group);
    // A number is asked about first: the conversation is the person's, under the name the number had.
    assert_eq!(a.send(11, "+15552223333", "hi Dana"), Ok(DANA.into()));
    let dana = a.store.chat(DANA).unwrap();
    assert_eq!((a.store.name(dana), a.last(DANA)), ("Dana Kim", (true, "hi Dana")));
    assert!(a.store.chat("+15552223333").is_none());
    a.until("Dana listed by who she is", |c| c.directory.iter().any(|e| e.key == DANA));
    let nobody = a.send(12, "+15559999999", "anyone?").unwrap_err();
    assert_eq!(nobody, "+15559999999 isn't on Signal");

    // A reaction is there when its answer is; a refused one leaves it as it was.
    let ts = a.store.chat(ALEX).unwrap().messages[3].ts;
    assert_eq!(a.react(13, ALEX, ts, "👍"), Ok(ALEX.into()));
    assert_eq!(a.react(14, ALEX, ts, "💀"), Err("Failed to send reaction".into()));
    let mine = wire::Tally { emoji: "👍".into(), who: vec!["You".into()], mine: true };
    assert_eq!(a.store.tally(&a.store.chat(ALEX).unwrap().messages[3]), [mine]);

    // A reply carries what it answers; the client that connects next has it from the log.
    a.ask(Ask::Send { id: 15, chat: ALEX.into(), body: "nice".into(), pictures: Vec::new(), quote: Some(ts) });
    assert_eq!(a.answer(15), Ok(ALEX.into()));
    let quote = wire::Quote { ts, who: ALEX.into(), text: "see you\n[plan.pdf]".into(), photo: true };
    assert_eq!(a.store.chat(ALEX).unwrap().messages.last().unwrap().quote, Some(quote));

    // A client that connects now is sent all of it before the status, and the directory after.
    let mut b = Client::connect(&d);
    b.until("the status that ends the log", |c| c.status.is_some());
    assert_eq!(b.status, Some(Status::Connected));
    assert_eq!(b.store, a.store);
    b.until("the directory", |c| !c.directory.is_empty());
    assert_eq!(b.directory, a.directory);

    // signal-cli dies: both hear it, signald starts it again, and sending works again.
    d.signal_cli("-KILL");
    for c in [&mut a, &mut b] {
        c.until("signal-cli's end", |c| matches!(c.status, Some(Status::Failed(_))));
        c.until("signal-cli's return", |c| c.status == Some(Status::Connected));
    }
    assert_eq!(b.send(3, ALEX, "back"), Ok(ALEX.into()));
    a.until("the other client's message", |c| c.last(ALEX) == (true, "back"));
    // The stand-in delivered its messages once: nothing came twice.
    assert_eq!(a.store.chat(ALEX).unwrap().messages.len(), 8);
}
