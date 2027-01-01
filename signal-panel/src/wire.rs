//! signal-cli's JSON-RPC lines, signald's log records and the lines on signald's socket,
//! reduced to conversations. No egui, no files, no subprocesses. Decoding is forgiving: a
//! missing field is empty.
//!
//! signal-cli keeps no messages, so signald logs what it receives, and a client builds
//! its conversations by applying that log. A log line is either the `params` of a
//! `receive` notification, as signal-cli wrote it, or one of signald's own records:
//! `{"sent": {"chat", "group", "ts", "body", "expiresInSeconds", "attachments", "quote"}}`,
//! `{"reacted": {"chat", "ts", "emoji", "remove"}}`, `{"read": {"chat", "ts"}}`,
//! `{"names": {id: name}}`.
//!
//! A picture is not in the log: signal-cli saves it as a file, and an event names that file.
//! signald saves a picture it sent beside those, and names it in `attachments` the same way.

use chrono::{DateTime, Local, NaiveDateTime};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    /// When it was first sent, in ms: its place in the conversation.
    pub ts: i64,
    /// The timestamp of its newest edit, which a later edit may name; `ts` until edited.
    pub rev: i64,
    pub body: String,
    pub outgoing: bool,
    /// Who wrote an incoming message (their ACI, or their number without one); empty for mine.
    pub sender: String,
    /// The sender's profile name as the envelope gave it, for people not in the contacts.
    pub sender_name: String,
    /// One a person at most, in the order they came.
    pub reactions: Vec<Reaction>,
    pub images: Vec<Image>,
    /// What it answers, if it is a reply.
    pub quote: Option<Quote>,
}

impl Message {
    /// Whether a quote, reaction, edit or delete that names `ts` means this message.
    fn named(&self, ts: i64) -> bool {
        self.ts == ts || self.rev == ts
    }
}

/// The message a reply answers, as the reply gives it: the original may not be here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quote {
    /// The original's `ts`, or its `rev` at the time: see `Chat::named`.
    pub ts: i64,
    /// Who wrote the original (their ACI, or their number without one); empty for me.
    pub who: String,
    /// Its text, then a line for each attachment the panel can't draw.
    pub text: String,
    /// Whether it had a picture a client draws.
    pub photo: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reaction {
    /// Who reacted (their ACI, or their number without one); empty for mine.
    pub who: String,
    /// Their profile name as the envelope gave it, for people not in the contacts.
    pub name: String,
    pub emoji: String,
}

/// Everyone who reacted to a message with the same emoji.
#[derive(Debug, Clone, PartialEq)]
pub struct Tally {
    pub emoji: String,
    /// Their names, "You" for me.
    pub who: Vec<String>,
    /// Whether I am one of them.
    pub mine: bool,
}

/// A picture in a message.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Image {
    /// Its file's name in signal-cli's attachments directory.
    pub id: String,
    /// What to call it where it can't be drawn.
    pub name: String,
    /// Its MIME type, one of `DRAWN`.
    pub kind: String,
    /// Width and height in pixels; 0 where the sender didn't say.
    pub size: [f32; 2],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chat {
    /// A group's id (base64), or the other person's ACI (their number without one).
    pub key: String,
    pub group: bool,
    /// A name from the messages themselves, used until the contacts or groups give one.
    pub name: String,
    /// Sorted by `ts`.
    pub messages: Vec<Message>,
    /// Everything up to here has been read, on this device or another.
    pub read_ts: i64,
}

impl Chat {
    pub fn last_ts(&self) -> i64 {
        self.messages.last().map_or(0, |m| m.ts)
    }

    pub fn unread(&self) -> bool {
        self.unread_messages().next().is_some()
    }

    /// The message a quote, reaction or edit names, by when it was sent or last edited.
    pub fn named(&self, ts: i64) -> Option<&Message> {
        // From the newest: what is answered is mostly near the end.
        self.messages.iter().rev().find(|m| m.named(ts))
    }

    fn unread_messages(&self) -> impl Iterator<Item = &Message> {
        self.messages.iter().rev().take_while(|m| m.ts > self.read_ts).filter(|m| !m.outgoing)
    }
}

/// Every conversation, built by applying log records in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Store {
    chats: Vec<Chat>,
    /// Names from signal-cli's contacts and groups, by ACI, number or group id.
    names: HashMap<String, String>,
    /// Each conversation's disappearing-messages timer in seconds (0: off), by its key.
    timers: HashMap<String, i64>,
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}

/// `sourceUuid`, else `sourceNumber` (and so on for other prefixes): 18 of 64 contacts
/// here had no ACI.
fn id(v: &Value, prefix: &str) -> String {
    let uuid = s(v, &format!("{prefix}Uuid"));
    if uuid.is_empty() { s(v, &format!("{prefix}Number")) } else { uuid }
}

/// The kinds of picture a client can draw.
pub const DRAWN: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];

/// Whether signal-cli's name for an attachment's file is only a name. Part of it comes
/// from the sender's own file name, and it is joined to a directory here.
fn plain(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.contains(['/', '\0'])
}

fn attachment_name(a: &Value) -> &str {
    a["filename"].as_str().or(a["contentType"].as_str()).unwrap_or("attachment")
}

/// An attachment of data message `d` as a picture to draw, if it is one. A view-once
/// picture isn't: it is for the phone.
fn picture(d: &Value, a: &Value) -> Option<Image> {
    let id = a["id"].as_str().filter(|id| plain(id) && d["viewOnce"] != true)?;
    let side = |k: &str| a[k].as_f64().unwrap_or(0.0).max(0.0) as f32;
    let kind = a["contentType"].as_str().filter(|k| DRAWN.contains(k))?;
    Some(Image { id: id.to_owned(), name: attachment_name(a).to_owned(), kind: kind.to_owned(), size: [side("width"), side("height")] })
}

fn attachments(d: &Value) -> impl Iterator<Item = &Value> {
    d["attachments"].as_array().into_iter().flatten()
}

/// What a message shows besides its pictures: its text, then a line for each thing the
/// panel can't draw.
// shortcut: other attachments and stickers are named, not shown; draw or open them if
// they matter here.
fn body(d: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(t) = d["message"].as_str().filter(|t| !t.is_empty()) {
        parts.push(t.to_owned());
    }
    for a in attachments(d).filter(|a| picture(d, a).is_none()) {
        parts.push(format!("[{}]", attachment_name(a)));
    }
    if d["sticker"].is_object() {
        parts.push("[sticker]".to_owned());
    }
    parts.join("\n")
}

impl Store {
    /// Applies one log record. What comes back are the pictures of messages their author
    /// deleted with it: files nothing shows any more.
    pub fn apply(&mut self, rec: &Value) -> Vec<String> {
        for (k, v) in rec["names"].as_object().into_iter().flatten() {
            if let Some(name) = v.as_str() {
                self.names.insert(k.clone(), name.to_owned());
            }
        }
        if let (Some(c), Some(ts)) = (self.chat_mut(&s(&rec["read"], "chat")), rec["read"]["ts"].as_i64()) {
            c.read_ts = c.read_ts.max(ts);
        }
        let sent = &rec["sent"];
        if let Some(ts) = sent["ts"].as_i64() {
            let images = attachments(sent).filter_map(|a| picture(sent, a)).collect();
            let key = s(sent, "chat");
            let quote = self.quote(&key, &sent["quote"], &[]);
            let m = Message { ts, rev: ts, body: s(sent, "body"), outgoing: true, images, quote, ..Default::default() };
            self.insert(&key, sent["group"].as_bool().unwrap_or(false), "", m);
        }

        let reacted = &rec["reacted"];
        self.react(&s(reacted, "chat"), reacted["ts"].as_i64(), Reaction { emoji: s(reacted, "emoji"), ..Default::default() }, reacted["remove"] == true);

        let env = &rec["envelope"];
        let ts = env["timestamp"].as_i64().unwrap_or(0);
        let from = (id(env, "source"), s(env, "sourceName"));
        // What I sent from another device: the data message's fields sit in sentMessage itself.
        let synced = &env["syncMessage"]["sentMessage"];
        let to = id(synced, "destination");
        let account = s(rec, "account");
        let mut gone = self.data(synced, &to, None, ts, &[&account, &s(env, "sourceUuid"), &s(env, "sourceNumber")]);
        self.edit(&synced["editMessage"], &to, "");
        gone.extend(self.data(&env["dataMessage"], &from.0, Some(&from), ts, &[&account]));
        self.edit(&env["editMessage"], &from.0, &from.0);
        for r in env["syncMessage"]["readMessages"].as_array().into_iter().flatten() {
            let (who, at) = (id(r, "sender"), r["timestamp"].as_i64().unwrap_or(0));
            for c in &mut self.chats {
                if c.messages.iter().any(|m| m.ts == at && m.sender == who) {
                    c.read_ts = c.read_ts.max(at);
                }
            }
        }
        gone
    }

