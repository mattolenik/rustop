//! signald: keeps `signal-cli jsonRpc` running, logs what it receives, and serves that log
//! and a client's requests on a Unix socket. The panel is one such client; it holds
//! nothing of its own, so it opens without waiting for Signal.
//!
//! One lock guards everything (`Inner`): a record is applied, written to the log and told
//! to every client as one step, so no client sees a record twice or misses one.

use crate::wire::{self, Ask, Entry, Line, Status, Store};
use crate::lock;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long after signal-cli stops it is started again: doubling up to the cap, so an
/// account that Signal refuses isn't tried every few seconds for days.
const FIRST_RETRY: Duration = Duration::from_secs(5);
const MAX_RETRY: Duration = Duration::from_secs(300);
/// A run this long counts as having worked: the next retry is quick again.
const SETTLED: Duration = Duration::from_secs(60);
/// How often disappearing messages are cleared out and names fetched again.
const SWEEP_EVERY: Duration = Duration::from_secs(3600);
/// A client that doesn't take what it is told within this is dropped.
const CLIENT_WRITE: Duration = Duration::from_secs(5);

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// `$XDG_RUNTIME_DIR/signald.sock`.
pub fn socket_path() -> PathBuf {
    env_dir("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into()).join("signald.sock")
}

/// `$XDG_DATA_HOME/signal-panel/log.jsonl`.
fn log_path() -> PathBuf {
    env_dir("XDG_DATA_HOME")
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"))
        .join("signal-panel/log.jsonl")
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A message waiting for signal-cli: for who a number is (`who:<n>`), then for the send
/// itself (`send:<n>`).
struct Pending {
    client: u64,
    id: i64,
    chat: String,
    group: bool,
    body: String,
}

struct Inner {
    store: Store,
    /// Open for appending and for reading back.
    log: File,
    path: PathBuf,
    status: Status,
    /// The account signal-cli has, named in every request once known.
    account: Option<String>,
    /// signal-cli's stdin while it runs.
    rpc: Option<Box<dyn Write + Send>>,
    /// Who a conversation can be started with, as signal-cli last listed them.
    people: Vec<Entry>,
    groups: Vec<Entry>,
    clients: Vec<(u64, UnixStream)>,
    pending: HashMap<u64, Pending>,
    next: u64,
}

fn open_log(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options().create(true).append(true).read(true).mode(0o600).open(path)
}

impl Inner {
    /// Opens the log, drops what has expired at `now` (ms) and replays the rest. The
    /// messages in it are plain text, as signal-cli's own keys beside it are, so both are
    /// readable by this user only.
    fn open(path: PathBuf, now: i64) -> std::io::Result<Inner> {
        use std::os::unix::fs::DirBuilderExt;
        if let Some(dir) = path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let mut inner = Inner {
            store: Store::default(),
            log: open_log(&path)?,
            path,
            status: Status::Connecting,
            account: None,
            rpc: None,
            people: Vec::new(),
            groups: Vec::new(),
            clients: Vec::new(),
            pending: HashMap::new(),
            next: 0,
        };
        inner.sweep(now, true)?;
        Ok(inner)
    }

    /// The log as it stands, one record per line: what a new client is sent. Disappearing
    /// messages whose time is up at `now` leave the disk too: the log is rewritten without
    /// them and replayed (`replay` does that anyway, to start with).
    // shortcut: the whole log is read for every client and never trimmed otherwise; keep
    // an index or cap it by age if it grows past what a popup should wait for.
    fn sweep(&mut self, now: i64, replay: bool) -> std::io::Result<Vec<u8>> {
        let mut all = Vec::new();
        self.log.seek(SeekFrom::Start(0))?;
        self.log.read_to_end(&mut all)?;
        let (mut kept, mut expired) = (Vec::with_capacity(all.len()), false);
        let mut store = self.store.emptied();
        // Bytes, not text: a line cut short by a crash, even inside a character, is skipped.
        for line in all.split(|b| *b == b'\n') {
            let Ok(rec) = serde_json::from_slice::<Value>(line) else { continue };
            if wire::expires_at(&rec).is_some_and(|at| at <= now) {
                expired = true;
                continue;
            }
            store.apply(&rec);
            kept.extend_from_slice(line);
            kept.push(b'\n');
        }
        if expired {
            use std::os::unix::fs::OpenOptionsExt;
            let tmp = self.path.with_extension("jsonl.tmp");
            let mut out = File::options().create(true).write(true).truncate(true).mode(0o600).open(&tmp)?;
            out.write_all(&kept)?;
            out.sync_all()?;
            std::fs::rename(&tmp, &self.path)?;
            self.log = open_log(&self.path)?;
        }
        if expired || replay {
            self.store = store;
        }
        Ok(kept)
    }

    /// One record: into the conversations, onto the disk, out to every client.
    fn record(&mut self, rec: Value) {
        self.store.apply(&rec);
        // A newline first too: the line before may have been cut short.
        if let Err(e) = self.log.write_all(format!("\n{rec}\n").as_bytes()) {
            eprintln!("signald: can't save to {}: {e}", self.path.display());
        }
        self.tell(&rec.to_string());
    }

    fn tell(&mut self, line: &str) {
        let line = format!("{line}\n");
        self.clients.retain_mut(|(_, c)| c.write_all(line.as_bytes()).is_ok());
    }

    fn tell_one(&mut self, client: u64, line: &str) {
        if let Some((_, c)) = self.clients.iter_mut().find(|(id, _)| *id == client) {
            let _ = c.write_all(format!("{line}\n").as_bytes());
        }
    }

    fn set_status(&mut self, status: Status) {
        if self.status != status {
            eprintln!("signald: signal-cli {status:?}");
            self.tell(&status.line());
            self.status = status;
        }
    }

    /// One request to signal-cli.
    fn call(&mut self, id: &str, method: &str, params: Value) -> std::io::Result<()> {
        let line = wire::request(id, method, self.account.as_deref(), params);
        let rpc = self.rpc.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?;
        writeln!(rpc, "{line}")?;
        rpc.flush()
    }

    /// Asks for the contacts and groups: who there is to write to, their names, and their
    /// disappearing-messages timers.
    fn ask_directory(&mut self) {
        let _ = self.call("contacts", "listContacts", json!({}));
        let _ = self.call("groups", "listGroups", json!({}));
    }

    fn directory_line(&self) -> String {
        let all: Vec<Entry> = self.people.iter().chain(&self.groups).cloned().collect();
        wire::directory_line(&all)
    }

    fn refuse(&mut self, client: u64, id: i64, why: &str) {
        self.tell_one(client, &wire::answer_line(id, &Err(why.to_owned())));
    }

    /// Hands a message to signal-cli; its answer comes to `on_signal_cli`.
    fn send(&mut self, client: u64, id: i64, chat: String, body: String) {
        // A conversation with no messages yet is a group if signal-cli lists it as one.
        let group = self.store.chat(&chat).map_or_else(|| self.groups.iter().any(|g| g.key == chat), |c| c.group);
        let n = self.next;
        self.next += 1;
        match self.call(&format!("send:{n}"), "send", wire::send_params(&chat, group, &body)) {
            Ok(()) => drop(self.pending.insert(n, Pending { client, id, chat, group, body })),
            Err(_) => self.refuse(client, id, "Not sent: signal-cli isn't running"),
        }
    }

    /// signal-cli started, with `rpc` as its stdin.
    fn started(&mut self, rpc: Box<dyn Write + Send>) {
        self.rpc = Some(rpc);
        self.account = None;
        self.set_status(Status::Connecting);
        // With no `-a`, signal-cli serves every local account; this asks which there are.
        let _ = self.call("accounts", "listAccounts", json!({}));
    }

    /// signal-cli is gone. Whether a message on its way went out is unknown.
    fn stopped(&mut self, why: String) {
        self.rpc = None;
        self.account = None;
        for (_, p) in std::mem::take(&mut self.pending) {
            self.tell_one(p.client, &wire::answer_line(p.id, &Err("signal-cli stopped: check the phone before sending again".into())));
        }
        self.set_status(Status::Failed(why));
    }

    /// One line of signal-cli's output.
    fn on_signal_cli(&mut self, line: &str) {
        match wire::parse_line(line) {
            Some(Line::Event(ev)) => {
                let other_account = self.account.as_deref().is_some_and(|a| ev["account"].as_str().is_some_and(|e| e != a));
                if !other_account && wire::keep(&ev) {
                    self.record(ev);
                }
            }
            Some(Line::Answer { id, result }) => match (id.as_str(), result) {
                ("accounts", Ok(v)) => match wire::first_account(&v) {
                    Some(acc) => {
                        self.account = Some(acc);
                        self.set_status(Status::Connected);
                        self.ask_directory();
                    }
                    None => self.set_status(Status::Failed("No Signal account here: run signal-cli link".into())),
                },
                ("accounts", Err(e)) => self.set_status(Status::Failed(e)),
                (which @ ("contacts" | "groups"), Ok(v)) => {
                    self.store.set_timers(wire::timers(&v));
                    let before = self.directory_line();
                    if which == "contacts" {
                        self.people = wire::people(&v);
                    } else {
                        self.groups = wire::groups(&v);
                    }
                    let after = self.directory_line();
                    if after != before {
                        self.tell(&after);
                    }
                    let names = if which == "contacts" { wire::contact_names(&v) } else { wire::group_names(&v) };
                    // Only the new ones are logged, so a client has them before signal-cli is asked.
                    if let Some(rec) = self.store.learn(names) {
                        self.record(rec);
                    }
                }
                (id, result) => {
                    let Some((stage, n)) = id.split_once(':') else { return };
                    let Some(p) = n.parse::<u64>().ok().and_then(|n| self.pending.remove(&n)) else { return };
                    match (stage, result) {
                        ("who", Ok(v)) => match wire::resolved(&v) {
                            Some(who) => {
                                // Called by the number, or the name it had, until the contacts say more.
                                if self.store.known_name(&who).is_none() {
                                    let name = self.store.known_name(&p.chat).unwrap_or(&p.chat).to_owned();
                                    if let Some(rec) = self.store.learn(vec![(who.clone(), name)]) {
                                        self.record(rec);
                                    }
                                }
                                self.send(p.client, p.id, who, p.body);
                                // signal-cli now lists them by ACI.
                                self.ask_directory();
                            }
                            None => self.refuse(p.client, p.id, &format!("{} isn't on Signal", p.chat)),
                        },
                        ("send", Ok(v)) => match v["timestamp"].as_i64() {
                            Some(ts) => {
                                // signal-cli sent it with the conversation's timer; the log entry ends with it.
                                let timer = self.store.timer(&p.chat);
                                self.record(json!({ "sent": { "chat": p.chat, "group": p.group, "ts": ts, "body": p.body, "expiresInSeconds": timer } }));
                                self.tell_one(p.client, &wire::answer_line(p.id, &Ok(p.chat)));
                            }
                            None => self.refuse(p.client, p.id, "signal-cli gave no timestamp"),
                        },
                        (_, Err(e)) => self.refuse(p.client, p.id, &e),
                        _ => {}
                    }
                }
            },
            None => {}
        }
    }

    /// One request from a client.
    fn on_ask(&mut self, client: u64, ask: Ask) {
        match ask {
            Ask::Send { id, chat, body } => {
                if self.status != Status::Connected {
                    return self.refuse(client, id, "Not sent: signal-cli isn't running");
                }
                if body.trim().is_empty() {
                    return self.refuse(client, id, "Not sent: nothing to send");
                }
                if !chat.starts_with('+') || self.store.chat(&chat).is_some() {
                    return self.send(client, id, chat, body);
                }
                // A number with no conversation yet. Their answers will name their ACI, so
                // the message goes to that, found first, and both land in one conversation.
                let n = self.next;
                self.next += 1;
                match self.call(&format!("who:{n}"), "getUserStatus", json!({ "recipient": [chat] })) {
                    Ok(()) => drop(self.pending.insert(n, Pending { client, id, chat, group: false, body })),
                    Err(_) => self.refuse(client, id, "Not sent: signal-cli isn't running"),
                }
            }
            // Tells the senders (if the account sends read receipts) and my other devices.
            // Not while signal-cli is away: the conversation stays unread until it can be said.
            Ask::Read { chat } => {
                if self.status != Status::Connected {
                    return;
                }
                let Some(c) = self.store.chat(&chat).filter(|c| c.unread()) else { return };
                let (ts, receipts) = (c.last_ts(), wire::unread_by_sender(c));
                for (sender, timestamps) in receipts {
                    let _ = self.call("read", "sendReceipt", wire::receipt_params(&sender, &timestamps));
                }
                self.record(json!({ "read": { "chat": chat, "ts": ts } }));
            }
        }
    }
}

struct Daemon {
    inner: Mutex<Inner>,
}

impl Daemon {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs signal-cli for good: starts it, feeds its output to `Inner`, starts it again.
    fn supervise(&self) {
        let mut wait = FIRST_RETRY;
        loop {
            let begun = Instant::now();
            let why = match start() {
                Ok(mut child) => {
                    let last_error = Arc::new(Mutex::new(String::new()));
                    if let Some(err) = child.stderr.take() {
                        let last = Arc::clone(&last_error);
                        std::thread::spawn(move || {
                            for line in BufReader::new(err).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()) {
                                eprintln!("signal-cli: {line}");
                                *last.lock().unwrap_or_else(|e| e.into_inner()) = line;
                            }
                        });
                    }
                    if let Some(stdin) = child.stdin.take() {
                        self.lock().started(Box::new(stdin));
                    }
                    for line in child.stdout.take().into_iter().flat_map(|out| BufReader::new(out).lines().map_while(Result::ok)) {
                        self.lock().on_signal_cli(&line);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let why = last_error.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if why.is_empty() { "signal-cli stopped".to_owned() } else { format!("signal-cli stopped: {why}") }
                }
                Err(e) => format!("signal-cli: {e}"),
            };
            self.lock().stopped(why);
            if begun.elapsed() >= SETTLED {
                wait = FIRST_RETRY;
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(MAX_RETRY);
        }
    }

    /// One client: the log so far, the status and the directory, then every record and
    /// every change of those two as it happens, while its requests are read.
    fn client(&self, stream: UnixStream, id: u64) {
        let subscribe = || -> std::io::Result<()> {
            let mut out = stream.try_clone()?;
            out.set_write_timeout(Some(CLIENT_WRITE))?;
            let mut inner = self.lock();
            let log = inner.sweep(now(), false)?;
            out.write_all(&log)?;
            out.write_all(format!("{}\n{}\n", inner.status.line(), inner.directory_line()).as_bytes())?;
            inner.clients.push((id, out));
            Ok(())
        };
        if let Err(e) = subscribe() {
            return eprintln!("signald: client {id}: {e}");
        }
        for line in BufReader::new(&stream).lines().map_while(Result::ok) {
            if let Some(ask) = wire::parse_ask(&line) {
                self.lock().on_ask(id, ask);
            }
        }
        self.lock().clients.retain(|(c, _)| *c != id);
    }
}

/// Starts `signal-cli jsonRpc` (`$SIGNAL_CLI` names another program, for the stand-in in
/// scripts/). With no `-a` it serves every local account and starts receiving at once.
fn start() -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    let program = std::env::var_os("SIGNAL_CLI").unwrap_or_else(|| "signal-cli".into());
    let mut cmd = Command::new(program);
    // No client draws attachments, stories, avatars or stickers, so they aren't downloaded.
    cmd.args(["jsonRpc", "--ignore-attachments", "--ignore-stories", "--ignore-avatars", "--ignore-stickers"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: prctl is async-signal-safe. signal-cli gets SIGTERM when the thread that
    // started it ends, which is when signald exits, however it exits.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd.spawn()
}

/// Runs until killed. Returns at once, Ok, if another signald has the lock.
pub fn run() -> Result<(), String> {
    // Messages pass through the socket and the log: neither is for other users.
    // SAFETY: umask only sets this process's file mode mask.
    unsafe { libc::umask(0o077) };
    let sock = socket_path();
    let Some(_lock) = lock::acquire(&sock.with_file_name("signald.lock")).map_err(|e| format!("lock: {e}"))? else {
        return Ok(());
    };
    match std::fs::remove_file(&sock) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("remove socket: {e}")),
        _ => {}
    }
    let listener = UnixListener::bind(&sock).map_err(|e| format!("bind {}: {e}", sock.display()))?;
    let path = log_path();
    // Without a log a received message would be gone for good (signal-cli takes it off
    // the server), so signal-cli isn't started.
    let inner = Inner::open(path.clone(), now()).map_err(|e| format!("{}: {e}", path.display()))?;
    let daemon = Arc::new(Daemon { inner: Mutex::new(inner) });

    let d = Arc::clone(&daemon);
    std::thread::spawn(move || d.supervise());
    let d = Arc::clone(&daemon);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(SWEEP_EVERY);
            let mut inner = d.lock();
            if let Err(e) = inner.sweep(now(), false) {
                eprintln!("signald: {}: {e}", inner.path.display());
            }
            if inner.status == Status::Connected {
                inner.ask_directory();
            }
        }
    });

    eprintln!("signald: listening on {}", sock.display());
    for (id, stream) in listener.incoming().filter_map(Result::ok).enumerate() {
        let d = Arc::clone(&daemon);
        std::thread::spawn(move || d.client(stream, id as u64));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALEX: &str = "+15551111111";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("signald-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn sent(ts: i64, body: &str, expires: i64) -> Value {
        json!({"sent": {"chat": ALEX, "group": false, "ts": ts, "body": body, "expiresInSeconds": expires}})
    }

    fn bodies(inner: &Inner) -> Vec<String> {
        inner.store.chat(ALEX).map(|c| c.messages.iter().map(|m| m.body.clone()).collect()).unwrap_or_default()
    }

    #[test]
    fn the_log_survives_reopening_and_a_torn_line() {
        let dir = scratch("log");
        let path = dir.join("nested/log.jsonl");

        let mut inner = Inner::open(path.clone(), 10_000).unwrap();
        assert!(bodies(&inner).is_empty());
        inner.record(sent(1, "one", 0));
        drop(inner);
        // A crash mid-write leaves half a line, here cut inside a character.
        File::options().append(true).open(&path).unwrap().write_all(b"{\"sent\": {\"chat\": \"+1555\xf0\x9f").unwrap();

        let mut inner = Inner::open(path.clone(), 10_000).unwrap();
        inner.record(sent(2, "two", 0));
        assert_eq!(bodies(&Inner::open(path.clone(), 10_000).unwrap()), ["one", "two"]);

        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn disappearing_messages_leave_the_disk() {
        let dir = scratch("expiry");
        let path = dir.join("log.jsonl");
        let mut inner = Inner::open(path.clone(), 10_000).unwrap();
        inner.record(sent(1, "one", 0));
        inner.record(sent(9_000, "secret", 5));
        inner.store.set_timers(vec![(ALEX.to_owned(), 5)]);

        // Not yet: what a client is sent is the whole log.
        let log = inner.sweep(13_999, false).unwrap();
        assert_eq!(String::from_utf8(log).unwrap().lines().count(), 2);
        assert_eq!(bodies(&inner), ["one", "secret"]);

        // Its time is up: gone from what a client is sent, from memory and from the file.
        let log = inner.sweep(14_000, false).unwrap();
        assert_eq!(String::from_utf8(log).unwrap().lines().count(), 1);
        assert_eq!(bodies(&inner), ["one"]);
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(!on_disk.contains("secret") && on_disk.contains("one"), "{on_disk}");
        assert_eq!(inner.store.timer(ALEX), 5, "what signal-cli said about timers outlives the rewrite");

        // The rewritten log still takes new records.
        inner.record(sent(15_000, "three", 0));
        assert_eq!(bodies(&Inner::open(path, 15_000).unwrap()), ["one", "three"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// signal-cli's stdin, kept so a test can read what was written to it.
    #[derive(Clone, Default)]
    struct Pipe(Arc<Mutex<Vec<u8>>>);

    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Pipe {
        /// The requests written since the last call.
        fn take(&self) -> Vec<Value> {
            let bytes = std::mem::take(&mut *self.0.lock().unwrap());
            String::from_utf8(bytes).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
        }
    }

    /// What a client was told since the last call.
    fn told(client: &mut UnixStream) -> Vec<wire::Told> {
        client.set_nonblocking(true).unwrap();
        let mut bytes = Vec::new();
        let _ = client.read_to_end(&mut bytes);
        String::from_utf8(bytes).unwrap().lines().filter_map(wire::parse_told).collect()
    }

    #[test]
    fn a_send_and_a_read_from_start_to_finish() {
        use wire::Told;
        let dir = scratch("flow");
        let mut inner = Inner::open(dir.join("log.jsonl"), 0).unwrap();
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        inner.clients.push((1, ours));
        let ask = |body: &str| Ask::Send { id: 7, chat: ALEX.into(), body: body.into() };

        // Before signal-cli answers nothing can be sent.
        inner.on_ask(1, ask("hi"));
        assert_eq!(told(&mut theirs), [Told::Answer { id: 7, result: Err("Not sent: signal-cli isn't running".into()) }]);

        let pipe = Pipe::default();
        inner.started(Box::new(pipe.clone()));
        assert_eq!(pipe.take(), [json!({"jsonrpc": "2.0", "id": "accounts", "method": "listAccounts", "params": {}})]);
        inner.on_signal_cli(r#"{"jsonrpc":"2.0","id":"accounts","result":[{"number":"+15550000000"}]}"#);
        let methods: Vec<_> = pipe.take().iter().map(|r| (r["method"].clone(), r["params"]["account"].clone())).collect();
        assert_eq!(methods, [(json!("listContacts"), json!("+15550000000")), (json!("listGroups"), json!("+15550000000"))]);
        assert_eq!(told(&mut theirs), [Told::Status(Status::Connected)]);

        // The contacts and groups make the directory, told when it changes and only then.
        const DANA: &str = "33333333-3333-4333-8333-333333333333";
        let contacts = json!({"jsonrpc": "2.0", "id": "contacts", "result": [{"number": "+15552223333", "uuid": null, "name": "Dana Kim"}]}).to_string();
        let groups = json!({"jsonrpc": "2.0", "id": "groups", "result": [{"id": "Ym9vaw==", "name": "Book club", "isMember": true}]}).to_string();
        inner.on_signal_cli(&contacts);
        inner.on_signal_cli(&groups);
        inner.on_signal_cli(&groups);
        let dana = Entry { key: "+15552223333".into(), name: "Dana Kim".into(), group: false, number: "+15552223333".into() };
        let club = Entry { key: "Ym9vaw==".into(), name: "Book club".into(), group: true, number: String::new() };
        assert_eq!(told(&mut theirs), [
            Told::Directory(vec![dana.clone()]),
            Told::Record(json!({"names": {"+15552223333": "Dana Kim"}})),
            Told::Directory(vec![dana, club]),
            Told::Record(json!({"names": {"Ym9vaw==": "Book club"}})),
        ]);

        // A first message to a group goes to the group.
        inner.on_ask(1, Ask::Send { id: 1, chat: "Ym9vaw==".into(), body: "hello all".into() });
        let req = pipe.take().remove(0);
        assert_eq!(req["params"]["groupId"], "Ym9vaw==");
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 50}}).to_string());
        assert_eq!(told(&mut theirs), [
            Told::Record(json!({"sent": {"chat": "Ym9vaw==", "group": true, "ts": 50, "body": "hello all", "expiresInSeconds": 0}})),
            Told::Answer { id: 1, result: Ok("Ym9vaw==".into()) },
        ]);

        // A first message to a number: who it is on Signal is asked first, and the message,
        // the name and the answer go by that.
        inner.on_ask(1, Ask::Send { id: 2, chat: "+15552223333".into(), body: "hi Dana".into() });
        let who = pipe.take().remove(0);
        assert_eq!((who["method"].as_str(), &who["params"]["recipient"]), (Some("getUserStatus"), &json!(["+15552223333"])));
        assert!(told(&mut theirs).is_empty());
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": who["id"], "result": [{"recipient": "+15552223333", "uuid": DANA, "isRegistered": true}]}).to_string());
        let after = pipe.take();
        assert_eq!((after[0]["method"].as_str(), &after[0]["params"]["recipient"]), (Some("send"), &json!([DANA])));
        assert_eq!(after[1]["method"], "listContacts", "signal-cli lists them by ACI from now on");
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": after[0]["id"], "result": {"timestamp": 60}}).to_string());
        assert_eq!(told(&mut theirs), [
            Told::Record(json!({"names": {DANA: "Dana Kim"}})),
            Told::Record(json!({"sent": {"chat": DANA, "group": false, "ts": 60, "body": "hi Dana", "expiresInSeconds": 0}})),
            Told::Answer { id: 2, result: Ok(DANA.into()) },
        ]);

        // A number no one has on Signal is refused, with nothing sent.
        inner.on_ask(1, Ask::Send { id: 3, chat: "+15559999999".into(), body: "anyone?".into() });
        let who = pipe.take().remove(0);
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": who["id"], "result": [{"recipient": "+15559999999", "uuid": null, "isRegistered": false}]}).to_string());
        assert!(pipe.take().is_empty());
        assert_eq!(told(&mut theirs), [Told::Answer { id: 3, result: Err("+15559999999 isn't on Signal".into()) }]);

        // A message arrives: logged, told, unread.
        let incoming = json!({"envelope": {"sourceNumber": ALEX, "timestamp": 100, "dataMessage": {"timestamp": 100, "message": "hello"}}, "account": "+15550000000"});
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "method": "receive", "params": incoming}).to_string());
        assert_eq!(told(&mut theirs), [Told::Record(incoming)]);
        // Typing isn't, and neither is another account's message.
        inner.on_signal_cli(r#"{"jsonrpc":"2.0","method":"receive","params":{"envelope":{"typingMessage":{}},"account":"+15550000000"}}"#);
        inner.on_signal_cli(r#"{"jsonrpc":"2.0","method":"receive","params":{"envelope":{"sourceNumber":"+1","dataMessage":{"message":"x"}},"account":"+19990000000"}}"#);
        assert!(told(&mut theirs).is_empty());

        // Reading it sends one receipt and logs the read, once.
        inner.on_ask(1, Ask::Read { chat: ALEX.into() });
        inner.on_ask(1, Ask::Read { chat: ALEX.into() });
        let receipts = pipe.take();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0]["params"], json!({"account": "+15550000000", "recipient": ALEX, "targetTimestamp": [100], "type": "read"}));
        assert_eq!(told(&mut theirs), [Told::Record(json!({"read": {"chat": ALEX, "ts": 100}}))]);

        // A send goes to signal-cli; its answer becomes a log record and then the client's answer.
        inner.on_ask(1, ask("hi"));
        let req = pipe.take().remove(0);
        assert_eq!((req["method"].as_str(), &req["params"]["recipient"], &req["params"]["message"]), (Some("send"), &json!([ALEX]), &json!("hi")));
        assert!(told(&mut theirs).is_empty(), "nothing until signal-cli answers");
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 200}}).to_string());
        assert_eq!(told(&mut theirs), [
            Told::Record(json!({"sent": {"chat": ALEX, "group": false, "ts": 200, "body": "hi", "expiresInSeconds": 0}})),
            Told::Answer { id: 7, result: Ok(ALEX.into()) },
        ]);
        assert_eq!(bodies(&inner), ["hello", "hi"]);

        // A refused one is answered with signal-cli's reason and leaves no record.
        inner.on_ask(1, ask("again"));
        let req = pipe.take().remove(0);
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": -1, "message": "Unregistered user"}}).to_string());
        assert_eq!(told(&mut theirs), [Told::Answer { id: 7, result: Err("Unregistered user".into()) }]);

        // signal-cli dies with one on its way: the client hears that, then the status.
        inner.on_ask(1, ask("lost?"));
        inner.stopped("signal-cli stopped".into());
        assert_eq!(told(&mut theirs), [
            Told::Answer { id: 7, result: Err("signal-cli stopped: check the phone before sending again".into()) },
            Told::Status(Status::Failed("signal-cli stopped".into())),
        ]);
        assert_eq!(bodies(&inner), ["hello", "hi"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
