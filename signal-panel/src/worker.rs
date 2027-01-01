//! The panel's side of signald's socket, off the UI thread: one thread reads what signald
//! tells (the log, then every change) and connects again when it goes away; another
//! writes the panel's requests.

use eframe::egui;
use serde_json::Value;
use signal_panel::daemon::socket_path;
use signal_panel::wire::{self, Ask, Entry, Store, Told};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often a signald that isn't there is tried again.
const RETRY: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum Req {
    /// `pictures` are files' paths, `quote` the `ts` of the message it answers.
    Send { key: String, body: String, pictures: Vec<String>, quote: Option<i64> },
    /// React to the message `ts` of the conversation, or `remove` my reaction there.
    React { key: String, ts: i64, emoji: String, remove: bool },
    /// Save the clipboard's picture as the file `to`. `text` is what the paste gave as
    /// text, to hand back if there is no picture after all.
    Paste { to: PathBuf, text: String },
    /// Open the file browser for a picture to send.
    Browse,
    /// Open a link.
    Open(String),
    /// The conversation with this key has been read.
    Read(String),
}

#[derive(Debug)]
pub enum Reply {
    /// The conversations as signald's log has them: on connecting, and again after signald
    /// has been away.
    Loaded(Store),
    /// signal-cli as signald has it, or (Err) why signald can't be reached.
    Status(Result<wire::Status, String>),
    /// A change, to apply.
    Event(Value),
    /// Who a conversation can be started with.
    Directory(Vec<Entry>),
    /// The key of the conversation the message went to, or why it didn't go.
    Sent(Result<String, String>),
    /// The reaction went out, or why it didn't.
    Reacted(Result<(), String>),
    /// The file the clipboard's picture is in now, or (Err) the text that was pasted.
    Pasted(Result<PathBuf, String>),
    /// The file chosen in the file browser (None: it was closed without one), or why it
    /// didn't open.
    Picked(Result<Option<PathBuf>, String>),
    /// The link is open, or why it isn't.
    Opened(Result<(), String>),
}