    /// One data message: `peer` is the other person in a one-to-one conversation and
    /// `author` (id, profile name) who wrote it, None when I did; `me` are
    /// ids known to be mine. Returns the pictures of the messages it deletes.
    fn data(&mut self, d: &Value, peer: &str, author: Option<&(String, String)>, envelope_ts: i64, me: &[&str]) -> Vec<String> {
        let group = d["groupInfo"]["groupId"].as_str();
        let key = group.unwrap_or(peer);
        if !d.is_object() || key.is_empty() {
            return Vec::new();
        }
        let who = author.map_or("", |a| a.0.as_str());
        let reaction = &d["reaction"];
        if reaction.is_object() {
            let r = Reaction { who: who.to_owned(), name: author.map(|a| a.1.clone()).unwrap_or_default(), emoji: s(reaction, "emoji") };
            self.react(key, reaction["targetSentTimestamp"].as_i64(), r, reaction["isRemove"] == true);
            return Vec::new();
        }
        let delete = &d["remoteDelete"];
        if let Some(t) = delete["targetTimestamp"].as_i64().or(delete["timestamp"].as_i64()) {
            let Some(c) = self.chat_mut(key) else { return Vec::new() };
            // Only the author can delete a message.
            let (deleted, kept) = std::mem::take(&mut c.messages).into_iter().partition(|m| m.named(t) && m.sender == who);
            c.messages = kept;
            return Vec::into_iter(deleted).flat_map(|m| m.images).map(|i| i.id).collect();
        }
        let body = body(d);
        let images: Vec<Image> = attachments(d).filter_map(|a| picture(d, a)).collect();
        let shows = !body.is_empty() || !images.is_empty();
        if let Some(secs) = d["expiresInSeconds"].as_i64().filter(|_| shows || d["isExpirationUpdate"] == true) {
            self.timers.insert(key.to_owned(), secs);
        }
        // Group changes, timer changes and the like carry nothing to show.
        if !shows {
            return Vec::new();
        }
        let ts = d["timestamp"].as_i64().unwrap_or(envelope_ts);
        let hint = match group {
            Some(_) => s(&d["groupInfo"], "groupName"),
            None => author.map(|a| a.1.clone()).unwrap_or_default(),
        };
        let m = Message {
            ts,
            rev: ts,
            body,
            outgoing: author.is_none(),
            sender: who.to_owned(),
            sender_name: author.map(|a| a.1.clone()).unwrap_or_default(),
            reactions: Vec::new(),
            images,
            quote: self.quote(key, &d["quote"], me),
        };
        self.insert(key, group.is_some(), &hint, m);
        Vec::new()
    }

    /// The quote `q` of a message in conversation `key`; None without the id that says which
    /// message it quotes. I wrote that one if its author is among `me`, or if it is here as mine.
    fn quote(&self, key: &str, q: &Value, me: &[&str]) -> Option<Quote> {
        let ts = q["id"].as_i64()?;
        let authors = [s(q, "authorUuid"), s(q, "authorNumber"), s(q, "author")];
        let mut authors = authors.iter().filter(|a| !a.is_empty());
        let mine = authors.clone().any(|a| me.contains(&a.as_str())) || self.chat(key).and_then(|c| c.named(ts)).is_some_and(|m| m.outgoing);
        let who = if mine { String::new() } else { authors.next().cloned().unwrap_or_default() };
        // Going by the type alone: a quote's attachment has no file, a thumbnail at most.
        let (drawn, others): (Vec<&Value>, Vec<&Value>) = attachments(q).partition(|a| a["contentType"].as_str().is_some_and(|k| DRAWN.contains(&k)));
        let text = Some(s(q, "text")).filter(|t| !t.is_empty());
        let parts: Vec<String> = text.into_iter().chain(others.into_iter().map(|a| format!("[{}]", attachment_name(a)))).collect();
        Some(Quote { ts, who, text: parts.join("\n"), photo: !drawn.is_empty() })
    }

    /// A reaction takes the place of the one its author had on that message, or only takes
    /// that one away.
    fn react(&mut self, key: &str, target: Option<i64>, r: Reaction, remove: bool) {
        let Some(m) = self.find(key, target) else { return };
        m.reactions.retain(|old| old.who != r.who);
        if !remove {
            m.reactions.push(r);
        }
    }

    /// An edit replaces the text of a message its own author (`who`, empty for me) wrote;
    /// its pictures stay.
    fn edit(&mut self, e: &Value, peer: &str, who: &str) {
        let d = &e["dataMessage"];
        let key = d["groupInfo"]["groupId"].as_str().unwrap_or(peer);
        let text = body(d);
        if let Some(m) = self.find(key, e["targetSentTimestamp"].as_i64()).filter(|m| m.sender == who && !text.is_empty()) {
            m.body = text;
            m.rev = d["timestamp"].as_i64().unwrap_or(m.rev);
        }
    }

    fn insert(&mut self, key: &str, group: bool, hint: &str, m: Message) {
        if key.is_empty() {
            return;
        }
        if self.chat_mut(key).is_none() {
            self.chats.push(Chat { key: key.to_owned(), group, ..Default::default() });
        }
        let Some(c) = self.chat_mut(key) else { return };
        if !hint.is_empty() {
            c.name = hint.to_owned();
        }
        if m.outgoing {
            // Answering means having read what came before.
            c.read_ts = c.read_ts.max(m.ts);
        }
        let at = c.messages.partition_point(|o| o.ts <= m.ts);
        // signal-cli can deliver an envelope twice (it retries what it had cached).
        if !c.messages[..at].iter().rev().take_while(|o| o.ts == m.ts).any(|o| o.sender == m.sender) {
            c.messages.insert(at, m);
        }
    }

    fn chat_mut(&mut self, key: &str) -> Option<&mut Chat> {
        self.chats.iter_mut().find(|c| c.key == key)
    }

    pub fn chat(&self, key: &str) -> Option<&Chat> {
        self.chats.iter().find(|c| c.key == key)
    }

    /// The message in a conversation that a reaction, edit or delete names.
    fn find(&mut self, key: &str, target: Option<i64>) -> Option<&mut Message> {
        let t = target?;
        self.chat_mut(key)?.messages.iter_mut().find(|m| m.named(t))
    }

    /// Conversations, newest first.
    pub fn recent(&self) -> Vec<&Chat> {
        let mut chats: Vec<&Chat> = self.chats.iter().collect();
        chats.sort_by_key(|c| std::cmp::Reverse(c.last_ts()));
        chats
    }

    pub fn name<'a>(&'a self, c: &'a Chat) -> &'a str {
        match self.names.get(&c.key) {
            Some(name) => name,
            None if c.name.is_empty() => &c.key,
            None => &c.name,
        }
    }

    pub fn sender_name<'a>(&'a self, m: &'a Message) -> &'a str {
        self.person(&m.sender, &m.sender_name)
    }

    /// Who wrote what `q`, a quote in conversation `c`, quotes: "You" for me.
    pub fn quoted_name(&self, c: &Chat, q: &Quote) -> String {
        if q.who.is_empty() {
            return "You".to_owned();
        }
        self.person(&q.who, c.named(q.ts).map_or("", |m| &m.sender_name)).to_owned()
    }

