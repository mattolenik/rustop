//! signald: keeps `signal-cli jsonRpc` running, logs what it receives, and serves that log
//! and a client's requests on a Unix socket. The panel is one such client; it holds
//! nothing of its own, so it opens without waiting for Signal.
//!
//! signal-cli saves a message's attachments as files. signald keeps the pictures, which a
//! client reads from there, for as long as their message, and deletes the rest at once.
//! A picture a client sends is copied there too, so that the conversation shows it.
//!
//! One lock guards everything (`Inner`): a record is applied, written to the log and told
//! to every client as one step, so no client sees a record twice or misses one.

use crate::wire::{self, Ask, Entry, Line, Status, Store};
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

/// `$XDG_RUNTIME_DIR/signald.sock`.
pub fn socket_path() -> PathBuf {
    rustop_common::runtime_dir().join("signald.sock")
}

/// `$XDG_DATA_HOME/signal-panel/log.jsonl`.
fn log_path() -> PathBuf {
    rustop_common::data_dir().join("signal-panel/log.jsonl")
}

/// `$XDG_DATA_HOME/signal-cli/attachments`: where signal-cli saves what it downloads, each
/// file under the `id` its event gives.
pub fn attachments_dir() -> PathBuf {
    rustop_common::data_dir().join("signal-cli/attachments")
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
    /// The paths of the pictures to send with it.
    pictures: Vec<String>,
    /// What it answers, as its record will hold it.
    quote: Option<Value>,
}

/// What kind of picture a file is, by its content: (MIME type, extension, [width, height]).
/// None if it isn't one a client draws.
fn picture_kind(path: &Path) -> Option<(&'static str, &'static str, [u32; 2])> {
    let reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let format = reader.format()?;
    let (width, height) = reader.into_dimensions().ok()?;
    wire::DRAWN.contains(&format.to_mime_type()).then(|| (format.to_mime_type(), format.extensions_str()[0], [width, height]))
}

struct Inner {
    store: Store,
    /// Open for appending and for reading back.
    log: File,
    path: PathBuf,
    /// signal-cli's attachments directory.
    files: PathBuf,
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
    /// Reactions waiting for signal-cli (`react:<n>`): the client, its id, the record to log.
    reacting: HashMap<u64, (u64, i64, Value)>,
    next: u64,
    /// Messages that arrived and haven't been announced yet, as (title, text).
    news: Vec<(String, String)>,
}

fn open_log(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options().create(true).append(true).read(true).mode(0o600).open(path)
}

impl Inner {
    /// Opens the log, drops what has expired at `now` (ms) and replays the rest. The
    /// messages in it are plain text, as signal-cli's own keys beside it are, so both are
    /// readable by this user only.
    fn open(path: PathBuf, files: PathBuf, now: i64) -> std::io::Result<Inner> {
        use std::os::unix::fs::DirBuilderExt;
        if let Some(dir) = path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let mut inner = Inner {
            store: Store::default(),
            log: open_log(&path)?,
            path,
            files,
            status: Status::Connecting,
            account: None,
            rpc: None,
            people: Vec::new(),
            groups: Vec::new(),
            clients: Vec::new(),
            pending: HashMap::new(),
            reacting: HashMap::new(),
            next: 0,
            news: Vec::new(),
        };
        inner.sweep(now, true)?;
        Ok(inner)
    }

    /// The log as it stands, one record per line: what a new client is sent. Disappearing
    /// messages whose time is up at `now` leave the disk too, with their pictures: the log
    /// is rewritten without them and replayed (`replay` does that anyway, to start with).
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
                self.discard(wire::files(&rec));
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

    /// Deletes what signal-cli saved under these names, and the previews it puts beside them.
    // shortcut: a picture two messages share (one forwarded without a new upload) goes with
    // the first of them to go; count its uses if that turns up.
    fn discard(&self, ids: impl IntoIterator<Item = String>) {
        for id in ids {
            let _ = std::fs::remove_file(self.files.join(&id));
            let _ = std::fs::remove_file(self.files.join(format!("{id}.preview")));
        }
    }