/// Asks for a picture's file with the desktop's file chooser (zenity shows the portal's),
/// and waits for the answer.
fn browse() -> Result<Option<PathBuf>, String> {
    // GTK matches the case as written.
    let filter = "--file-filter=Pictures | *.png *.jpg *.jpeg *.webp *.gif *.PNG *.JPG *.JPEG *.WEBP *.GIF";
    let start = format!("--filename={}/Pictures/", std::env::var("HOME").unwrap_or_default());
    let chooser = Command::new("zenity").args(["--file-selection", "--title=Send a picture", filter, &start]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let out = chooser.map_err(|e| format!("Can't open the file browser: zenity: {e}"))?;
    let file = String::from_utf8_lossy(&out.stdout);
    let file = file.trim_end_matches('\n');
    // Closed without a file, it fails and prints nothing.
    Ok((out.status.success() && !file.is_empty()).then(|| PathBuf::from(file)))
}

/// Writes the clipboard's picture to `to`, as the PNG its owner offers. egui hands over
/// decoded pixels at best, and plain text when the clipboard also describes the picture in
/// HTML, as a browser's does.
fn paste_picture(to: &Path) -> bool {
    let Ok(file) = std::fs::File::create(to) else { return false };
    let pasted = Command::new("wl-paste").args(["--type", "image/png"]).stdin(Stdio::null()).stdout(file).stderr(Stdio::null()).status();
    let ok = pasted.is_ok_and(|s| s.success());
    if !ok {
        let _ = std::fs::remove_file(to);
    }
    ok
}

/// The answer to the request `id`: to the message on its way (there is one at most, `last_send`
/// the newest), else to a reaction.
fn answer(id: i64, last_send: i64, result: Result<String, String>) -> Reply {
    if id == last_send { Reply::Sent(result) } else { Reply::Reacted(result.map(drop)) }
}

pub fn spawn(ctx: egui::Context) -> (Sender<Req>, Receiver<Reply>) {
    let (req_tx, req_rx) = std::sync::mpsc::channel::<Req>();
    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
    // The connection while there is one, for the writer.
    let link: Arc<Mutex<Option<UnixStream>>> = Arc::default();

    // The id of the newest send, for the reader to know its answer by.
    let last_send: Arc<AtomicI64> = Arc::default();

    let (replies, repaint, writer_link, sends) = (reply_tx.clone(), ctx.clone(), Arc::clone(&link), Arc::clone(&last_send));
    std::thread::spawn(move || {
        let mut id = 0;
        for req in req_rx {
            let (ask, answered) = match req {
                Req::Send { key, body, pictures, quote } => {
                    id += 1;
                    sends.store(id, Ordering::Relaxed);
                    (Ask::Send { id, chat: key, body, pictures, quote }, true)
                }
                Req::React { key, ts, emoji, remove } => {
                    id += 1;
                    (Ask::React { id, chat: key, ts, emoji, remove }, true)
                }
                Req::Paste { to, text } => {
                    let _ = replies.send(Reply::Pasted(if paste_picture(&to) { Ok(to) } else { Err(text) }));
                    repaint.request_repaint();
                    continue;
                }
                Req::Browse => {
                    // On a thread of its own: the file browser is open for as long as it is looked at.
                    let (replies, repaint) = (replies.clone(), repaint.clone());
                    std::thread::spawn(move || {
                        let _ = replies.send(Reply::Picked(browse()));
                        repaint.request_repaint();
                    });
                    continue;
                }
                Req::Open(url) => {
                    // On a thread of its own: the portal may ask with which program.
                    let (replies, repaint) = (replies.clone(), repaint.clone());
                    std::thread::spawn(move || {
                        let _ = replies.send(Reply::Opened(rustop_common::links::open(&url)));
                        repaint.request_repaint();
                    });
                    continue;
                }
                Req::Read(key) => (Ask::Read { chat: key }, false),
            };
            let mut link = writer_link.lock().unwrap_or_else(|e| e.into_inner());
            let written = link.as_mut().is_some_and(|s| writeln!(s, "{}", ask.line()).is_ok());
            if !written && answered {
                let _ = replies.send(answer(id, sends.load(Ordering::Relaxed), Err("Not sent: signald isn't running".into())));
                repaint.request_repaint();
            }
        }
    });

    std::thread::spawn(move || {
        let reply = |r: Reply| {
            let alive = reply_tx.send(r).is_ok();
            ctx.request_repaint();
            alive
        };
        // Said once per outage, not on every retry: the panel repaints only on news.
        let mut down = false;
        loop {
            let alive = match UnixStream::connect(socket_path()) {
                Ok(stream) => {
                    down = false;
                    *link.lock().unwrap_or_else(|e| e.into_inner()) = stream.try_clone().ok();
                    session(stream, &last_send, &reply);
                    *link.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    reply(Reply::Status(Err("signald stopped".into())))
                }
                Err(_) if !down => {
                    down = true;
                    reply(Reply::Status(Err("signald isn't running: systemctl --user start signald".into())))
                }
                Err(_) => true,
            };
            if !alive {
                return;
            }
            std::thread::sleep(RETRY);
        }
    });
    (req_tx, reply_rx)
}

/// One connection, until signald closes it: the log is replayed here, off the UI thread,
/// up to the first status line; what follows is passed on as it comes.
fn session(stream: UnixStream, last_send: &AtomicI64, reply: &impl Fn(Reply) -> bool) {
    let mut replay = Some(Store::default());
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let alive = match wire::parse_told(&line) {
            Some(Told::Record(rec)) => match &mut replay {
                Some(store) => {
                    store.apply(&rec);
                    true
                }
                None => reply(Reply::Event(rec)),
            },
            Some(Told::Status(status)) => replay.take().is_none_or(|store| reply(Reply::Loaded(store))) && reply(Reply::Status(Ok(status))),
            Some(Told::Directory(entries)) => reply(Reply::Directory(entries)),
            Some(Told::Answer { id, result }) => reply(answer(id, last_send.load(Ordering::Relaxed), result)),
            None => true,
        };
        if !alive {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_the_sends_or_a_reactions() {
        // A message went out as 2, with reactions before and after it.
        assert!(matches!(answer(2, 2, Ok("chat".into())), Reply::Sent(Ok(chat)) if chat == "chat"));
        assert!(matches!(answer(1, 2, Ok("chat".into())), Reply::Reacted(Ok(()))));
        assert!(matches!(answer(3, 2, Err("no".into())), Reply::Reacted(Err(e)) if e == "no"));
    }
}