    /// Someone's name as the contacts have it, else as the envelope `given` it, else their id.
    fn person<'a>(&'a self, id: &'a str, given: &'a str) -> &'a str {
        match self.names.get(id) {
            Some(name) => name,
            None if given.is_empty() => id,
            None => given,
        }
    }

    /// A message's reactions by emoji, in the order each first came.
    pub fn tally(&self, m: &Message) -> Vec<Tally> {
        let mut tallies: Vec<Tally> = Vec::new();
        for r in &m.reactions {
            let mine = r.who.is_empty();
            let name = if mine { "You" } else { self.person(&r.who, &r.name) };
            match tallies.iter_mut().find(|t| same_emoji(&t.emoji, &r.emoji)) {
                Some(t) => {
                    t.who.push(name.to_owned());
                    t.mine |= mine;
                }
                None => tallies.push(Tally { emoji: r.emoji.clone(), who: vec![name.to_owned()], mine }),
            }
        }
        tallies
    }

    /// An empty store that keeps what the log doesn't hold, the timers signal-cli reported:
    /// what to replay a rewritten log into.
    pub fn emptied(&self) -> Store {
        Store { timers: self.timers.clone(), ..Default::default() }
    }

    /// The disappearing-messages timer a message sent to this conversation gets, in seconds.
    pub fn timer(&self, key: &str) -> i64 {
        self.timers.get(key).copied().unwrap_or(0)
    }

    /// Timers as signal-cli's contacts and groups have them now.
    pub fn set_timers(&mut self, timers: Vec<(String, i64)>) {
        self.timers.extend(timers);
    }

    /// The name signal-cli's contacts or groups gave this ACI, number or group id.
    pub fn known_name(&self, key: &str) -> Option<&str> {
        self.names.get(key).map(String::as_str)
    }

    /// Takes names from signal-cli's contacts and groups. The ones that are new come back
    /// as a record to log, so the next opening has them before signal-cli answers.
    pub fn learn(&mut self, names: Vec<(String, String)>) -> Option<Value> {
        let new: serde_json::Map<String, Value> = names
            .into_iter()
            .filter(|(k, name)| !name.is_empty() && self.names.get(k) != Some(name))
            .map(|(k, name)| (k, Value::String(name)))
            .collect();
        if new.is_empty() {
            return None;
        }
        let rec = json!({ "names": new });
        self.apply(&rec);
        Some(rec)
    }
}

/// Whether two emoji are one: ❤ and ❤️ are, as some clients leave out the variation selector.
pub fn same_emoji(a: &str, b: &str) -> bool {
    let plain = |c: &char| *c != '\u{fe0f}';
    a.chars().filter(plain).eq(b.chars().filter(plain))
}

/// When a log record's message disappears, in ms; None if it never does. Once past, the
/// record is dropped from the log.
// shortcut: counted from when it was sent. Signal counts from when it was read, so here a
// message can go before its time; the phone still has it until then.
pub fn expires_at(rec: &Value) -> Option<i64> {
    let env = &rec["envelope"];
    data_messages(rec)
        .into_iter()
        .find_map(|d| {
            let secs = d["expiresInSeconds"].as_i64().filter(|secs| *secs > 0)?;
            let ts = d["timestamp"].as_i64().or(d["ts"].as_i64()).or(env["timestamp"].as_i64())?;
            Some(ts.saturating_add(secs.saturating_mul(1000)))
        })
}

/// What to announce for an event, as a notification's (title, text): a message someone
/// else wrote that `store`, as it was before the event, doesn't hold yet. Nothing for what
/// I sent, nor for reactions, edits and deletions.
pub fn announcement(store: &Store, ev: &Value) -> Option<(String, String)> {
    let env = &ev["envelope"];
    let d = &env["dataMessage"];
    if d["reaction"].is_object() || d["remoteDelete"].is_object() {
        return None;
    }
    let text = match body(d) {
        text if !text.is_empty() => text,
        _ if attachments(d).any(|a| picture(d, a).is_some()) => "Photo".to_owned(),
        _ => return None,
    };
    let who = id(env, "source");
    let ts = d["timestamp"].as_i64().or(env["timestamp"].as_i64());
    let group = d["groupInfo"]["groupId"].as_str();
    let chat = store.chat(group.unwrap_or(&who));
    // signal-cli can deliver an envelope twice.
    if chat.is_some_and(|c| c.messages.iter().any(|m| Some(m.ts) == ts && m.sender == who)) {
        return None;
    }
    let name = store.known_name(&who).or(env["sourceName"].as_str().filter(|n| !n.is_empty())).unwrap_or(&who);
    Some(match group {
        Some(_) => (chat.map(|c| store.name(c).to_owned()).unwrap_or_else(|| s(&d["groupInfo"], "groupName")), format!("{name}: {text}")),
        None => (name.to_owned(), text),
    })
}

/// The messages a record can carry: one received or its edit, one I sent from another
/// device or its edit, one sent through signald.
fn data_messages(rec: &Value) -> [&Value; 5] {
    let env = &rec["envelope"];
    let synced = &env["syncMessage"]["sentMessage"];
    [&env["dataMessage"], &env["editMessage"]["dataMessage"], synced, &synced["editMessage"]["dataMessage"], &rec["sent"]]
}

/// The name of every file saved for a record: what signal-cli may have saved for an event
/// (attachments, and the thumbnails of link previews, quotes and shared contacts), and the
/// pictures signald kept of a message it sent.
pub fn files(rec: &Value) -> Vec<String> {
    // Wherever it sits, signal-cli writes an attachment as an object with these two fields.
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if let Some(id) = o.get("id").and_then(Value::as_str).filter(|id| plain(id) && o.contains_key("contentType")) {
                    out.push(id.to_owned());
                }
                o.values().for_each(|v| walk(v, out));
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(rec, &mut out);
    out
}

/// Those of an event's files that a client draws. Nothing shows the others.
pub fn pictures(rec: &Value) -> Vec<String> {
    data_messages(rec).into_iter().flat_map(|d| attachments(d).filter_map(move |a| picture(d, a))).map(|i| i.id).collect()
}

/// A conversation's unread messages by sender: what the read receipts name.
pub fn unread_by_sender(c: &Chat) -> Vec<(String, Vec<i64>)> {
    let mut by: Vec<(String, Vec<i64>)> = Vec::new();
    for m in c.unread_messages() {
        match by.iter_mut().find(|(who, _)| *who == m.sender) {
            Some((_, ts)) => ts.push(m.ts),
            None => by.push((m.sender.clone(), vec![m.ts])),
        }
    }
    by
}

/// One line of signal-cli's output.
#[derive(Debug, PartialEq)]
pub enum Line {
    /// The `params` of a `receive` notification.
    Event(Value),
    /// The answer to the request with this id; Err is signal-cli's message.
    Answer { id: String, result: Result<Value, String> },
}

pub fn parse_line(line: &str) -> Option<Line> {
    let mut v: Value = serde_json::from_str(line).ok()?;
    if v["method"] == "receive" {
        return Some(Line::Event(v["params"].take()));
    }
    let id = v["id"].as_str()?.to_owned();
    let result = match v["error"]["message"].as_str() {
        Some(e) => Err(e.to_owned()),
        None => Ok(v["result"].take()),
    };
    Some(Line::Answer { id, result })
}

/// Whether an event changes a conversation and so belongs in the log. Receipts, typing
/// and stories don't.
pub fn keep(ev: &Value) -> bool {
    let e = &ev["envelope"];
    e["dataMessage"].is_object()
        || e["editMessage"].is_object()
        || e["syncMessage"]["sentMessage"].is_object()
        || e["syncMessage"]["readMessages"].as_array().is_some_and(|r| !r.is_empty())
}

