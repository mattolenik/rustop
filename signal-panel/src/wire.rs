//! signal-cli's JSON-RPC lines, signald's log records and the lines on signald's socket,
//! reduced to conversations. No egui, no files, no subprocesses. Decoding is forgiving: a
//! missing field is empty.
//!
//! signal-cli keeps no messages, so signald logs what it receives, and a client builds
//! its conversations by applying that log. A log line is either the `params` of a
//! `receive` notification, as signal-cli wrote it, or one of signald's own records:
//! `{"sent": {"chat", "group", "ts", "body", "expiresInSeconds"}}`, `{"read": {"chat", "ts"}}`,
//! `{"names": {id: name}}`.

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
    /// (who, emoji); who is empty for mine.
    pub reactions: Vec<(String, String)>,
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

/// What a message shows: its text, then a line for each thing the panel can't draw.
// shortcut: attachments and stickers are named, not shown (signal-cli is started with
// --ignore-attachments); download and draw them if pictures matter here.
fn body(d: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(t) = d["message"].as_str().filter(|t| !t.is_empty()) {
        parts.push(t.to_owned());
    }
    for a in d["attachments"].as_array().into_iter().flatten() {
        let name = a["filename"].as_str().or(a["contentType"].as_str()).unwrap_or("attachment");
        parts.push(format!("[{name}]"));
    }
    if d["sticker"].is_object() {
        parts.push("[sticker]".to_owned());
    }
    parts.join("\n")
}

impl Store {
    pub fn apply(&mut self, rec: &Value) {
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
            let m = Message { ts, rev: ts, body: s(sent, "body"), outgoing: true, ..Default::default() };
            self.insert(&s(sent, "chat"), sent["group"].as_bool().unwrap_or(false), "", m);
        }

        let env = &rec["envelope"];
        let ts = env["timestamp"].as_i64().unwrap_or(0);
        let from = (id(env, "source"), s(env, "sourceName"));
        // What I sent from another device: the data message's fields sit in sentMessage itself.
        let synced = &env["syncMessage"]["sentMessage"];
        let to = id(synced, "destination");
        self.data(synced, &to, None, ts);
        self.edit(&synced["editMessage"], &to, "");
        self.data(&env["dataMessage"], &from.0, Some(&from), ts);
        self.edit(&env["editMessage"], &from.0, &from.0);
        for r in env["syncMessage"]["readMessages"].as_array().into_iter().flatten() {
            let (who, at) = (id(r, "sender"), r["timestamp"].as_i64().unwrap_or(0));
            for c in &mut self.chats {
                if c.messages.iter().any(|m| m.ts == at && m.sender == who) {
                    c.read_ts = c.read_ts.max(at);
                }
            }
        }
    }

    /// One data message: `peer` is the other person in a one-to-one conversation and
    /// `author` (id, profile name) who wrote it, None when I did.
    fn data(&mut self, d: &Value, peer: &str, author: Option<&(String, String)>, envelope_ts: i64) {
        let group = d["groupInfo"]["groupId"].as_str();
        let key = group.unwrap_or(peer);
        if !d.is_object() || key.is_empty() {
            return;
        }
        let who = author.map_or("", |a| a.0.as_str());
        let reaction = &d["reaction"];
        if reaction.is_object() {
            if let Some(m) = self.find(key, reaction["targetSentTimestamp"].as_i64()) {
                m.reactions.retain(|(w, _)| w != who);
                if !reaction["isRemove"].as_bool().unwrap_or(false) {
                    m.reactions.push((who.to_owned(), s(reaction, "emoji")));
                }
            }
            return;
        }
        let delete = &d["remoteDelete"];
        if let Some(t) = delete["targetTimestamp"].as_i64().or(delete["timestamp"].as_i64()) {
            if let Some(c) = self.chat_mut(key) {
                // Only the author can delete a message.
                c.messages.retain(|m| (m.ts != t && m.rev != t) || m.sender != who);
            }
            return;
        }
        let body = body(d);
        if let Some(secs) = d["expiresInSeconds"].as_i64().filter(|_| !body.is_empty() || d["isExpirationUpdate"] == true) {
            self.timers.insert(key.to_owned(), secs);
        }
        // Group changes, timer changes and the like carry nothing to show.
        if body.is_empty() {
            return;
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
        };
        self.insert(key, group.is_some(), &hint, m);
    }

    /// An edit replaces the text of a message its own author (`who`, empty for me) wrote.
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
        self.chat_mut(key)?.messages.iter_mut().find(|m| m.ts == t || m.rev == t)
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
        match self.names.get(&m.sender) {
            Some(name) => name,
            None if m.sender_name.is_empty() => &m.sender,
            None => &m.sender_name,
        }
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