    /// One record: into the conversations, onto the disk, out to every client. Of its files
    /// only the pictures a client draws stay, and those of a message it deletes go too.
    fn record(&mut self, rec: Value) {
        let deleted = self.store.apply(&rec);
        let drawn = wire::pictures(&rec);
        self.discard(wire::files(&rec).into_iter().filter(|f| !drawn.contains(f)).chain(deleted));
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

    /// Copies picture `n` of the message sent at `ts` to where signal-cli saves the ones it
    /// receives, and describes it as signal-cli does those: a client draws both alike.
    /// Only now that it went out, so that a refused message leaves no file behind.
    fn keep_picture(&self, path: &str, ts: i64, n: usize) -> Option<Value> {
        let (mime, ext, [width, height]) = picture_kind(Path::new(path))?;
        let id = format!("sent-{ts}-{n}.{ext}");
        use std::os::unix::fs::PermissionsExt;
        let to = self.files.join(&id);
        std::fs::create_dir_all(&self.files).and_then(|()| std::fs::copy(path, &to)).ok()?;
        // For this user only, as signal-cli's own files there are.
        let _ = std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o600));
        Some(json!({ "contentType": mime, "id": id, "width": width, "height": height }))
    }

    fn refuse(&mut self, client: u64, id: i64, why: &str) {
        self.tell_one(client, &wire::answer_line(id, &Err(why.to_owned())));
    }

    /// Hands a message to signal-cli; its answer comes to `on_signal_cli`.
    fn send(&mut self, client: u64, id: i64, chat: String, body: String, pictures: Vec<String>, quote: Option<Value>) {
        // A conversation with no messages yet is a group if signal-cli lists it as one.
        let group = self.store.chat(&chat).map_or_else(|| self.groups.iter().any(|g| g.key == chat), |c| c.group);
        let n = self.next;
        self.next += 1;
        let mut params = wire::send_params(&chat, group, &body, &pictures, quote.as_ref());
        // My own message: the record names no one, signal-cli wants the account.
        if params["quoteAuthor"] == "" {
            params["quoteAuthor"] = json!(self.account);
        }
        match self.call(&format!("send:{n}"), "send", params) {
            Ok(()) => drop(self.pending.insert(n, Pending { client, id, chat, group, body, pictures, quote })),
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

    /// signal-cli is gone. Whether a message or reaction on its way went out is unknown.
    fn stopped(&mut self, why: String) {
        self.rpc = None;
        self.account = None;
        for (_, p) in std::mem::take(&mut self.pending) {
            self.tell_one(p.client, &wire::answer_line(p.id, &Err("signal-cli stopped: check the phone before sending again".into())));
        }
        for (_, (client, id, _)) in std::mem::take(&mut self.reacting) {
            self.refuse(client, id, "signal-cli stopped: check the phone before reacting again");
        }
        self.set_status(Status::Failed(why));
    }

    /// One line of signal-cli's output.
    fn on_signal_cli(&mut self, line: &str) {
        match wire::parse_line(line) {
            Some(Line::Event(ev)) => {
                let other_account = self.account.as_deref().is_some_and(|a| ev["account"].as_str().is_some_and(|e| e != a));
                if !other_account && wire::keep(&ev) {
                    self.news.extend(wire::announcement(&self.store, &ev));
                    self.record(ev);
                } else {
                    self.discard(wire::files(&ev));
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
                    let Ok(n) = n.parse::<u64>() else { return };
                    if let Some((client, id, rec)) = self.reacting.remove(&n) {
                        return match result {
                            Ok(_) => {
                                let chat = rec["reacted"]["chat"].as_str().unwrap_or_default().to_owned();
                                self.record(rec);
                                self.tell_one(client, &wire::answer_line(id, &Ok(chat)));
                            }
                            Err(e) => self.refuse(client, id, &e),
                        };
                    }
                    let Some(p) = self.pending.remove(&n) else { return };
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
                                self.send(p.client, p.id, who, p.body, p.pictures, p.quote);
                                // signal-cli now lists them by ACI.
                                self.ask_directory();
                            }
                            None => self.refuse(p.client, p.id, &format!("{} isn't on Signal", p.chat)),
                        },
                        ("send", Ok(v)) => match v["timestamp"].as_i64() {
                            Some(ts) => {
                                // signal-cli sent it with the conversation's timer; the log entry ends with it.
                                let timer = self.store.timer(&p.chat);
                                let mut sent = json!({ "chat": p.chat, "group": p.group, "ts": ts, "body": p.body, "expiresInSeconds": timer });
                                let kept: Vec<Value> = p.pictures.iter().enumerate().filter_map(|(n, path)| self.keep_picture(path, ts, n)).collect();
                                if kept.len() < p.pictures.len() {
                                    eprintln!("signald: a picture that was sent couldn't be copied to {}", self.files.display());
                                }
                                if !kept.is_empty() {
                                    sent["attachments"] = json!(kept);
                                }
                                if let Some(quote) = p.quote {
                                    sent["quote"] = quote;
                                }
                                self.record(json!({ "sent": sent }));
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
            Ask::Send { id, chat, body, pictures, quote } => {
                if self.status != Status::Connected {
                    return self.refuse(client, id, "Not sent: signal-cli isn't running");
                }
                if body.trim().is_empty() && pictures.is_empty() {
                    return self.refuse(client, id, "Not sent: nothing to send");
                }
                // Pictures only: what a client can draw in the conversation afterwards.
                if let Some(other) = pictures.iter().find(|p| picture_kind(Path::new(p)).is_none()) {
                    return self.refuse(client, id, &format!("Not sent: {other} isn't a picture"));
                }
                let quote = match quote {
                    Some(ts) => {
                        let Some(m) = self.store.chat(&chat).and_then(|c| c.messages.iter().find(|m| m.ts == ts)) else {
                            return self.refuse(client, id, "Not sent: the message you answer is gone");
                        };
                        // Signal's own apps name the newest edit.
                        let mut q = json!({ "id": m.rev, "author": m.sender, "text": m.body });
                        if !m.images.is_empty() {
                            q["attachments"] = m.images.iter().map(|i| json!({ "contentType": i.kind })).collect();
                        }
                        Some(q)
                    }
                    None => None,
                };
                if !chat.starts_with('+') || self.store.chat(&chat).is_some() {
                    return self.send(client, id, chat, body, pictures, quote);
                }
                // A number with no conversation yet. Their answers will name their ACI, so
                // the message goes to that, found first, and both land in one conversation.
                let n = self.next;
                self.next += 1;
                match self.call(&format!("who:{n}"), "getUserStatus", json!({ "recipient": [chat] })) {
                    Ok(()) => drop(self.pending.insert(n, Pending { client, id, chat, group: false, body, pictures, quote })),
                    Err(_) => self.refuse(client, id, "Not sent: signal-cli isn't running"),
                }
            }
            Ask::React { id, chat, ts, emoji, remove } => {
                let Some(account) = self.account.as_deref().filter(|_| self.status == Status::Connected) else {
                    return self.refuse(client, id, "Not sent: signal-cli isn't running");
                };
                if emoji.trim().is_empty() {
                    return self.refuse(client, id, "Not sent: nothing to send");
                }
                let Some((c, m)) = self.store.chat(&chat).and_then(|c| Some((c, c.messages.iter().find(|m| m.ts == ts)?))) else {
                    return self.refuse(client, id, "Not sent: that message is gone");
                };
                let author = if m.outgoing { account } else { &m.sender };
                // Signal's own apps name the newest edit; the record keeps `ts`, which no edit changes.
                let params = wire::reaction_params(&chat, c.group, author, m.rev, &emoji, remove);
                let n = self.next;
                self.next += 1;
                let rec = json!({ "reacted": { "chat": chat, "ts": ts, "emoji": emoji, "remove": remove } });
                match self.call(&format!("react:{n}"), "sendReaction", params) {
                    Ok(()) => drop(self.reacting.insert(n, (client, id, rec))),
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
                        let news = {
                            let mut inner = self.lock();
                            inner.on_signal_cli(&line);
                            std::mem::take(&mut inner.news)
                        };
                        news.iter().for_each(|(title, text)| announce(title, text));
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

/// Announces a message that arrived as a desktop notification, with `notify-send`
/// (`$SIGNALD_NOTIFY` names another program, so that a test doesn't reach the desktop).
// shortcut: every message from someone else is announced: also in a muted conversation, and
// when the panel is showing it. Ask signal-cli for mutes, and the clients what they show,
// if that grates.
fn announce(title: &str, text: &str) {
    let program = std::env::var_os("SIGNALD_NOTIFY").unwrap_or_else(|| "notify-send".into());
    // A notification's text is markup; a message's isn't.
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let sent = Command::new(program).args(["--app-name=Signal", "--", title, &text]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    match sent {
        // Waited for, so that it doesn't stay behind as a zombie.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("signald: can't announce a message: {e}"),
    }
}

/// Starts `signal-cli jsonRpc` (`$SIGNAL_CLI` names another program, for the stand-in in
/// scripts/). With no `-a` it serves every local account and starts receiving at once.
fn start() -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    let program = std::env::var_os("SIGNAL_CLI").unwrap_or_else(|| "signal-cli".into());
    let mut cmd = Command::new(program);
    // Attachments are downloaded, for their pictures. No client draws stories, avatars or
    // stickers.
    cmd.args(["jsonRpc", "--ignore-stories", "--ignore-avatars", "--ignore-stickers"])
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
    let Some(_lock) = rustop_common::lock::acquire(&sock.with_file_name("signald.lock")).map_err(|e| format!("lock: {e}"))? else {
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
    let inner = Inner::open(path.clone(), attachments_dir(), now()).map_err(|e| format!("{}: {e}", path.display()))?;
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

        let mut inner = Inner::open(path.clone(), dir.join("files"), 10_000).unwrap();
        assert!(bodies(&inner).is_empty());
        inner.record(sent(1, "one", 0));
        drop(inner);
        // A crash mid-write leaves half a line, here cut inside a character.
        File::options().append(true).open(&path).unwrap().write_all(b"{\"sent\": {\"chat\": \"+1555\xf0\x9f").unwrap();

        let mut inner = Inner::open(path.clone(), dir.join("files"), 10_000).unwrap();
        inner.record(sent(2, "two", 0));
        assert_eq!(bodies(&Inner::open(path.clone(), dir.join("files"), 10_000).unwrap()), ["one", "two"]);

        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn disappearing_messages_leave_the_disk() {
        let dir = scratch("expiry");
        let path = dir.join("log.jsonl");
        let mut inner = Inner::open(path.clone(), dir.join("files"), 10_000).unwrap();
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
        assert_eq!(bodies(&Inner::open(path, dir.join("files"), 15_000).unwrap()), ["one", "three"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_pictures_stay_and_they_go_with_their_message() {
        let dir = scratch("files");
        let files = dir.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let left = |files: &Path| {
            let mut names: Vec<String> = std::fs::read_dir(files).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        let att = |id: &str, kind: &str| json!({"contentType": kind, "filename": id, "id": id});
        let from_alex = |ts: i64, expires: i64, atts: Value| {
            json!({"envelope": {"sourceNumber": ALEX, "dataMessage": {"timestamp": ts, "expiresInSeconds": expires, "attachments": atts}}})
        };
        let mut inner = Inner::open(dir.join("log.jsonl"), files.clone(), 10_000).unwrap();
        for name in ["kept.jpg", "secret.png", "secret.png.preview", "deleted.jpg", "clip.mp4", "typing.jpg", "mine.txt"] {
            std::fs::write(files.join(name), "x").unwrap();
        }

        // A video isn't drawn, and neither is anything in an event that isn't logged.
        inner.record(from_alex(1, 0, json!([att("kept.jpg", "image/jpeg"), att("clip.mp4", "video/mp4")])));
        inner.record(from_alex(9_000, 5, json!([att("secret.png", "image/png")])));
        inner.record(from_alex(9_500, 0, json!([att("deleted.jpg", "image/jpeg")])));
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "method": "receive", "params": {"envelope": {"typingMessage": {}, "x": att("typing.jpg", "image/jpeg")}}}).to_string());
        assert_eq!(left(&files), ["deleted.jpg", "kept.jpg", "mine.txt", "secret.png", "secret.png.preview"]);

        inner.record(json!({"envelope": {"sourceNumber": ALEX, "dataMessage": {"timestamp": 9_600, "remoteDelete": {"timestamp": 9_500}}}}));
        assert_eq!(left(&files), ["kept.jpg", "mine.txt", "secret.png", "secret.png.preview"]);

        inner.sweep(14_000, false).unwrap();
        assert_eq!(left(&files), ["kept.jpg", "mine.txt"]);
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
        let mut inner = Inner::open(dir.join("log.jsonl"), dir.join("files"), 0).unwrap();
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        inner.clients.push((1, ours));
        let ask = |body: &str| Ask::Send { id: 7, chat: ALEX.into(), body: body.into(), pictures: Vec::new(), quote: None };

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
        inner.on_ask(1, Ask::Send { id: 1, chat: "Ym9vaw==".into(), body: "hello all".into(), pictures: Vec::new(), quote: None });
        let req = pipe.take().remove(0);
        assert_eq!(req["params"]["groupId"], "Ym9vaw==");
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 50}}).to_string());
        assert_eq!(told(&mut theirs), [
            Told::Record(json!({"sent": {"chat": "Ym9vaw==", "group": true, "ts": 50, "body": "hello all", "expiresInSeconds": 0}})),
            Told::Answer { id: 1, result: Ok("Ym9vaw==".into()) },
        ]);

        // A first message to a number: who it is on Signal is asked first, and the message,
        // the name and the answer go by that.
        inner.on_ask(1, Ask::Send { id: 2, chat: "+15552223333".into(), body: "hi Dana".into(), pictures: Vec::new(), quote: None });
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
        inner.on_ask(1, Ask::Send { id: 3, chat: "+15559999999".into(), body: "anyone?".into(), pictures: Vec::new(), quote: None });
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

    #[test]
    fn a_reaction_from_start_to_finish() {
        use wire::Told;
        const CREW: &str = "Y3Jldw==";
        let dir = scratch("reaction");
        let path = dir.join("log.jsonl");
        let mut inner = Inner::open(path.clone(), dir.join("files"), 0).unwrap();
        inner.record(json!({"envelope": {"sourceNumber": ALEX, "dataMessage": {"timestamp": 100, "message": "hello"}}}));
        inner.record(json!({"sent": {"chat": CREW, "group": true, "ts": 200, "body": "hi all", "expiresInSeconds": 0}}));
        inner.record(json!({"envelope": {"sourceNumber": ALEX, "dataMessage": {"timestamp": 210, "message": "hi", "groupInfo": {"groupId": CREW, "groupName": "Crew"}}}}));
        inner.record(json!({"envelope": {"sourceNumber": ALEX, "dataMessage": {"timestamp": 110, "message": "helo"}}}));
        inner.record(json!({"envelope": {"sourceNumber": ALEX, "editMessage": {"targetSentTimestamp": 110, "dataMessage": {"timestamp": 120, "message": "hello"}}}}));
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        inner.clients.push((1, ours));
        let ask = |chat: &str, ts: i64, emoji: &str| Ask::React { id: 7, chat: chat.into(), ts, emoji: emoji.into(), remove: false };
        let refused = |why: &str| [Told::Answer { id: 7, result: Err(why.into()) }];
        let reacted = |chat: &str, ts: i64, emoji: &str| Told::Record(json!({"reacted": {"chat": chat, "ts": ts, "emoji": emoji, "remove": false}}));

        inner.on_ask(1, ask(ALEX, 100, "👍"));
        assert_eq!(told(&mut theirs), refused("Not sent: signal-cli isn't running"));

        let pipe = Pipe::default();
        inner.started(Box::new(pipe.clone()));
        inner.on_signal_cli(r#"{"jsonrpc":"2.0","id":"accounts","result":[{"number":"+15550000000"}]}"#);
        pipe.take();
        told(&mut theirs);

        // To Alex's message: logged and answered once signal-cli has sent it.
        inner.on_ask(1, ask(ALEX, 100, "👍"));
        let reqs = pipe.take();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0]["method"], "sendReaction");
        assert_eq!(reqs[0]["params"], json!({"account": "+15550000000", "recipient": [ALEX], "emoji": "👍", "targetAuthor": ALEX, "targetTimestamp": 100, "remove": false}));
        assert!(told(&mut theirs).is_empty(), "nothing until signal-cli answers");
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": reqs[0]["id"], "result": {"timestamp": 300}}).to_string());
        assert_eq!(told(&mut theirs), [reacted(ALEX, 100, "👍"), Told::Answer { id: 7, result: Ok(ALEX.into()) }]);

        // To my own, here in a group: its author is the account.
        inner.on_ask(1, ask(CREW, 200, "😂"));
        let req = pipe.take().remove(0);
        assert_eq!(req["params"], json!({"account": "+15550000000", "groupId": CREW, "emoji": "😂", "targetAuthor": "+15550000000", "targetTimestamp": 200, "remove": false}));
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 301}}).to_string());
        assert_eq!(told(&mut theirs), [reacted(CREW, 200, "😂"), Told::Answer { id: 7, result: Ok(CREW.into()) }]);

        // To someone else's in the group: its author is that person, not the group.
        inner.on_ask(1, ask(CREW, 210, "😮"));
        let req = pipe.take().remove(0);
        assert_eq!(req["params"], json!({"account": "+15550000000", "groupId": CREW, "emoji": "😮", "targetAuthor": ALEX, "targetTimestamp": 210, "remove": false}));
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 302}}).to_string());
        assert_eq!(told(&mut theirs), [reacted(CREW, 210, "😮"), Told::Answer { id: 7, result: Ok(CREW.into()) }]);

        // And taken back.
        inner.on_ask(1, Ask::React { id: 7, chat: CREW.into(), ts: 210, emoji: "😮".into(), remove: true });
        let req = pipe.take().remove(0);
        assert_eq!(req["params"], json!({"account": "+15550000000", "groupId": CREW, "emoji": "😮", "targetAuthor": ALEX, "targetTimestamp": 210, "remove": true}));
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 303}}).to_string());
        let taken_back = Told::Record(json!({"reacted": {"chat": CREW, "ts": 210, "emoji": "😮", "remove": true}}));
        assert_eq!(told(&mut theirs), [taken_back, Told::Answer { id: 7, result: Ok(CREW.into()) }]);

        // To an edited message: signal-cli is told the edit's timestamp, the record the message's own.
        inner.on_ask(1, ask(ALEX, 110, "👍"));
        let req = pipe.take().remove(0);
        assert_eq!(req["params"]["targetTimestamp"], 120);
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 304}}).to_string());
        assert_eq!(told(&mut theirs), [reacted(ALEX, 110, "👍"), Told::Answer { id: 7, result: Ok(ALEX.into()) }]);

        // Nothing to react to, or with.
        inner.on_ask(1, ask(ALEX, 101, "👍"));
        assert_eq!(told(&mut theirs), refused("Not sent: that message is gone"));
        inner.on_ask(1, ask(ALEX, 100, ""));
        assert_eq!(told(&mut theirs), refused("Not sent: nothing to send"));
        assert!(pipe.take().is_empty());

        // Refused by signal-cli, or cut off by its end: no record.
        inner.on_ask(1, ask(ALEX, 100, "💀"));
        let req = pipe.take().remove(0);
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": -1, "message": "Failed to send reaction"}}).to_string());
        assert_eq!(told(&mut theirs), refused("Failed to send reaction"));
        inner.on_ask(1, ask(ALEX, 100, "💀"));
        inner.stopped("signal-cli stopped".into());
        assert_eq!(told(&mut theirs), [
            Told::Answer { id: 7, result: Err("signal-cli stopped: check the phone before reacting again".into()) },
            Told::Status(Status::Failed("signal-cli stopped".into())),
        ]);

        let again = Inner::open(path, dir.join("files"), 0).unwrap();
        let mine = |emoji: &str| vec![wire::Reaction { emoji: emoji.into(), ..Default::default() }];
        for (chat, reactions) in [(ALEX, [mine("👍"), mine("👍")]), (CREW, [mine("😂"), vec![]])] {
            assert!(again.store.chat(chat).unwrap().messages.iter().map(|m| &m.reactions).eq(&reactions), "{chat}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_reply_from_start_to_finish() {
        use wire::Told;
        const SAM: &str = "22222222-2222-4222-8222-222222222222";
        const ME: &str = "+15550000000";
        let dir = scratch("reply");
        let path = dir.join("log.jsonl");
        let mut inner = Inner::open(path.clone(), dir.join("files"), 0).unwrap();
        inner.record(json!({"envelope": {"sourceUuid": SAM, "dataMessage": {"timestamp": 100, "message": "helo"}}}));
        inner.record(json!({"envelope": {"sourceUuid": SAM, "editMessage": {"targetSentTimestamp": 100, "dataMessage": {"timestamp": 120, "message": "hello"}}}}));
        inner.record(json!({"sent": {"chat": SAM, "group": false, "ts": 200, "body": "hi", "expiresInSeconds": 0}}));
        inner.record(json!({"envelope": {"sourceUuid": SAM, "dataMessage": {"timestamp": 210, "attachments": [{"contentType": "image/png", "id": "a.png"}]}}}));
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        inner.clients.push((1, ours));
        let pipe = Pipe::default();
        inner.started(Box::new(pipe.clone()));
        inner.on_signal_cli(r#"{"jsonrpc":"2.0","id":"accounts","result":[{"number":"+15550000000"}]}"#);
        pipe.take();
        told(&mut theirs);
        let ask = |quote: Option<i64>| Ask::Send { id: 7, chat: SAM.into(), body: "yes".into(), pictures: Vec::new(), quote };

        // (the message answered, what signal-cli is asked, what the record holds): an edited
        // message by its newest edit, mine by the account in the request only, a picture.
        let cases = [
            (100, json!({"quoteTimestamp": 120, "quoteAuthor": SAM, "quoteMessage": "hello"}), json!({"id": 120, "author": SAM, "text": "hello"})),
            (200, json!({"quoteTimestamp": 200, "quoteAuthor": ME, "quoteMessage": "hi"}), json!({"id": 200, "author": "", "text": "hi"})),
            (210, json!({"quoteTimestamp": 210, "quoteAuthor": SAM, "quoteMessage": "", "quoteAttachment": ["image/png"]}), json!({"id": 210, "author": SAM, "text": "", "attachments": [{"contentType": "image/png"}]})),
        ];
        for (n, (ts, asked, logged)) in cases.into_iter().enumerate() {
            inner.on_ask(1, ask(Some(ts)));
            let req = pipe.take().remove(0);
            let mut params = json!({"account": ME, "recipient": [SAM], "message": "yes"});
            params.as_object_mut().unwrap().extend(asked.as_object().unwrap().clone());
            assert_eq!(req["params"], params);
            let at = 300 + n as i64;
            inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": at}}).to_string());
            assert_eq!(told(&mut theirs), [
                Told::Record(json!({"sent": {"chat": SAM, "group": false, "ts": at, "body": "yes", "expiresInSeconds": 0, "quote": logged}})),
                Told::Answer { id: 7, result: Ok(SAM.into()) },
            ]);
        }

        // The message answered is gone: nothing goes out.
        inner.on_ask(1, ask(Some(101)));
        assert!(pipe.take().is_empty());
        assert_eq!(told(&mut theirs), [Told::Answer { id: 7, result: Err("Not sent: the message you answer is gone".into()) }]);

        // No reply: no trace of a quote, in the request or the record.
        inner.on_ask(1, ask(None));
        let req = pipe.take().remove(0);
        assert_eq!(req["params"], json!({"account": ME, "recipient": [SAM], "message": "yes"}));
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 400}}).to_string());
        assert_eq!(told(&mut theirs)[0], Told::Record(json!({"sent": {"chat": SAM, "group": false, "ts": 400, "body": "yes", "expiresInSeconds": 0}})));

        let again = Inner::open(path, dir.join("files"), 0).unwrap();
        let quotes: Vec<_> = again.store.chat(SAM).unwrap().messages.iter().map(|m| m.quote.clone()).collect();
        let quote = |ts: i64, who: &str, text: &str, photo: bool| Some(wire::Quote { ts, who: who.into(), text: text.into(), photo });
        assert_eq!(quotes, [None, None, None, quote(120, SAM, "hello", false), quote(200, "", "hi", false), quote(210, SAM, "", true), None]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_picture_goes_out_and_a_copy_stays() {
        use wire::Told;
        const SAM: &str = "22222222-2222-4222-8222-222222222222";
        let dir = scratch("picture");
        let mut inner = Inner::open(dir.join("log.jsonl"), dir.join("files"), 0).unwrap();
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        inner.clients.push((1, ours));
        let pipe = Pipe::default();
        inner.started(Box::new(pipe.clone()));
        inner.on_signal_cli(r#"{"jsonrpc":"2.0","id":"accounts","result":[{"number":"+15550000000"}]}"#);
        pipe.take();
        told(&mut theirs);
        // What a file is called says nothing.
        let (shot, notes) = (dir.join("shot"), dir.join("notes.png"));
        image::RgbaImage::new(4, 3).save_with_format(&shot, image::ImageFormat::Png).unwrap();
        std::fs::write(&notes, "not a picture").unwrap();
        let ask = |file: &Path| Ask::Send { id: 7, chat: SAM.into(), body: String::new(), pictures: vec![file.to_str().unwrap().into()], quote: None };
        let kept = || std::fs::read_dir(dir.join("files")).map_or(0, |files| files.count());

        inner.on_ask(1, ask(&notes));
        assert!(pipe.take().is_empty());
        assert_eq!(told(&mut theirs), [Told::Answer { id: 7, result: Err(format!("Not sent: {} isn't a picture", notes.display())) }]);

        // Refused by signal-cli, it leaves no file.
        inner.on_ask(1, ask(&shot));
        let req = pipe.take().remove(0);
        assert_eq!((&req["params"]["message"], &req["params"]["attachments"]), (&json!(""), &json!([shot])));
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": -1, "message": "Unregistered user"}}).to_string());
        assert_eq!((told(&mut theirs).len(), kept()), (1, 0));

        // Sent, it is copied beside the pictures signal-cli saves and named in the record.
        inner.on_ask(1, ask(&shot));
        let req = pipe.take().remove(0);
        inner.on_signal_cli(&json!({"jsonrpc": "2.0", "id": req["id"], "result": {"timestamp": 200}}).to_string());
        let picture = json!({"contentType": "image/png", "id": "sent-200-0.png", "width": 4, "height": 3});
        assert_eq!(told(&mut theirs), [
            Told::Record(json!({"sent": {"chat": SAM, "group": false, "ts": 200, "body": "", "expiresInSeconds": 0, "attachments": [picture]}})),
            Told::Answer { id: 7, result: Ok(SAM.into()) },
        ]);
        assert_eq!(std::fs::read(dir.join("files/sent-200-0.png")).unwrap(), std::fs::read(&shot).unwrap());
        assert_eq!(inner.store.chat(SAM).unwrap().messages[0].images[0].id, "sent-200-0.png");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