/// A request line. `account` is left out only for `listAccounts`.
pub fn request(id: &str, method: &str, account: Option<&str>, mut params: Value) -> String {
    if let Some(a) = account {
        params["account"] = json!(a);
    }
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

/// `pictures` are files' paths, sent as attachments; `quote` is what the message answers, in
/// the shape signal-cli gives one received.
pub fn send_params(key: &str, group: bool, body: &str, pictures: &[String], quote: Option<&Value>) -> Value {
    let mut params = if group { json!({ "groupId": key, "message": body }) } else { json!({ "recipient": [key], "message": body }) };
    if !pictures.is_empty() {
        params["attachments"] = json!(pictures);
    }
    if let Some(q) = quote {
        params["quoteTimestamp"] = q["id"].clone();
        params["quoteAuthor"] = q["author"].clone();
        params["quoteMessage"] = q["text"].clone();
        let kinds: Vec<&Value> = attachments(q).map(|a| &a["contentType"]).collect();
        if !kinds.is_empty() {
            params["quoteAttachment"] = json!(kinds);
        }
    }
    params
}

/// `author` wrote the message that was sent, or last edited, at `ts`; `remove` takes the reaction back.
pub fn reaction_params(key: &str, group: bool, author: &str, ts: i64, emoji: &str, remove: bool) -> Value {
    let mut params = json!({ "emoji": emoji, "targetAuthor": author, "targetTimestamp": ts, "remove": remove });
    if group {
        params["groupId"] = json!(key);
    } else {
        params["recipient"] = json!([key]);
    }
    params
}

pub fn receipt_params(sender: &str, timestamps: &[i64]) -> Value {
    json!({ "recipient": sender, "targetTimestamp": timestamps, "type": "read" })
}

/// The account to use, from `listAccounts`.
// shortcut: the first account; add a setting if this machine ever has two.
pub fn first_account(result: &Value) -> Option<String> {
    let a = result.as_array()?.first()?;
    a["number"].as_str().or(a["aci"].as_str()).map(str::to_owned)
}

/// One of `listContacts`' people by name. As Signal picks it: my nickname for them, the
/// address-book name, their profile name, username, number.
fn contact_name(c: &Value) -> Option<String> {
    let join = |v: &Value, a: &str, b: &str| format!("{} {}", s(v, a), s(v, b)).trim().to_owned();
    let candidates = [
        join(c, "nickGivenName", "nickFamilyName"),
        s(c, "name"),
        join(c, "givenName", "familyName"),
        join(&c["profile"], "givenName", "familyName"),
        s(c, "username"),
        s(c, "number"),
    ];
    candidates.into_iter().find(|n| !n.is_empty())
}

/// Someone or some group a conversation can be started with.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The key its conversation has: a group's id, a person's ACI, or their number when
    /// signal-cli knows no ACI (signald finds it before the first message goes).
    pub key: String,
    pub name: String,
    pub group: bool,
    /// A person's number, to find them by; empty for a group or when unknown.
    pub number: String,
}

/// `listContacts`: the people a message can go to. Not the blocked, the hidden, or those
/// who have left Signal.
pub fn people(result: &Value) -> Vec<Entry> {
    let mut people = Vec::new();
    for c in result.as_array().into_iter().flatten() {
        let gone = ["isBlocked", "isHidden", "unregistered"].iter().any(|k| c[*k] == true);
        let key = if c["uuid"].is_string() { s(c, "uuid") } else { s(c, "number") };
        if let Some(name) = contact_name(c).filter(|_| !gone && !key.is_empty()) {
            people.push(Entry { key, name, group: false, number: s(c, "number") });
        }
    }
    people
}

/// `listGroups`: the groups I am in and can write to.
pub fn groups(result: &Value) -> Vec<Entry> {
    let mut groups = Vec::new();
    for g in result.as_array().into_iter().flatten() {
        let gone = g["isMember"] == false || g["isBlocked"] == true || g["isTerminated"] == true;
        let (key, name) = (s(g, "id"), s(g, "name"));
        if !gone && !key.is_empty() {
            groups.push(Entry { key, name: if name.is_empty() { "Unnamed group".to_owned() } else { name }, group: true, number: String::new() });
        }
    }
    groups
}

/// The directory as signald tells it: after the first status, and when it changes.
pub fn directory_line(entries: &[Entry]) -> String {
    let list: Vec<Value> = entries.iter().map(|e| json!({ "key": e.key, "name": e.name, "group": e.group, "number": e.number })).collect();
    json!({ "directory": list }).to_string()
}

/// The entries a search text finds, by name: part of a name in any case, or three or
/// more digits of a number. All of them for no text.
pub fn search<'a>(directory: &'a [Entry], text: &str) -> Vec<&'a Entry> {
    let needle = text.trim().to_lowercase();
    let digits: String = needle.chars().filter(char::is_ascii_digit).collect();
    let mut found: Vec<&Entry> = directory
        .iter()
        .filter(|e| needle.is_empty() || e.name.to_lowercase().contains(&needle) || (digits.len() >= 3 && e.number.contains(&digits)))
        .collect();
    found.sort_by_key(|e| e.name.to_lowercase());
    found
}

/// A phone number typed in full, as Signal wants it: `+` and 7 to 15 digits, with the
/// spaces and punctuation people type dropped.
// shortcut: international form only; add the account's own country code to accept local numbers.
pub fn phone(text: &str) -> Option<String> {
    let rest = text.trim().strip_prefix('+')?;
    let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
    let plain = rest.chars().all(|c| c.is_ascii_digit() || " -().".contains(c));
    (plain && (7..=15).contains(&digits.len())).then(|| format!("+{digits}"))
}

/// `getUserStatus` for one number: who it is on Signal (their ACI), None if no one.
pub fn resolved(result: &Value) -> Option<String> {
    let who = result.as_array()?.first()?;
    let key = s(who, "uuid");
    (who["isRegistered"] == true && !key.is_empty()).then_some(key)
}

/// `listContacts`: each person's name under their ACI and their number.
pub fn contact_names(result: &Value) -> Vec<(String, String)> {
    let mut names = Vec::new();
    for c in result.as_array().into_iter().flatten() {
        let Some(name) = contact_name(c) else { continue };
        for key in [s(c, "uuid"), s(c, "number")] {
            if !key.is_empty() {
                names.push((key, name.clone()));
            }
        }
    }
    names
}

/// `listContacts` or `listGroups`: each conversation's disappearing-messages timer, in
/// seconds, under the keys a conversation with it can have.
pub fn timers(result: &Value) -> Vec<(String, i64)> {
    let mut timers = Vec::new();
    for c in result.as_array().into_iter().flatten() {
        let secs = c["messageExpirationTime"].as_i64().unwrap_or(0);
        for key in [s(c, "uuid"), s(c, "number"), s(c, "id")] {
            if !key.is_empty() {
                timers.push((key, secs));
            }
        }
    }
    timers
}

/// `listGroups`: each group's name under its id.
pub fn group_names(result: &Value) -> Vec<(String, String)> {
    result.as_array().into_iter().flatten().map(|g| (s(g, "id"), s(g, "name"))).filter(|(id, _)| !id.is_empty()).collect()
}

/// signal-cli as signald has it.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Started, not yet answering.
    Connecting,
    Connected,
    /// Not running, or of no use: why. signald starts it again by itself.
    Failed(String),
}

impl Status {
    pub fn line(&self) -> String {
        match self {
            Status::Connecting => json!({ "status": "connecting" }),
            Status::Connected => json!({ "status": "connected" }),
            Status::Failed(why) => json!({ "status": "failed", "detail": why }),
        }
        .to_string()
    }
}

/// What a client asks of signald, one JSON object per line.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Send `body` and `pictures` (files' absolute paths) to a conversation, as a reply to the
    /// message there whose `Message::ts` is `quote`, if any; the answer carries `id` back.
    Send { id: i64, chat: String, body: String, pictures: Vec<String>, quote: Option<i64> },
    /// React to the message whose `Message::ts` is `ts`, in place of the reaction I have
    /// there, or `remove` mine; the answer carries `id` back.
    React { id: i64, chat: String, ts: i64, emoji: String, remove: bool },
    /// The conversation has been read up to its newest message.
    Read { chat: String },
}

impl Ask {
    pub fn line(&self) -> String {
        match self {
            Ask::Send { id, chat, body, pictures, quote } => {
                let mut send = json!({ "chat": chat, "body": body, "pictures": pictures });
                if let Some(ts) = quote {
                    send["quote"] = json!(ts);
                }
                json!({ "id": id, "send": send })
            }
            Ask::React { id, chat, ts, emoji, remove } => json!({ "id": id, "react": { "chat": chat, "ts": ts, "emoji": emoji, "remove": remove } }),
            Ask::Read { chat } => json!({ "read": { "chat": chat } }),
        }
        .to_string()
    }
}