/// When a log record's message disappears, in ms; None if it never does. Once past, the
/// record is dropped from the log.
// shortcut: counted from when it was sent. Signal counts from when it was read, so here a
// message can go before its time; the phone still has it until then.
pub fn expires_at(rec: &Value) -> Option<i64> {
    let env = &rec["envelope"];
    let synced = &env["syncMessage"]["sentMessage"];
    [&rec["sent"], &env["dataMessage"], &env["editMessage"]["dataMessage"], synced, &synced["editMessage"]["dataMessage"]]
        .into_iter()
        .find_map(|d| {
            let secs = d["expiresInSeconds"].as_i64().filter(|secs| *secs > 0)?;
            let ts = d["timestamp"].as_i64().or(d["ts"].as_i64()).or(env["timestamp"].as_i64())?;
            Some(ts.saturating_add(secs.saturating_mul(1000)))
        })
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

pub fn send_params(key: &str, group: bool, body: &str) -> Value {
    if group { json!({ "groupId": key, "message": body }) } else { json!({ "recipient": [key], "message": body }) }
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
    /// Send `body` to a conversation; the answer carries `id` back.
    Send { id: i64, chat: String, body: String },
    /// The conversation has been read up to its newest message.
    Read { chat: String },
}

impl Ask {
    pub fn line(&self) -> String {
        match self {
            Ask::Send { id, chat, body } => json!({ "id": id, "send": { "chat": chat, "body": body } }),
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
    let send = &v["send"];
    Some(Ask::Send { id: v["id"].as_i64().unwrap_or(0), chat: send["chat"].as_str()?.to_owned(), body: send["body"].as_str()?.to_owned() })
}

/// The answer to an `Ask::Send`: the key of the conversation the message went to (not the
/// one asked for when that was a number signald found the ACI of), or why it didn't go.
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
        assert_eq!(bodies(alex), [(false, "foobar"), (false, "fixed"), (true, "on my way"), (false, "see you\n[photo.jpg]")]);
        assert_eq!(alex.messages[0].reactions, [(String::new(), "👍".to_owned())], "my reaction, synced");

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
        let new = st.chat("+15553334444").unwrap();
        assert_eq!((new.group, st.name(new)), (false, "+15553334444"), "no name yet: the number");

        let rec = st.learn(vec![("+15553334444".into(), "Dana".into()), (CREW.into(), "The Crew".into()), (SAM.into(), String::new())]).unwrap();
        assert_eq!(rec, json!({"names": {"+15553334444": "Dana", CREW: "The Crew"}}));
        assert_eq!(st.name(st.chat("+15553334444").unwrap()), "Dana");
        assert_eq!(st.name(st.chat(CREW).unwrap()), "The Crew", "contacts and groups win over the messages");
        assert_eq!(st.learn(vec![(CREW.into(), "The Crew".into())]), None, "nothing new, nothing to log");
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
        let line = request("send", "send", Some("+15550000000"), send_params(CREW, true, "hi"));
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, json!({"jsonrpc": "2.0", "id": "send", "method": "send", "params": {"account": "+15550000000", "groupId": CREW, "message": "hi"}}));
        assert_eq!(send_params(ALEX, false, "-x\n\"y\""), json!({"recipient": [ALEX], "message": "-x\n\"y\""}));
        assert_eq!(receipt_params(ALEX, &[1, 2]), json!({"recipient": ALEX, "targetTimestamp": [1, 2], "type": "read"}));
        let v: Value = serde_json::from_str(&request("accounts", "listAccounts", None, json!({}))).unwrap();
        assert_eq!(v["params"], json!({}));
    }

    #[test]
    fn the_socket_lines_round_trip() {
        for ask in [Ask::Send { id: 7, chat: CREW.into(), body: "hi\n\"there\"".into() }, Ask::Read { chat: ALEX.into() }] {
            assert!(!ask.line().contains('\n'));
            assert_eq!(parse_ask(&ask.line()), Some(ask));
        }
        assert_eq!(parse_ask(r#"{"send": {"chat": "x"}}"#), None, "no body");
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