pub fn parse_ask(line: &str) -> Option<Ask> {
    let v: Value = serde_json::from_str(line).ok()?;
    if let Some(chat) = v["read"]["chat"].as_str() {
        return Some(Ask::Read { chat: chat.to_owned() });
    }
    let id = v["id"].as_i64().unwrap_or(0);
    let react = &v["react"];
    if react.is_object() {
        return Some(Ask::React { id, chat: react["chat"].as_str()?.to_owned(), ts: react["ts"].as_i64()?, emoji: react["emoji"].as_str()?.to_owned(), remove: react["remove"] == true });
    }
    let send = &v["send"];
    let pictures = send["pictures"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_owned)).collect();
    Some(Ask::Send { id, chat: send["chat"].as_str()?.to_owned(), body: send["body"].as_str()?.to_owned(), pictures, quote: send["quote"].as_i64() })
}

/// The answer to an `Ask::Send` or `Ask::React`: the key of the conversation it went to (not
/// the one asked for when that was a number signald found the ACI of), or why it didn't go.
pub fn answer_line(id: i64, result: &Result<String, String>) -> String {
    match result {
        Ok(chat) => json!({ "id": id, "ok": true, "chat": chat }),
        Err(e) => json!({ "id": id, "ok": false, "error": e }),
    }
    .to_string()
}

/// One line from signald.
#[derive(Debug, PartialEq)]
pub enum Told {
    /// A log record: apply it.
    Record(Value),
    /// The first one ends the replay of the log; later ones are changes.
    Status(Status),
    /// Who a conversation can be started with, in full each time.
    Directory(Vec<Entry>),
    Answer { id: i64, result: Result<String, String> },
}

pub fn parse_told(line: &str) -> Option<Told> {
    let v: Value = serde_json::from_str(line).ok()?;
    if let Some(state) = v["status"].as_str() {
        return Some(Told::Status(match state {
            "connecting" => Status::Connecting,
            "connected" => Status::Connected,
            _ => Status::Failed(s(&v, "detail")),
        }));
    }
    if let Some(list) = v["directory"].as_array() {
        let entry = |e: &Value| Entry { key: s(e, "key"), name: s(e, "name"), group: e["group"] == true, number: s(e, "number") };
        return Some(Told::Directory(list.iter().map(entry).collect()));
    }
    Some(match v["ok"].as_bool() {
        Some(true) => Told::Answer { id: v["id"].as_i64().unwrap_or(0), result: Ok(s(&v, "chat")) },
        Some(false) => Told::Answer { id: v["id"].as_i64().unwrap_or(0), result: Err(s(&v, "error")) },
        None => Told::Record(v),
    })
}

/// `12:02` today, else `Dec 20`, with the year when it isn't this one; `clock` adds the
/// time to the other days. Empty for a timestamp out of range.
pub fn when(ms: i64, clock: bool) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|t| when_at(t.with_timezone(&Local).naive_local(), Local::now().naive_local(), clock))
        .unwrap_or_default()
}

fn when_at(t: NaiveDateTime, now: NaiveDateTime, clock: bool) -> String {
    use chrono::Datelike;
    let fmt = match (t.date() == now.date(), t.year() == now.year(), clock) {
        (true, _, _) => "%H:%M",
        (false, true, false) => "%b %-d",
        (false, true, true) => "%b %-d %H:%M",
        (false, false, false) => "%b %-d %Y",
        (false, false, true) => "%b %-d %Y %H:%M",
    };
    t.format(fmt).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `receive` notifications in signal-cli's shape: the two in its man page
    /// (signal-cli-jsonrpc.5) and others with the fields of its `Json*` records.
    const EVENTS: &str = include_str!("testdata/events.jsonl");
    const ALEX: &str = "11111111-1111-4111-8111-111111111111";
    const SAM: &str = "22222222-2222-4222-8222-222222222222";
    const CREW: &str = "Pmpi+EfPWmsxiomLe9Nx2XF9HOE483p6iKiFj65iMwI=";

    fn events() -> Vec<Value> {
        EVENTS.lines().map(|l| match parse_line(l) {
            Some(Line::Event(ev)) => ev,
            other => panic!("not an event: {other:?}"),
        }).collect()
    }

    fn store() -> Store {
        let mut st = Store::default();
        for ev in events() {
            st.apply(&ev);
        }
        st
    }

    fn bodies(c: &Chat) -> Vec<(bool, &str)> {
        c.messages.iter().map(|m| (m.outgoing, m.body.as_str())).collect()
    }

    #[test]
    fn events_become_conversations() {
        let st = store();
        let names: Vec<_> = st.recent().iter().map(|c| st.name(c)).collect();
        assert_eq!(names, ["Crew", "Alex Rivera"], "newest first, named by the messages");

        let alex = st.chat(ALEX).unwrap();
        assert!(!alex.group);
        // "typo" was edited, "oops" was deleted by its author, and the reply came from my phone.
        assert_eq!(bodies(alex), [(false, "foobar"), (false, "fixed"), (true, "on my way"), (false, "see you\n[plan.pdf]")]);
        let photo = Image { id: "abc.png".into(), name: "photo.png".into(), kind: "image/png".into(), size: [320.0, 240.0] };
        assert_eq!(alex.messages[3].images, [photo]);
        assert_eq!(alex.messages[0].reactions, [Reaction { emoji: "👍".into(), ..Default::default() }], "my reaction, synced");

        let crew = st.chat(CREW).unwrap();
        assert!(crew.group);
        assert_eq!(bodies(crew), [(false, "who's in?"), (true, "me")]);
        assert_eq!(st.sender_name(&crew.messages[0]), "Sam");
    }

    #[test]
    fn replaying_the_log_twice_changes_nothing() {
        let mut st = store();
        for ev in events() {
            st.apply(&ev);
        }
        assert_eq!(st, store());
    }

    #[test]
    fn unread_until_read_here_on_the_phone_or_answered() {
        let mut st = store();
        let alex = st.chat(ALEX).unwrap();
        assert!(alex.unread(), "\"see you\" came after my reply");
        assert_eq!(unread_by_sender(alex), [(ALEX.to_owned(), vec![1700000005000])]);
        assert!(!st.chat(CREW).unwrap().unread(), "I answered last");

        // Read on the phone.
        st.apply(&json!({"envelope": {"syncMessage": {"readMessages": [{"senderUuid": ALEX, "timestamp": 1700000005000i64}]}}}));
        assert!(!st.chat(ALEX).unwrap().unread());

        // A new one, then read here.
        st.apply(&json!({"envelope": {"sourceUuid": ALEX, "timestamp": 1700000009000i64, "dataMessage": {"timestamp": 1700000009000i64, "message": "hello?"}}}));
        assert!(st.chat(ALEX).unwrap().unread());
        st.apply(&json!({"read": {"chat": ALEX, "ts": 1700000009000i64}}));
        assert!(!st.chat(ALEX).unwrap().unread());
    }

    #[test]
    fn my_own_records() {
        let mut st = store();
        st.apply(&json!({"sent": {"chat": CREW, "group": true, "ts": 1700000020000i64, "body": "running late"}}));
        st.apply(&json!({"sent": {"chat": "+15553334444", "group": false, "ts": 1700000021000i64, "body": "hi"}}));
        assert_eq!(bodies(st.chat(CREW).unwrap()).last(), Some(&(true, "running late")));
        // A picture sent through signald is a file of the record's, drawn like one received.
        let shot = json!({"sent": {"chat": CREW, "group": true, "ts": 1700000022000i64, "body": "", "expiresInSeconds": 60, "attachments": [{"contentType": "image/png", "id": "sent-1.png", "width": 4, "height": 3}]}});
        st.apply(&shot);
        assert_eq!(st.chat(CREW).unwrap().messages.last().unwrap().images, [Image { id: "sent-1.png".into(), name: "image/png".into(), kind: "image/png".into(), size: [4.0, 3.0] }]);
        assert_eq!((files(&shot), super::pictures(&shot), expires_at(&shot)), (vec!["sent-1.png".to_owned()], vec!["sent-1.png".to_owned()], Some(1700000082000)));
        let new = st.chat("+15553334444").unwrap();
        assert_eq!((new.group, st.name(new)), (false, "+15553334444"), "no name yet: the number");

        let rec = st.learn(vec![("+15553334444".into(), "Dana".into()), (CREW.into(), "The Crew".into()), (SAM.into(), String::new())]).unwrap();
        assert_eq!(rec, json!({"names": {"+15553334444": "Dana", CREW: "The Crew"}}));
        assert_eq!(st.name(st.chat("+15553334444").unwrap()), "Dana");
        assert_eq!(st.name(st.chat(CREW).unwrap()), "The Crew", "contacts and groups win over the messages");
        assert_eq!(st.learn(vec![(CREW.into(), "The Crew".into())]), None, "nothing new, nothing to log");
    }

    #[test]
    fn reactions_are_tallied() {
        let mut st = Store::default();
        st.learn(vec![(SAM.into(), "Sam Lee".into())]);
        st.apply(&json!({"envelope": {"sourceUuid": ALEX, "dataMessage": {"timestamp": 5, "message": "hi", "groupInfo": {"groupId": CREW}}}}));
        let reaction = |who: &str, name: &str, emoji: &str| {
            json!({"envelope": {"sourceUuid": who, "sourceName": name, "dataMessage": {"groupInfo": {"groupId": CREW}, "reaction": {"emoji": emoji, "targetSentTimestamp": 5}}}})
        };
        let mine = |emoji: &str, remove: bool| json!({"reacted": {"chat": CREW, "ts": 5, "emoji": emoji, "remove": remove}});
        let tally = |st: &Store| st.tally(&st.chat(CREW).unwrap().messages[0]);
        let hearts = Tally { emoji: "❤️".into(), who: vec!["Kim".into(), "Sam Lee".into()], mine: false };
        let you = |emoji: &str| Tally { emoji: emoji.into(), who: vec!["You".into()], mine: true };

        st.apply(&reaction("44444444-4444-4444-8444-444444444444", "Kim", "❤\u{fe0f}"));
        st.apply(&reaction(SAM, "sam", "❤"));
        st.apply(&mine("👍", false));
        assert_eq!(tally(&st), [hearts.clone(), you("👍")]);
        // One each: a new one replaces mine, and only mine is taken back.
        st.apply(&mine("😂", false));
        assert_eq!(tally(&st), [hearts.clone(), you("😂")]);
        st.apply(&mine("😂", true));
        assert_eq!(tally(&st), [hearts]);
    }

    #[test]
    fn replies_quote() {
        const ME: &str = "+15550000000";
        const MY_ACI: &str = "00000000-0000-4000-8000-000000000000";
        const KIM: &str = "44444444-4444-4444-8444-444444444444";
        let mut st = store();
        st.learn(vec![(SAM.into(), "Sam Lee".into())]);
        let group = json!({"groupId": CREW, "groupName": "Crew"});
        let received = |who: &str, name: &str, ts: i64, mut d: Value| {
            d["timestamp"] = json!(ts);
            json!({"envelope": {"sourceUuid": who, "sourceName": name, "timestamp": ts, "dataMessage": d}, "account": ME})
        };
        let newest = |st: &Store, key: &str| st.chat(key).unwrap().messages.last().unwrap().clone();
        let quote = |ts: i64, who: &str, text: &str, photo: bool| Some(Quote { ts, who: who.into(), text: text.into(), photo });
        let name = |st: &Store, key: &str| st.quoted_name(st.chat(key).unwrap(), newest(st, key).quote.as_ref().unwrap());

        // Alex answers his own message, a picture with a PDF. Its thumbnail is a file nothing shows.
        let to_alex = received(ALEX, "Alex Rivera", 1700000010000, json!({"message": "here", "quote": {
            "id": 1700000005000i64, "author": "+15551111111", "authorNumber": "+15551111111", "authorUuid": ALEX, "text": "see you",
            "attachments": [{"contentType": "image/png", "filename": "photo.png", "thumbnail": {"contentType": "image/jpeg", "id": "thumb.jpg"}}, {"contentType": "application/pdf", "filename": "plan.pdf"}],
        }}));
        st.apply(&to_alex);
        assert_eq!(newest(&st, ALEX).quote, quote(1700000005000, ALEX, "see you\n[plan.pdf]", true));
        assert_eq!(name(&st, ALEX), "Alex Rivera", "not in the contacts: as his message named him");
        assert_eq!((files(&to_alex), super::pictures(&to_alex)), (vec!["thumb.jpg".to_owned()], vec![]));

        // Sam answers me, in a group. The message quoted isn't here, so only the account says it is mine.
        st.apply(&received(SAM, "Sam", 1700000011000, json!({"message": "ok", "groupInfo": group, "quote": {"id": 5, "author": ME, "authorNumber": ME, "authorUuid": MY_ACI, "text": "old"}})));
        assert_eq!(newest(&st, CREW).quote, quote(5, "", "old", false));
        assert_eq!(name(&st, CREW), "You");

        // From my phone, I answer Sam, then myself by an ACI that only the envelope says is mine.
        let synced = |ts: i64, q: Value| json!({"envelope": {"sourceUuid": MY_ACI, "sourceNumber": ME, "timestamp": ts, "syncMessage": {"sentMessage": {"timestamp": ts, "message": "sure", "groupInfo": group, "quote": q}}}});
        st.apply(&synced(1700000012000, json!({"id": 1700000006000i64, "author": SAM, "authorNumber": null, "authorUuid": SAM, "text": "who's in?", "attachments": []})));
        assert_eq!(newest(&st, CREW).quote, quote(1700000006000, SAM, "who's in?", false));
        assert_eq!(name(&st, CREW), "Sam Lee", "the contacts' name before the message's");
        st.apply(&synced(1700000013000, json!({"id": 5, "author": MY_ACI, "authorUuid": MY_ACI, "text": "old"})));
        assert_eq!(newest(&st, CREW).quote, quote(5, "", "old", false));

        // Through signald, I answer myself: the record names no one.
        let sent = |ts: i64, q: Value| json!({"sent": {"chat": CREW, "group": true, "ts": ts, "body": "and me", "quote": q}});
        st.apply(&sent(1700000014000, json!({"id": 1700000007000i64, "author": "", "text": "me"})));
        assert_eq!(newest(&st, CREW).quote, quote(1700000007000, "", "me", false));
        // An author nothing else says is me: the message quoted is mine.
        st.apply(&received(SAM, "Sam", 1700000015000, json!({"message": "hm", "groupInfo": group, "quote": {"id": 1700000007000i64, "authorUuid": "an older ACI", "text": "me"}})));
        assert_eq!(newest(&st, CREW).quote, quote(1700000007000, "", "me", false));

        // Someone nothing here names.
        st.apply(&sent(1700000016000, json!({"id": 6, "author": KIM, "text": "", "attachments": [{"contentType": "image/webp"}]})));
        assert_eq!(newest(&st, CREW).quote, quote(6, KIM, "", true));
        assert_eq!(name(&st, CREW), KIM);

        // A quote that names no message is none; the message is there all the same.
        st.apply(&received(SAM, "Sam", 1700000017000, json!({"message": "bare", "groupInfo": group, "quote": {"author": SAM, "text": "x"}})));
        assert_eq!((newest(&st, CREW).body.as_str(), newest(&st, CREW).quote), ("bare", None));

        // "typo", edited to "fixed", is found by either timestamp.
        let alex = st.chat(ALEX).unwrap();
        for ts in [1700000002000, 1700000002500] {
            assert_eq!(alex.named(ts).map(|m| m.body.as_str()), Some("fixed"));
        }
        assert_eq!(alex.named(1), None);
    }

    #[test]
    fn disappearing_messages() {
        let mut st = store();
        assert_eq!(st.timer(ALEX), 0, "the fixture's messages stay");
        assert!(events().iter().all(|ev| expires_at(ev).is_none()));

        // Alex turns on a one-hour timer, then writes.
        st.apply(&json!({"envelope": {"sourceUuid": ALEX, "dataMessage": {"timestamp": 1700000040000i64, "message": null, "expiresInSeconds": 3600, "isExpirationUpdate": true}}}));
        assert_eq!(st.timer(ALEX), 3600);
        let secret = json!({"envelope": {"sourceUuid": ALEX, "timestamp": 1700000041000i64, "dataMessage": {"timestamp": 1700000041000i64, "message": "secret", "expiresInSeconds": 3600}}});
        assert_eq!(expires_at(&secret), Some(1700000041000 + 3_600_000));
        // A reaction carries no timer and doesn't turn it off.
        st.apply(&json!({"envelope": {"sourceUuid": ALEX, "dataMessage": {"timestamp": 1700000042000i64, "expiresInSeconds": 0, "reaction": {"emoji": "👍", "targetSentTimestamp": 1700000004000i64}}}}));
        assert_eq!(st.timer(ALEX), 3600);

        // My answer from here, my answer from the phone, and an edit all go with the timer.
        let sent = json!({"sent": {"chat": ALEX, "group": false, "ts": 1700000050000i64, "body": "ok", "expiresInSeconds": st.timer(ALEX)}});
        assert_eq!(expires_at(&sent), Some(1700000050000 + 3_600_000));
        let synced = json!({"envelope": {"timestamp": 5, "syncMessage": {"sentMessage": {"destinationUuid": ALEX, "timestamp": 1000, "message": "ok", "expiresInSeconds": 60}}}});
        assert_eq!(expires_at(&synced), Some(61_000));
        let edit = json!({"envelope": {"editMessage": {"targetSentTimestamp": 1000, "dataMessage": {"timestamp": 2000, "message": "ok!", "expiresInSeconds": 60}}}});
        assert_eq!(expires_at(&edit), Some(62_000));
        assert_eq!(expires_at(&json!({"read": {"chat": ALEX, "ts": 1}})), None);

        // signal-cli's contacts and groups say what the timers are now.
        st.set_timers(timers(&json!([{"uuid": ALEX, "number": "+15551111111", "messageExpirationTime": 0}, {"id": CREW, "messageExpirationTime": 86400}])));
        assert_eq!((st.timer(ALEX), st.timer("+15551111111"), st.timer(CREW)), (0, 0, 86400));
    }

    #[test]
    fn only_the_author_edits_or_deletes() {
        let mut st = store();
        // Alex names my message's timestamp.
        st.apply(&json!({"envelope": {"sourceUuid": ALEX, "editMessage": {"targetSentTimestamp": 1700000004000i64, "dataMessage": {"timestamp": 1700000030000i64, "message": "hijacked"}}}}));
        st.apply(&json!({"envelope": {"sourceUuid": ALEX, "dataMessage": {"timestamp": 1700000031000i64, "remoteDelete": {"timestamp": 1700000004000i64}}}}));
        assert_eq!(bodies(st.chat(ALEX).unwrap())[2], (true, "on my way"));
    }

    #[test]
    fn what_is_announced() {
        // The fixture, event by event, each against the conversations before it.
        let mut st = Store::default();
        st.learn(vec![(SAM.into(), "Sam Lee".into())]);
        let mut said = Vec::new();
        for ev in events() {
            said.extend(announcement(&st, &ev));
            st.apply(&ev);
            assert_eq!(announcement(&st, &ev), None, "delivered twice, announced once");
        }
        let said: Vec<(&str, &str)> = said.iter().map(|(title, text)| (title.as_str(), text.as_str())).collect();
        // Not my own from the phone, nor the reaction, the edit and the deletion.
        assert_eq!(said, [("Alex Rivera", "foobar"), ("Alex Rivera", "typo"), ("Alex Rivera", "oops"), ("Alex Rivera", "see you\n[plan.pdf]"), ("Crew", "Sam Lee: who's in?")]);

        let photo = json!({"envelope": {"sourceUuid": ALEX, "sourceName": "alex", "dataMessage": {"timestamp": 5, "attachments": [{"contentType": "image/png", "id": "a.png"}]}}});
        assert_eq!(announcement(&Store::default(), &photo), Some(("alex".into(), "Photo".into())));
    }

    #[test]
    fn pictures() {
        let photo = events().into_iter().find(|ev| !files(ev).is_empty()).unwrap();
        assert_eq!(files(&photo), ["abc.png", "def.pdf"]);
        assert_eq!(super::pictures(&photo), ["abc.png"]);

        // A picture alone is a message; one to view once, or under a name that is a path, is
        // only named. A link preview's and a quote's thumbnails are files too.
        let att = |id: &str| json!({"contentType": "image/jpeg", "filename": "cat.jpg", "id": id, "width": 4, "height": 3});
        let from_sam = |ts: i64, mut d: Value| {
            d["timestamp"] = json!(ts);
            json!({"envelope": {"sourceUuid": SAM, "dataMessage": d}})
        };
        let alone = from_sam(1, json!({"message": null, "attachments": [att("a.jpg")]}));
        let once = from_sam(2, json!({"viewOnce": true, "attachments": [att("b.jpg")]}));
        let path = from_sam(3, json!({"attachments": [att("../c.jpg")]}));
        let extras = from_sam(4, json!({"message": "look", "previews": [{"url": "https://example.com", "image": att("d.jpg")}], "quote": {"id": 1, "attachments": [{"contentType": "image/jpeg", "thumbnail": att("e.jpg")}]}}));
        let mut st = Store::default();
        for ev in [&alone, &once, &path, &extras] {
            assert!(st.apply(ev).is_empty());
        }
        let shown: Vec<(&str, usize)> = st.chat(SAM).unwrap().messages.iter().map(|m| (m.body.as_str(), m.images.len())).collect();
        assert_eq!(shown, [("", 1), ("[cat.jpg]", 0), ("[cat.jpg]", 0), ("look", 0)]);
        assert_eq!((files(&once), super::pictures(&once)), (vec!["b.jpg".to_owned()], vec![]));
        assert!(files(&path).is_empty(), "never joined to a directory");
        assert_eq!((files(&extras), super::pictures(&extras)), (vec!["d.jpg".to_owned(), "e.jpg".to_owned()], vec![]));

        // Deleted by its author, a message gives up its picture's file; not by anyone else.
        let delete = |who: &str| json!({"envelope": {"sourceUuid": who, "dataMessage": {"timestamp": 9, "remoteDelete": {"timestamp": 1}}}});
        assert!(st.apply(&delete(ALEX)).is_empty());
        assert_eq!(st.apply(&delete(SAM)), ["a.jpg"]);
        assert_eq!(st.chat(SAM).unwrap().messages.len(), 3);
    }

    #[test]
    fn lines() {
        assert!(matches!(parse_line(r#"{"jsonrpc":"2.0","method":"receive","params":{"envelope":{}}}"#), Some(Line::Event(_))));
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","result":{"timestamp":999},"id":"send"}"#),
            Some(Line::Answer { id: "send".into(), result: Ok(json!({"timestamp": 999})) })
        );
        // What signal-cli 0.14.10 answered to a send with no recipient.
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","error":{"code":-1,"message":"No recipients given","data":null},"id":"send"}"#),
            Some(Line::Answer { id: "send".into(), result: Err("No recipients given".into()) })
        );
        assert_eq!(parse_line("WARN something on stdout"), None);

        let kept: Vec<bool> = events().iter().map(keep).collect();
        assert!(kept.iter().all(|k| *k));
        assert!(!keep(&json!({"envelope": {"typingMessage": {"action": "STARTED"}}})));
        assert!(!keep(&json!({"envelope": {"receiptMessage": {"isRead": true}}})));
        assert!(!keep(&json!({"envelope": {"syncMessage": {"readMessages": []}}})));
    }

    #[test]
    fn requests() {
        let line = request("send", "send", Some("+15550000000"), send_params(CREW, true, "hi", &[], None));
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, json!({"jsonrpc": "2.0", "id": "send", "method": "send", "params": {"account": "+15550000000", "groupId": CREW, "message": "hi"}}));
        assert_eq!(send_params(ALEX, false, "-x\n\"y\"", &[], None), json!({"recipient": [ALEX], "message": "-x\n\"y\""}));
        assert_eq!(send_params(ALEX, false, "", &["/tmp/a.png".into()], None), json!({"recipient": [ALEX], "message": "", "attachments": ["/tmp/a.png"]}));
        let quote = json!({"id": 5, "author": SAM, "text": "who's in?"});
        assert_eq!(send_params(CREW, true, "me", &[], Some(&quote)), json!({"groupId": CREW, "message": "me", "quoteTimestamp": 5, "quoteAuthor": SAM, "quoteMessage": "who's in?"}));
        let quote = json!({"id": 6, "author": "+15550000000", "text": "", "attachments": [{"contentType": "image/png"}, {"contentType": "image/jpeg"}]});
        assert_eq!(
            send_params(ALEX, false, "nice", &[], Some(&quote)),
            json!({"recipient": [ALEX], "message": "nice", "quoteTimestamp": 6, "quoteAuthor": "+15550000000", "quoteMessage": "", "quoteAttachment": ["image/png", "image/jpeg"]})
        );
        assert_eq!(receipt_params(ALEX, &[1, 2]), json!({"recipient": ALEX, "targetTimestamp": [1, 2], "type": "read"}));
        assert_eq!(reaction_params(CREW, true, SAM, 5, "👍", false), json!({"groupId": CREW, "emoji": "👍", "targetAuthor": SAM, "targetTimestamp": 5, "remove": false}));
        assert_eq!(reaction_params(ALEX, false, "+15550000000", 5, "👍", true), json!({"recipient": [ALEX], "emoji": "👍", "targetAuthor": "+15550000000", "targetTimestamp": 5, "remove": true}));
        let v: Value = serde_json::from_str(&request("accounts", "listAccounts", None, json!({}))).unwrap();
        assert_eq!(v["params"], json!({}));
    }

    #[test]
    fn the_socket_lines_round_trip() {
        for ask in [
            Ask::Send { id: 7, chat: CREW.into(), body: "hi\n\"there\"".into(), pictures: vec!["/tmp/a.png".into()], quote: None },
            Ask::Send { id: 7, chat: CREW.into(), body: "me".into(), pictures: Vec::new(), quote: Some(1700000000000) },
            Ask::React { id: 8, chat: ALEX.into(), ts: 5, emoji: "👍".into(), remove: true },
            Ask::Read { chat: ALEX.into() },
        ] {
            assert!(!ask.line().contains('\n'));
            assert_eq!(parse_ask(&ask.line()), Some(ask));
        }
        assert_eq!(parse_ask(r#"{"send": {"chat": "x"}}"#), None, "no body");
        let plain = Ask::Send { id: 7, chat: "x".into(), body: "hi".into(), pictures: Vec::new(), quote: None };
        assert!(!plain.line().contains("quote"));
        assert_eq!(parse_ask(r#"{"id": 7, "send": {"chat": "x", "body": "hi", "pictures": []}}"#), Some(plain));
        assert_eq!(parse_ask("nonsense"), None);

        for status in [Status::Connecting, Status::Connected, Status::Failed("signal-cli: No such file".into())] {
            assert_eq!(parse_told(&status.line()), Some(Told::Status(status)));
        }
        assert_eq!(parse_told(&answer_line(7, &Ok(ALEX.into()))), Some(Told::Answer { id: 7, result: Ok(ALEX.into()) }));
        assert_eq!(parse_told(&answer_line(8, &Err("No recipients given".into()))), Some(Told::Answer { id: 8, result: Err("No recipients given".into()) }));
        // Everything else is a log record, whatever is in it.
        for ev in events() {
            assert_eq!(parse_told(&ev.to_string()), Some(Told::Record(ev)));
        }
        let read = json!({"read": {"chat": ALEX, "ts": 5}});
        assert_eq!(parse_told(&read.to_string()), Some(Told::Record(read)));
    }

    #[test]
    fn who_a_conversation_can_be_started_with() {
        let contacts = json!([
            {"number": "+15551111111", "uuid": ALEX, "name": "Alex Rivera"},
            {"number": "+15552223333", "uuid": null, "name": "", "profile": {"givenName": "Dana", "familyName": "Kim"}},
            {"number": "+15554445555", "uuid": SAM, "name": "Blocked", "isBlocked": true},
            {"number": "+15556667777", "uuid": null, "name": "Hidden", "isHidden": true},
            {"number": "+15558889999", "uuid": null, "name": "Left", "unregistered": true},
            {"number": null, "uuid": null, "name": "Nobody"},
        ]);
        let groups_json = json!([
            {"id": CREW, "name": "Crew", "isMember": true, "isBlocked": false},
            {"id": "bGVmdA==", "name": "Left it", "isMember": false},
            {"id": "bm8gbmFtZQ==", "name": "", "isMember": true},
        ]);
        let person = |key: &str, name: &str, number: &str| Entry { key: key.into(), name: name.into(), group: false, number: number.into() };
        let group = |key: &str, name: &str| Entry { key: key.into(), name: name.into(), group: true, number: String::new() };
        assert_eq!(people(&contacts), [person(ALEX, "Alex Rivera", "+15551111111"), person("+15552223333", "Dana Kim", "+15552223333")]);
        assert_eq!(groups(&groups_json), [group(CREW, "Crew"), group("bm8gbmFtZQ==", "Unnamed group")]);

        let all: Vec<Entry> = people(&contacts).into_iter().chain(groups(&groups_json)).collect();
        assert_eq!(parse_told(&directory_line(&all)), Some(Told::Directory(all.clone())));
        let names = |text: &str| search(&all, text).iter().map(|e| e.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names(""), ["Alex Rivera", "Crew", "Dana Kim", "Unnamed group"], "everyone, by name");
        assert_eq!(names(" RIV "), ["Alex Rivera"]);
        assert_eq!(names("a"), ["Alex Rivera", "Dana Kim", "Unnamed group"]);
        assert_eq!(names("222"), ["Dana Kim"], "by part of the number");
        assert_eq!(names("+1 (555) 222"), ["Dana Kim"]);
        assert_eq!(names("55"), Vec::<&str>::new(), "two digits are too few to mean a number");
        assert_eq!(names("zz"), Vec::<&str>::new());

        assert_eq!(phone("+1 (555) 222-3333"), Some("+15552223333".into()));
        assert_eq!(phone(" +15552223333 "), Some("+15552223333".into()));
        assert_eq!(phone("555 222 3333"), None, "no country code");
        assert_eq!(phone("+1555"), None, "too short");
        assert_eq!(phone("+1555222333x"), None);

        assert_eq!(resolved(&json!([{"recipient": "+15552223333", "number": "+15552223333", "uuid": SAM, "isRegistered": true}])), Some(SAM.into()));
        assert_eq!(resolved(&json!([{"recipient": "+15552223333", "uuid": null, "isRegistered": false}])), None);
        assert_eq!(resolved(&json!([])), None);
    }

    #[test]
    fn accounts_contacts_and_groups() {
        assert_eq!(first_account(&json!([{"number": "+15550000000", "aci": "a"}])), Some("+15550000000".into()));
        assert_eq!(first_account(&json!([{"number": null, "aci": "a"}])), Some("a".into()), "an account without a number");
        assert_eq!(first_account(&json!([])), None);

        // The keys signal-cli 0.14.10 gave here.
        let contacts = json!([
            {"number": "+15551111111", "uuid": ALEX, "name": "Alex Rivera", "givenName": "Alex", "familyName": "Rivera", "nickName": null, "nickGivenName": null, "nickFamilyName": null, "username": null, "profile": {"givenName": "alex", "familyName": null}},
            {"number": null, "uuid": SAM, "name": "", "givenName": null, "familyName": null, "nickName": "Sammy", "nickGivenName": "Sammy", "nickFamilyName": null, "username": "sam.01", "profile": {"givenName": "Sam", "familyName": "Lee"}},
            {"number": "+15553334444", "uuid": null, "name": "", "givenName": null, "familyName": null, "username": null, "profile": {"givenName": null, "familyName": null}},
            {"number": null, "uuid": null, "name": ""},
        ]);
        assert_eq!(contact_names(&contacts), [
            ("11111111-1111-4111-8111-111111111111".to_owned(), "Alex Rivera".to_owned()),
            ("+15551111111".to_owned(), "Alex Rivera".to_owned()),
            (SAM.to_owned(), "Sammy".to_owned()),
            ("+15553334444".to_owned(), "+15553334444".to_owned()),
        ]);
        assert_eq!(group_names(&json!([{"id": CREW, "name": "Crew", "isMember": true}])), [(CREW.to_owned(), "Crew".to_owned())]);
    }

    #[test]
    fn when_shows_the_day_only_when_it_isnt_today() {
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        let now = at("2026-12-22 14:00");
        assert_eq!(when_at(at("2026-12-22 09:05"), now, false), "09:05");
        assert_eq!(when_at(at("2026-12-20 09:05"), now, false), "Dec 20");
        assert_eq!(when_at(at("2026-12-20 09:05"), now, true), "Dec 20 09:05");
        assert_eq!(when_at(at("2025-12-20 09:05"), now, false), "Dec 20 2025");
        assert_eq!(when(i64::MAX, true), "");
    }
}
