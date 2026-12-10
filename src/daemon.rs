//! The resident daemon: pure state (what is shown, what to run) driven by messages and keys.
use crate::actions::{focus_cmd, web_url};
use crate::apps::{self, App, command_line};
use crate::clipboard::{self, ClipData, FsOp};
use crate::commands::Commands;
use crate::history::History;
use crate::launcher::{Key, Launcher, Mode, Outcome};
use crate::results::{self, Row};
use crate::switcher::{Out, Switcher};
use crate::thumbs::Sched;
use crate::windows::{self, Mru, Snapshot, app_for_window, best_window};
use crate::ctl;
use egui::ColorImage;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

#[derive(Debug, PartialEq)]
pub enum Msg {
    /// Icon name or path, then its 24 px and 96 px renderings.
    Icon(String, Option<ColorImage>, Option<ColorImage>),
    Sway(windows::Snapshot),
    SwayGone,
    Apps(Vec<apps::App>),
    /// A PATH directory and the executable names now in it.
    CommandsDir(PathBuf, Vec<String>),
    Ctl(ctl::Cmd),
    /// Clipboard text for the launcher's query (handled by the UI).
    Paste(String),
    /// A new clipboard selection, for the history.
    Clip(ClipData),
    /// `woodhouse dmenu`: show these lines, answer with the chosen one.
    Dmenu(ctl::Dmenu),
    /// The file worker's answer to request `seq` (for `query`).
    Files { seq: u64, query: String, hits: Vec<crate::files::Hit> },
    /// A clipboard image decoded for the preview (handled by the UI).
    ClipImage(u64, ColorImage),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Hidden,
    Launcher,
    Switcher,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    Show(View),
    Hide,
    Sway(String),
    Shell(String, Option<PathBuf>),
    Argv(Vec<String>),
    /// Put this on the clipboard.
    Copy(ClipData),
    /// Put this file's contents on the clipboard (a stored entry too big to keep in memory).
    CopyFile(PathBuf, clipboard::Kind),
    /// Sway went away: the event loop should exit 0.
    Exit,
}

pub struct Daemon {
    apps: Vec<App>,
    commands: Commands,
    history: History,
    snapshot: Snapshot,
    mru: Mru,
    running: HashSet<String>,
    launcher: Launcher,
    switcher: Switcher,
    view: View,
    rows: Vec<Row>,
    sched: Sched,
    /// The first sway snapshot queued every window for a thumbnail.
    seeded: bool,
    /// The single history writer; None disables saving.
    saver: Option<mpsc::Sender<History>>,
    /// How many recently opened apps head the empty query's list.
    recent_count: usize,
    /// How many of `rows` are those recent apps.
    recent_rows: usize,
    clips: clipboard::Store,
    /// The clipboard directory's writer; None: nothing saved (tests).
    clip_saver: Option<mpsc::Sender<Vec<FsOp>>>,
    /// The query was set by the daemon: the UI moves the text cursor to its end.
    cursor_reset: bool,
    /// The clipboard image last asked to be decoded for the preview.
    image_asked: Option<u64>,
    home: PathBuf,
    /// The file worker's latest accepted hits, and the request they answer.
    files: Vec<crate::files::Hit>,
    /// The query `files` answers: Enter and Tab act on them only while it is the current one.
    files_for: String,
    files_seq: u64,
    /// Requests sent; the query last asked about; the request the UI has not taken yet.
    file_reqs: u64,
    file_query: Option<String>,
    file_req: Option<crate::files::Request>,
    snippets: Vec<(String, String)>,
    /// A script's menu while it is shown; it gets an answer when the launcher closes.
    dmenu: Option<ctl::Dmenu>,
}

impl Daemon {
    /// `save_dir` None disables saving (tests); otherwise one writer thread saves every history clone there.
    pub fn new(history: History, save_dir: Option<PathBuf>, recent_count: usize) -> Daemon {
        let saver = save_dir.map(|dir| {
            let (tx, rx) = mpsc::channel::<History>();
            std::thread::spawn(move || {
                for h in rx {
                    if let Err(e) = h.save(&dir) {
                        eprintln!("woodhouse: saving history failed: {e}");
                    }
                }
            });
            tx
        });
        Daemon {
            apps: Vec::new(),
            commands: Commands::default(),
            history,
            snapshot: Snapshot::default(),
            mru: Mru::default(),
            running: HashSet::new(),
            launcher: Launcher::default(),
            switcher: Switcher::open(Vec::new(), None),
            view: View::Hidden,
            rows: Vec::new(),
            sched: Sched::default(),
            seeded: false,
            saver,
            recent_count,
            recent_rows: 0,
            clips: clipboard::Store::empty(clipboard::Limits { max_items: 200, days: 30 }),
            clip_saver: None,
            cursor_reset: false,
            image_asked: None,
            home: std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(),
            files: Vec::new(),
            files_for: String::new(),
            files_seq: 0,
            file_reqs: 0,
            file_query: None,
            file_req: None,
            snippets: Vec::new(),
            dmenu: None,
        }
    }

    /// The prompt of the dmenu being shown.
    pub fn dmenu_prompt(&self) -> Option<&str> {
        self.dmenu.as_ref().map(|d| d.prompt.as_str())
    }

    pub fn dmenu_item(&self, idx: usize) -> Option<&str> {
        self.dmenu.as_ref()?.items.get(idx).map(String::as_str)
    }

    /// Answers the dmenu, if one is open (None: cancelled), and closes the launcher.
    fn answer_dmenu(&mut self, answer: Option<String>) -> Vec<Effect> {
        if let Some(d) = self.dmenu.take() {
            let _ = d.reply.0.send(answer);
        }
        self.hide()
    }

    /// Snippets from woodhouse.ini: name, text.
    pub fn with_snippets(mut self, snippets: Vec<(String, String)>) -> Daemon {
        self.snippets = snippets;
        self
    }

    pub fn snippet(&self, idx: usize) -> Option<&(String, String)> {
        self.snippets.get(idx)
    }

    /// The file request for the current query, once: the UI hands it to the file worker.
    pub fn take_file_request(&mut self) -> Option<crate::files::Request> {
        self.file_req.take()
    }

    /// The file behind `Row::File(i)`.
    pub fn file(&self, i: usize) -> Option<&crate::files::Hit> {
        self.files.get(i)
    }

    pub fn home(&self) -> &std::path::Path {
        &self.home
    }

    /// The selected clipboard image's file, once per image: the UI decodes it for the preview.
    pub fn take_image_request(&mut self) -> Option<(u64, PathBuf)> {
        let Some(Row::Clip { id, .. }) = self.rows.get(self.launcher.sel).filter(|_| self.view == View::Launcher) else { return None };
        let e = self.clips.get(*id).filter(|e| matches!(e.kind, clipboard::Kind::Png { .. }))?;
        if self.image_asked == Some(e.id) {
            return None;
        }
        self.image_asked = Some(e.id);
        Some((e.id, self.clips.body_path(e)?))
    }

    /// True once after the daemon replaced the query (the UI then puts the cursor at its end).
    pub fn take_cursor_reset(&mut self) -> bool {
        std::mem::take(&mut self.cursor_reset)
    }

    /// The clipboard history and its writer.
    pub fn with_clipboard(mut self, clips: clipboard::Store, saver: Option<mpsc::Sender<Vec<FsOp>>>) -> Daemon {
        (self.clips, self.clip_saver) = (clips, saver);
        self
    }

    pub fn clips(&self) -> &clipboard::Store {
        &self.clips
    }

    /// Whether new selections should be read for the history at all.
    pub fn clip_recording(&self) -> bool {
        self.clips.recording()
    }

    fn save_clips(&self, ops: Vec<FsOp>) {
        if let (false, Some(tx)) = (ops.is_empty(), &self.clip_saver) {
            let _ = tx.send(ops);
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// How many leading rows are recently opened apps (the launcher draws a line under them).
    pub fn recent_rows(&self) -> usize {
        self.recent_rows
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn launcher(&self) -> &Launcher {
        &self.launcher
    }

    /// The UI edits `query` here, then calls `on_query_edited`.
    pub fn launcher_mut(&mut self) -> &mut Launcher {
        &mut self.launcher
    }

    pub fn switcher(&self) -> Option<&Switcher> {
        (self.view == View::Switcher).then_some(&self.switcher)
    }

    pub fn history_queries(&self) -> Vec<String> {
        self.history.queries()
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn apps(&self) -> &[App] {
        &self.apps
    }

    pub fn sched_mut(&mut self) -> &mut Sched {
        &mut self.sched
    }

    /// The window the launcher previews: the selected window row's, or a running app's best one.
    pub fn preview_con(&self) -> Option<i64> {
        if self.view != View::Launcher || self.launcher.mode == Mode::History {
            return None;
        }
        match self.rows.get(self.launcher.sel)? {
            Row::Window { con_id, .. } => Some(*con_id),
            Row::App { idx, running: true, .. } => best_window(*idx, &self.apps, &self.snapshot.wins, &self.mru),
            _ => None,
        }
    }

    pub fn on_msg(&mut self, m: Msg) -> Vec<Effect> {
        // Taken before the inputs change: an App row's idx points into the old apps.
        let sel = self.rows.get(self.launcher.sel).and_then(|r| self.row_key(r));
        match m {
            Msg::Icon(..) | Msg::Paste(_) | Msg::ClipImage(..) => {}
            // Newest answer wins; one for an older query is fine until then (no flicker).
            Msg::Files { seq, query, hits } if seq > self.files_seq => {
                (self.files_seq, self.files, self.files_for) = (seq, hits, query);
                self.rebuild_if_open(sel);
            }
            Msg::Files { .. } => {}
            Msg::Clip(c) => {
                let ops = self.clips.record(c, clipboard::now_ms());
                self.save_clips(ops);
                self.rebuild_if_open(sel);
            }
            Msg::Sway(s) => {
                self.schedule_thumbs(&s);
                self.mru.update(&s);
                self.snapshot = s;
                self.switcher.refresh(self.mru.order().to_vec());
                self.refresh_running();
                self.rebuild_if_open(sel);
            }
            Msg::SwayGone => return vec![Effect::Exit],
            Msg::Apps(a) => {
                self.apps = a;
                self.refresh_running();
                self.rebuild_if_open(sel);
            }
            Msg::CommandsDir(d, names) => {
                self.commands.set_dir(d, names);
                self.rebuild_if_open(sel);
            }
            Msg::Ctl(c) => return self.on_ctl(c),
            Msg::Dmenu(m) => {
                self.answer_dmenu(None);
                self.dmenu = Some(m);
                self.reset_launcher("");
                return vec![Effect::Show(View::Launcher)];
            }
        }
        Vec::new()
    }

    fn on_ctl(&mut self, c: ctl::Cmd) -> Vec<Effect> {
        // Anything else asked for replaces a script's menu.
        if let Some(d) = self.dmenu.take() {
            let _ = d.reply.0.send(None);
        }
        match (c, self.view) {
            (ctl::Cmd::Clipboard, View::Launcher) if self.launcher.query.starts_with(';') => self.hide(),
            (ctl::Cmd::Clipboard, _) => {
                self.reset_launcher(";");
                vec![Effect::Show(View::Launcher)]
            }
            (ctl::Cmd::Apps, View::Launcher) => self.hide(),
            (ctl::Cmd::Apps, _) => {
                self.reset_launcher("");
                vec![Effect::Show(View::Launcher)]
            }
            (_, View::Switcher) => {
                self.switcher.step(c == ctl::Cmd::Windows);
                Vec::new()
            }
            (_, _) => {
                self.switcher = Switcher::open(self.mru.order().to_vec(), self.snapshot.focused);
                if c == ctl::Cmd::WindowsPrev {
                    self.switcher.sel = self.switcher.order.len().saturating_sub(1);
                }
                self.view = View::Switcher;
                vec![Effect::Show(View::Switcher)]
            }
        }
    }

    pub fn on_alt(&mut self, down: bool) -> Vec<Effect> {
        if self.view != View::Switcher {
            return Vec::new();
        }
        let out = self.switcher.alt(down);
        self.finish_switch(out)
    }

    pub fn on_key(&mut self, k: Key) -> Vec<Effect> {
        if self.view == View::Launcher && k == Key::Tab && self.complete_dir() {
            return Vec::new();
        }
        match self.view {
            View::Hidden => Vec::new(),
            View::Switcher => {
                let out = self.switcher.key(k);
                self.finish_switch(out)
            }
            View::Launcher if matches!(k, Key::Pin | Key::Delete) => {
                self.launcher.armed = None;
                self.clip_key(k);
                Vec::new()
            }
            View::Launcher => {
                // Any key disarms; Enter on the armed row is the confirmation.
                let armed = self.launcher.armed.take();
                let typed = self.launcher.query.trim().to_string();
                if self.dmenu.is_some() && (k == Key::CtrlEnter || (k == Key::Enter && self.rows.is_empty())) {
                    // dmenu's way: the typed text when nothing matches, or on demand.
                    return if typed.is_empty() { Vec::new() } else { self.answer_dmenu(Some(typed)) };
                }
                // A script's menu has no search history.
                let history = if self.dmenu.is_some() { Vec::new() } else { self.history.queries() };
                match self.launcher.key(k, self.rows.len(), &history) {
                    Outcome::None => Vec::new(),
                    Outcome::Close => self.hide(),
                    Outcome::FillQuery(_) => {
                        self.rebuild();
                        Vec::new()
                    }
                    Outcome::Activate { row, new_instance } => self.activate(row, new_instance, armed),
                    Outcome::AltActivate { row } => self.alt_activate(row),
                    // The clipboard and emoji lists have no command line to run.
                    Outcome::RunTyped(_) if self.launcher.query.starts_with([';', ':']) => Vec::new(),
                    Outcome::RunTyped(q) => self.run_typed(q),
                }
            }
        }
    }

    /// A fresh launcher: no rows from a previous show's file search.
    fn reset_launcher(&mut self, query: &str) {
        self.launcher = Launcher { query: query.into(), ..Launcher::default() };
        self.files.clear();
        self.files_for.clear();
        self.file_query = None;
        self.view = View::Launcher;
        self.cursor_reset = true;
        self.on_query_edited();
    }

    /// The UI edited `launcher.query`.
    pub fn on_query_edited(&mut self) {
        self.launcher.edited();
        self.rebuild();
    }

    /// Ctrl+S / Ctrl+D on a clipboard row: pin or delete it. A pinned entry stays selected
    /// where it moved to; after a delete the selection keeps its place.
    fn clip_key(&mut self, k: Key) {
        let Some(&Row::Clip { id, .. }) = self.rows.get(self.launcher.sel) else { return };
        let ops = if k == Key::Pin { self.clips.toggle_pin(id) } else { self.clips.remove(id) };
        self.save_clips(ops);
        let sel = self.launcher.sel;
        self.rebuild();
        self.launcher.sel = match self.rows.iter().position(|r| matches!(r, Row::Clip { id: i, .. } if *i == id)) {
            Some(i) => i,
            None => sel.min(self.rows.len().saturating_sub(1)),
        };
    }

    /// The file behind `Row::File(i)`, if it answers the query now typed (older hits stay on
    /// screen until the new ones come, but are not acted on).
    fn current_file(&self, i: usize) -> Option<&crate::files::Hit> {
        self.files.get(i).filter(|_| self.files_for == self.launcher.query.trim())
    }

    /// Tab on a directory row: its path, with a slash, becomes the query.
    fn complete_dir(&mut self) -> bool {
        let Some(Row::File(i)) = self.rows.get(self.launcher.sel) else { return false };
        let Some(h) = self.current_file(*i).filter(|h| h.dir) else { return false };
        let p = crate::files::tilde(&h.path, &self.home);
        self.launcher.query = if p.ends_with('/') { p } else { format!("{p}/") };
        self.cursor_reset = true;
        self.on_query_edited();
        true
    }

    /// Alt+Enter: a file's path to the clipboard.
    fn alt_activate(&mut self, row: usize) -> Vec<Effect> {
        let Some(Row::File(i)) = self.rows.get(row) else { return Vec::new() };
        let Some(path) = self.current_file(*i).map(|h| h.path.to_string_lossy().into_owned()) else { return Vec::new() };
        let mut fx = vec![Effect::Copy(ClipData::Text(path))];
        fx.extend(self.hide());
        fx
    }

    /// The selected clipboard entry, if a clipboard row is selected.
    pub fn selected_clip(&self) -> Option<u64> {
        match self.rows.get(self.launcher.sel) {
            Some(Row::Clip { id, .. }) if self.view == View::Launcher => Some(*id),
            _ => None,
        }
    }

    /// A decoded image arrived for an entry no longer selected: ask again for the one that is.
    pub fn image_dropped(&mut self) {
        self.image_asked = None;
    }

    fn finish_switch(&mut self, out: Out) -> Vec<Effect> {
        match out {
            Out::Stay => Vec::new(),
            Out::Cancel => self.hide(),
            Out::Switch(con) => {
                // Only ever focus a con present in the latest snapshot.
                let mut fx = match self.snapshot.wins.iter().find(|w| w.con_id == con) {
                    Some(w) => vec![Effect::Sway(focus_cmd(con, w.workspace.is_none()))],
                    None => Vec::new(),
                };
                fx.extend(self.hide());
                fx
            }
        }
    }

    /// `armed`: the system action the previous Enter armed, if any.
    fn activate(&mut self, row: usize, new_instance: bool, armed: Option<usize>) -> Vec<Effect> {
        let query = self.launcher.query.trim().to_string();
        let (effect, key) = match self.rows.get(row) {
            None => return Vec::new(),
            Some(Row::App { idx, .. }) => {
                let app = &self.apps[*idx];
                self.history.push_recent(&app.id);
                let win = best_window(*idx, &self.apps, &self.snapshot.wins, &self.mru).filter(|_| !new_instance);
                let e = match win {
                    Some(con) => self.focus(con),
                    None => Effect::Shell(command_line(app), app.path.clone()),
                };
                (e, Some(format!("app:{}", app.id)))
            }
            Some(Row::Window { con_id, .. }) => (self.focus(*con_id), None),
            Some(Row::Command(n)) => (Effect::Shell(n.clone(), None), Some(cmd_key(n))),
            Some(Row::Run(q)) => (Effect::Shell(q.clone(), None), Some(cmd_key(q))),
            Some(Row::Web(q)) => (Effect::Argv(vec!["firefox".into(), web_url(q)]), None),
            // `--`: a negative result is not an option.
            Some(Row::Calc(v)) => (Effect::Copy(ClipData::Text(v.clone())), None),
            Some(Row::Dmenu { idx, .. }) => {
                let item = self.dmenu_item(*idx).map(str::to_string);
                return self.answer_dmenu(item);
            }
            Some(Row::Snippet { idx, .. }) => {
                let Some((name, text)) = self.snippets.get(*idx) else { return Vec::new() };
                (Effect::Copy(ClipData::Text(text.clone())), Some(format!("snip:{name}")))
            }
            Some(Row::File(i)) => {
                let Some(h) = self.current_file(*i) else { return Vec::new() };
                let target = if new_instance { h.path.parent().unwrap_or(&h.path) } else { &h.path };
                (Effect::Argv(vec!["xdg-open".into(), target.to_string_lossy().into_owned()]), None)
            }
            Some(Row::Clip { id, .. }) => {
                let Some(e) = self.clips.get(*id) else { return Vec::new() };
                let effect = match (&e.body, self.clips.body_path(e)) {
                    (Some(b), _) => Effect::Copy(ClipData::Text(b.to_string())),
                    (None, Some(p)) => Effect::CopyFile(p, e.kind.clone()),
                    (None, None) => return Vec::new(),
                };
                // Not a search worth remembering, and no usage to count.
                let mut fx = vec![effect];
                fx.extend(self.hide());
                return fx;
            }
            // Emoji searches are not worth remembering: an empty query keeps them out of history.
            Some(Row::Emoji { e, .. }) => return self.finish_launch(Effect::Copy(ClipData::Text(e.to_string())), Some(crate::emoji::key(e)), ""),
            Some(Row::System { idx, .. }) => {
                let a = &crate::system::ACTIONS[*idx];
                if a.confirm.is_some() && armed != Some(*idx) {
                    self.launcher.armed = Some(*idx);
                    return Vec::new();
                }
                (Effect::Argv(a.argv.iter().map(|s| s.to_string()).collect()), Some(format!("sys:{}", a.name)))
            }
        };
        self.finish_launch(effect, key, &query)
    }

    fn run_typed(&mut self, q: String) -> Vec<Effect> {
        let key = cmd_key(&q);
        self.finish_launch(Effect::Shell(q.clone(), None), Some(key), &q)
    }

    fn finish_launch(&mut self, effect: Effect, key: Option<String>, query: &str) -> Vec<Effect> {
        if let Some(k) = key {
            let now = crate::history::now_secs();
            self.history.bump(&k, now);
            // Only apps are ranked by what was typed before picking them.
            if k.starts_with("app:") {
                self.history.adapt(query, &k, now);
            }
        }
        self.history.push_query(query);
        if let Some(tx) = &self.saver {
            let _ = tx.send(self.history.clone());
        }
        let mut fx = vec![effect];
        fx.extend(self.hide());
        fx
    }

    fn focus(&self, con: i64) -> Effect {
        let hidden = self.snapshot.wins.iter().any(|w| w.con_id == con && w.workspace.is_none());
        Effect::Sway(focus_cmd(con, hidden))
    }

    /// Closes whatever is shown (also the UI's scrim click and a compositor-closed surface).
    pub fn hide(&mut self) -> Vec<Effect> {
        if let Some(d) = self.dmenu.take() {
            let _ = d.reply.0.send(None);
        }
        self.view = View::Hidden;
        vec![Effect::Hide]
    }

    /// Thumbnail one-shots: every window at start, a window that lost focus; forgets closed ones.
    fn schedule_thumbs(&mut self, s: &Snapshot) {
        let has = |con: i64| s.wins.iter().any(|w| w.con_id == con);
        for w in self.snapshot.wins.iter().filter(|w| !has(w.con_id)) {
            self.sched.forget(w.con_id);
        }
        if let Some(x) = self.snapshot.focused.filter(|x| s.focused != Some(*x) && has(*x)) {
            self.sched.focus_lost(x, Instant::now());
        }
        if !std::mem::replace(&mut self.seeded, true) {
            self.sched.seed(&s.wins.iter().map(|w| w.con_id).collect::<Vec<_>>());
        }
        self.sched.retry_deferred();
    }

    fn refresh_running(&mut self) {
        self.running = self
            .snapshot
            .wins
            .iter()
            .filter_map(|w| app_for_window(w, &self.apps))
            .map(|i| self.apps[i].id.clone())
            .collect();
    }

    /// What a row stands for, stable across rebuilds (an App row's idx is not).
    fn row_key(&self, r: &Row) -> Option<String> {
        Some(match r {
            Row::App { idx, .. } => format!("app:{}", self.apps.get(*idx)?.id),
            Row::Window { con_id, .. } => format!("win:{con_id}"),
            Row::Command(n) => format!("cmd:{n}"),
            Row::Run(q) => format!("run:{q}"),
            Row::Web(q) => format!("web:{q}"),
            Row::Calc(v) => format!("calc:{v}"),
            Row::System { idx, .. } => format!("sys:{idx}"),
            Row::Clip { id, .. } => format!("clip:{id}"),
            Row::Emoji { e, .. } => crate::emoji::key(e),
            Row::File(i) => format!("file:{}", self.files.get(*i)?.path.display()),
            Row::Snippet { idx, .. } => format!("snip:{}", self.snippets.get(*idx)?.0),
            Row::Dmenu { idx, .. } => format!("dmenu:{idx}"),
        })
    }

    /// A background rebuild: keeps the row `sel` (its `row_key`) selected if it is still there.
    fn rebuild_if_open(&mut self, sel: Option<String>) {
        // A script's menu depends on none of the background updates.
        if self.view != View::Launcher || self.dmenu.is_some() {
            return;
        }
        self.rebuild();
        if self.launcher.mode == Mode::Search
            && let Some(i) = self.rows.iter().position(|r| sel.is_some() && self.row_key(r) == sel)
        {
            self.launcher.sel = i;
        }
    }

    fn rebuild(&mut self) {
        let h = &self.history;
        let now = crate::history::now_secs();
        let usage = |k: &str| (h.frecency(k, now) * 100.0) as u32;
        let adapted = h.adaptive(self.launcher.query.trim(), now);
        let adaptive = |k: &str| adapted.get(k).map_or(0, |u| (u * 100.0) as u32);
        // Most recent first: results keeps this order among equal scores.
        let mru = self.mru.order();
        let mut wins = self.snapshot.wins.clone();
        wins.sort_by_key(|w| mru.iter().position(|c| *c == w.con_id).unwrap_or(usize::MAX));
        let recents: Vec<usize> =
            self.history.recents().filter_map(|id| self.apps.iter().position(|a| a.id == id)).take(self.recent_count).collect();
        let query = self.launcher.query.trim();
        self.recent_rows = if query.is_empty() { recents.len() } else { 0 };
        let clips = self.clips.ordered();
        let file_req = if self.dmenu.is_some() { None } else { crate::files::request(query, &self.home) };
        if file_req.is_none() {
            self.file_query = None;
        } else if self.file_query.as_deref() != Some(query) {
            self.file_reqs += 1;
            self.file_query = Some(query.to_string());
            self.file_req = file_req.clone().map(|r| (self.file_reqs, query.to_string(), r));
        }
        self.rows = results::build(
            query,
            &results::Inputs {
                apps: &self.apps,
                running: &self.running,
                windows: &wins,
                commands: &self.commands,
                usage: &usage,
                adaptive: &adaptive,
                recents: &recents,
                clips: &clips,
                files: file_req.is_some().then_some(self.files.len()),
                snippets: &self.snippets,
                dmenu: self.dmenu.as_ref().map(|d| d.items.as_slice()),
            },
        );
        if self.launcher.mode == Mode::Search {
            self.launcher.sel = self.launcher.sel.min(self.rows.len().saturating_sub(1));
        }
    }
}

fn cmd_key(cmdline: &str) -> String {
    format!("cmd:{}", cmdline.split_whitespace().next().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctl::Cmd;
    use crate::windows::Win;

    fn app(id: &str, name: &str) -> App {
        App {
            id: id.into(),
            name: name.into(),
            generic: None,
            comment: None,
            keywords: vec![],
            exec: name.to_lowercase(),
            icon: None,
            terminal: false,
            path: None,
            wm_class: None,
        }
    }

    fn win(id: i64, app_id: &str, ws: Option<&str>) -> Win {
        Win { con_id: id, app_id: app_id.into(), title: String::new(), workspace: ws.map(Into::into), ft_ident: None, size: (1, 1), on_screen: None }
    }

    fn daemon(wins: Vec<Win>, focused: Option<i64>) -> Daemon {
        let mut d = Daemon::new(History::default(), None, 6);
        d.on_msg(Msg::Apps(vec![app("firefox.desktop", "Firefox")]));
        d.on_msg(Msg::Sway(Snapshot { wins, focused, ..Default::default() }));
        d
    }

    fn type_query(d: &mut Daemon, q: &str) {
        d.launcher.query = q.into();
        d.on_query_edited();
    }

    fn argv(a: &[&str]) -> Effect {
        Effect::Argv(a.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn destructive_needs_second_enter() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "poweroff");
        assert!(matches!(d.rows()[d.launcher.sel], Row::System { idx: 5, .. }), "{:?}", d.rows());
        assert_eq!(d.on_key(Key::Enter), vec![]);
        assert_eq!(d.launcher.armed, Some(5), "the action, not the row");
        assert_eq!(d.on_key(Key::Enter), vec![argv(&["systemctl", "poweroff"]), Effect::Hide]);
    }

    #[test]
    fn moving_or_typing_disarms() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "reboot");
        d.on_key(Key::Enter);
        d.on_key(Key::Down);
        d.on_key(Key::Up);
        assert_eq!(d.launcher.armed, None);
        assert_eq!(d.on_key(Key::Enter), vec![], "armed again, not run");
        type_query(&mut d, "reboo");
        assert_eq!(d.launcher.armed, None);
    }

    #[test]
    fn lock_runs_at_once() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "lock");
        assert_eq!(d.on_key(Key::Enter), vec![argv(&["swaylock", "-f", "-c", "000000"]), Effect::Hide]);
    }

    fn clip_launcher(texts: &[&str]) -> Daemon {
        let mut d = daemon(vec![], None);
        for t in texts {
            d.on_msg(Msg::Clip(ClipData::Text(t.to_string())));
        }
        assert_eq!(d.on_msg(Msg::Ctl(Cmd::Clipboard)), vec![Effect::Show(View::Launcher)]);
        d
    }

    #[test]
    fn clipboard_cmd_opens_with_the_prefix() {
        let mut d = clip_launcher(&["a", "b"]);
        assert_eq!(d.launcher.query, ";");
        assert_eq!(d.rows().len(), 2);
        assert!(d.take_cursor_reset());
        assert!(!d.take_cursor_reset());
    }

    #[test]
    fn clip_enter_copies_without_history() {
        let mut d = clip_launcher(&["a", "b"]);
        assert_eq!(d.on_key(Key::Enter), vec![Effect::Copy(ClipData::Text("b".into())), Effect::Hide]);
        assert!(d.history.queries().is_empty());
    }

    #[test]
    fn pin_and_delete_keys() {
        let mut d = clip_launcher(&["a", "b", "c"]);
        d.on_key(Key::Down); // "b"
        assert_eq!(d.on_key(Key::Pin), vec![]);
        assert_eq!(d.clips().ordered()[0].preview, "b");
        assert_eq!(d.launcher.sel, 0, "the selection follows the pinned entry");
        d.on_key(Key::Pin);
        assert!(!d.clips().ordered().iter().any(|e| e.pinned), "a second Ctrl+S unpins the same entry");
        d.launcher.sel = 2; // "a", the last
        d.on_key(Key::Delete);
        let left: Vec<&str> = d.clips().ordered().iter().map(|e| e.preview.as_str()).collect();
        assert_eq!(left, ["c", "b"], "unpinned, b is back in its place");
        assert_eq!(d.launcher.sel, 1, "clamped to the new last row");
    }

    #[test]
    fn ctrl_enter_does_nothing_in_clipboard() {
        let mut d = clip_launcher(&["a"]);
        assert_eq!(d.on_key(Key::CtrlEnter), vec![]);
    }

    #[test]
    fn image_request_once_per_selected_image() {
        let dir = std::env::temp_dir().join(format!("woodhouse-imgreq-{}", std::process::id()));
        let store = clipboard::Store::load(&dir, clipboard::Limits { max_items: 9, days: 9 }, clipboard::now_ms());
        let mut d = daemon(vec![], None).with_clipboard(store, None);
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x02".to_vec();
        b.resize(40, 0);
        d.on_msg(Msg::Clip(ClipData::Png(std::sync::Arc::from(b))));
        d.on_msg(Msg::Clip(ClipData::Text("t".into())));
        d.on_msg(Msg::Ctl(Cmd::Clipboard));
        assert_eq!(d.take_image_request(), None, "the text is selected");
        d.on_key(Key::Down);
        let (id, path) = d.take_image_request().expect("the image is selected");
        assert!(path.starts_with(&dir) && path.extension().is_some_and(|e| e == "png"));
        assert_eq!(d.take_image_request(), None, "asked once");
        d.on_key(Key::Up);
        d.on_key(Key::Down);
        assert_eq!(d.take_image_request(), None, "still the image on screen");
        assert!(d.clips().get(id).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn emoji_enter_copies_and_counts() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, ":thumbs");
        assert_eq!(d.on_key(Key::Enter), vec![Effect::Copy(ClipData::Text("👍".into())), Effect::Hide]);
        assert!(d.history.frecency("emoji:👍", crate::history::now_secs()) > 0.0);
        assert!(d.history.queries().is_empty(), "emoji searches stay out of the search history");
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, ":");
        assert_eq!(d.rows()[0], Row::Emoji { e: "👍", hl: vec![] }, "used ones first");
    }

    fn hit(p: &str, dir: bool) -> crate::files::Hit {
        crate::files::Hit { path: p.into(), dir, hl: vec![] }
    }

    fn browsing(q: &str) -> (Daemon, u64) {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, q);
        let (seq, query, req) = d.take_file_request().expect("a file query asks the worker");
        assert_eq!((query.as_str(), req), (q, crate::files::Req::Browse("/usr".into(), "s".into())));
        assert_eq!(d.take_file_request(), None, "asked once per query");
        (d, seq)
    }

    #[test]
    fn stale_file_reply_ignored() {
        let (mut d, s1) = browsing("/usr/s");
        type_query(&mut d, "/usr/sh");
        let (s2, ..) = d.take_file_request().unwrap();
        d.on_msg(Msg::Files { seq: s2, query: "/usr/sh".into(), hits: vec![hit("/usr/share", true)] });
        d.on_msg(Msg::Files { seq: s1, query: "/usr/s".into(), hits: vec![hit("/usr/sbin", true), hit("/usr/src", true)] });
        assert_eq!(d.rows(), [Row::File(0)]);
        assert_eq!(d.file(0).unwrap().path, std::path::Path::new("/usr/share"));
    }

    #[test]
    fn tab_completes_a_dir_else_moves_down() {
        let (mut d, s) = browsing("/usr/s");
        d.on_msg(Msg::Files { seq: s, query: "/usr/s".into(), hits: vec![hit("/usr/share", true), hit("/usr/sbin.txt", false)] });
        d.on_key(Key::Tab);
        assert_eq!(d.launcher.query, "/usr/share/");
        assert!(d.take_cursor_reset());
        let (mut d, s) = browsing("/usr/s");
        d.on_msg(Msg::Files { seq: s, query: "/usr/s".into(), hits: vec![hit("/usr/a.txt", false), hit("/usr/b.txt", false)] });
        d.on_key(Key::Tab);
        assert_eq!((d.launcher.query.as_str(), d.launcher.sel), ("/usr/s", 1));
    }

    #[test]
    fn file_keys() {
        let (mut d, s) = browsing("/usr/s");
        d.on_msg(Msg::Files { seq: s, query: "/usr/s".into(), hits: vec![hit("/usr/share/x.txt", false)] });
        assert_eq!(d.on_key(Key::AltEnter), vec![Effect::Copy(ClipData::Text("/usr/share/x.txt".into())), Effect::Hide]);
        let (mut d, s) = browsing("/usr/s");
        d.on_msg(Msg::Files { seq: s, query: "/usr/s".into(), hits: vec![hit("/usr/share/x.txt", false)] });
        assert_eq!(d.on_key(Key::ShiftEnter), vec![argv(&["xdg-open", "/usr/share"]), Effect::Hide]);
        let (mut d, s) = browsing("/usr/s");
        d.on_msg(Msg::Files { seq: s, query: "/usr/s".into(), hits: vec![hit("/usr/share/x.txt", false)] });
        assert_eq!(d.on_key(Key::Enter), vec![argv(&["xdg-open", "/usr/share/x.txt"]), Effect::Hide]);
    }

    #[test]
    fn two_picks_teach_the_query() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Apps(vec![app("firefox.desktop", "Firefox"), app("files.desktop", "Gnome Files")]));
        let first = |d: &Daemon| match &d.rows()[0] { Row::App { idx, .. } => d.apps()[*idx].name.clone(), r => format!("{r:?}") };
        for _ in 0..2 {
            d.on_msg(Msg::Ctl(Cmd::Apps));
            type_query(&mut d, "fi");
            assert_eq!(first(&d), "Firefox");
            d.on_key(Key::Down);
            d.on_key(Key::Enter);
        }
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "f");
        assert_eq!(first(&d), "Gnome Files", "picked twice after typing fi");
    }

    #[test]
    fn snippet_enter_copies() {
        let mut d = daemon(vec![], None).with_snippets(vec![("sig".into(), "Matt\nSent".into())]);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "sig");
        assert_eq!(d.on_key(Key::Enter), vec![Effect::Copy(ClipData::Text("Matt\nSent".into())), Effect::Hide]);
    }

    fn dmenu(d: &mut Daemon, items: &[&str]) -> std::sync::mpsc::Receiver<Option<String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let m = ctl::Dmenu { prompt: "pick".into(), items: items.iter().map(|s| s.to_string()).collect(), reply: ctl::Reply(tx) };
        assert_eq!(d.on_msg(Msg::Dmenu(m)), vec![Effect::Show(View::Launcher)]);
        rx
    }

    #[test]
    fn dmenu_enter_replies_and_keeps_no_history() {
        let mut d = daemon(vec![], None);
        let rx = dmenu(&mut d, &["alpha", "beta", "gamma"]);
        assert_eq!(d.rows().len(), 3);
        assert_eq!(d.dmenu_prompt(), Some("pick"));
        type_query(&mut d, "bt");
        assert_eq!(d.rows(), [Row::Dmenu { idx: 1, hl: vec![0, 2] }]);
        assert_eq!(d.on_key(Key::Enter), vec![Effect::Hide]);
        assert_eq!(rx.try_recv().unwrap().as_deref(), Some("beta"));
        assert!(d.history.queries().is_empty() && d.dmenu_prompt().is_none());
    }

    #[test]
    fn dmenu_typed_text_when_nothing_matches_or_ctrl_enter() {
        let mut d = daemon(vec![], None);
        let rx = dmenu(&mut d, &["alpha"]);
        type_query(&mut d, "zzz");
        d.on_key(Key::Enter);
        assert_eq!(rx.try_recv().unwrap().as_deref(), Some("zzz"));
        let rx = dmenu(&mut d, &["alpha"]);
        type_query(&mut d, "al");
        assert_eq!(d.on_key(Key::CtrlEnter), vec![Effect::Hide]);
        assert_eq!(rx.try_recv().unwrap().as_deref(), Some("al"));
    }

    #[test]
    fn dmenu_cancel_and_replace_reply_none() {
        let mut d = daemon(vec![], None);
        let first = dmenu(&mut d, &["a"]);
        let second = dmenu(&mut d, &["b"]);
        assert_eq!(first.try_recv().unwrap(), None, "a second dmenu cancels the first");
        d.on_key(Key::Esc);
        assert_eq!(second.try_recv().unwrap(), None);
        let third = dmenu(&mut d, &["c"]);
        d.on_msg(Msg::Ctl(Cmd::Windows));
        assert_eq!(third.try_recv().unwrap(), None, "the switcher replaces it");
    }

    #[test]
    fn stale_file_hits_are_shown_but_not_acted_on() {
        let (mut d, s) = browsing("/usr/s");
        d.on_msg(Msg::Files { seq: s, query: "/usr/s".into(), hits: vec![hit("/usr/share", true)] });
        type_query(&mut d, "/usr/sx");
        assert_eq!(d.rows(), [Row::File(0)], "no flicker while the new answer is coming");
        assert_eq!(d.on_key(Key::Enter), vec![], "but Enter does not open the old hit");
        assert_eq!(d.on_key(Key::AltEnter), vec![]);
        d.on_key(Key::Tab);
        assert_eq!(d.launcher.query, "/usr/sx", "nor does Tab complete it");
        d.on_msg(Msg::Ctl(Cmd::Apps));
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "/usr/sx");
        assert!(d.rows().is_empty(), "a new show starts without old hits");
    }

    #[test]
    fn dmenu_ignores_background_rebuilds() {
        let mut d = daemon(vec![], None);
        let _rx = dmenu(&mut d, &["alpha", "beta"]);
        d.launcher.sel = 1;
        d.on_msg(Msg::Sway(Snapshot::default()));
        assert_eq!(d.launcher.sel, 1);
        assert_eq!(d.rows().len(), 2);
    }

    #[test]
    fn clip_msg_records() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Clip(ClipData::Text("hello".into())));
        assert_eq!(d.clips().ordered()[0].preview, "hello");
    }

    #[test]
    fn apps_toggles() {
        let mut d = daemon(vec![], None);
        assert_eq!(d.on_msg(Msg::Ctl(Cmd::Apps)), vec![Effect::Show(View::Launcher)]);
        assert_eq!(d.on_msg(Msg::Ctl(Cmd::Apps)), vec![Effect::Hide]);
    }

    #[test]
    fn repeated_alt_tab_before_focus() {
        let wins = ["a", "b", "c", "d"].iter().zip(1..).map(|(n, i)| win(i, n, Some("1"))).collect();
        let mut d = daemon(wins, Some(1));
        assert_eq!(d.mru.order(), [1, 2, 3, 4]);
        assert_eq!(d.on_msg(Msg::Ctl(Cmd::Windows)), vec![Effect::Show(View::Switcher)]);
        d.on_msg(Msg::Ctl(Cmd::Windows));
        d.on_msg(Msg::Ctl(Cmd::Windows));
        assert_eq!(d.on_alt(false), vec![Effect::Sway("[con_id=4] focus".into()), Effect::Hide]);
    }

    #[test]
    fn quick_alt_tab_from_empty_workspace_focuses_most_recent() {
        let mut d = daemon(vec![win(1, "a", Some("1")), win(2, "b", Some("1"))], Some(1));
        d.on_msg(Msg::Sway(Snapshot { wins: vec![win(1, "a", Some("1")), win(2, "b", Some("1"))], focused: None, ..Default::default() }));
        d.on_msg(Msg::Ctl(Cmd::Windows));
        assert_eq!(d.on_alt(false), vec![Effect::Sway("[con_id=1] focus".into()), Effect::Hide]);
    }

    #[test]
    fn stale_con_is_never_switched_to() {
        let mut d = daemon(vec![win(1, "a", Some("1"))], Some(1));
        d.view = View::Switcher;
        d.switcher = Switcher::open(vec![1, 99], Some(1));
        assert_eq!(d.on_alt(false), vec![Effect::Hide]);
    }

    #[test]
    fn esc_clear_rebuilds_rows() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        let empty: Vec<Row> = d.rows().iter().map(|_| Row::Run(String::new())).collect();
        type_query(&mut d, "fire");
        d.on_key(Key::Esc);
        assert_eq!(d.rows().len(), empty.len());
        assert!(matches!(d.rows()[0], Row::App { hl: ref h, .. } if h.is_empty()));
        assert_eq!(d.launcher().query, "");
    }

    #[test]
    fn selection_clamps_when_rows_shrink() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Apps(vec![app("a.desktop", "Aa"), app("b.desktop", "Ab"), app("c.desktop", "Ac")]));
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "a");
        d.on_key(Key::Down);
        d.on_key(Key::Down);
        assert_eq!(d.launcher().sel, 2);
        d.on_msg(Msg::Apps(vec![app("a.desktop", "Aa")]));
        assert_eq!((d.rows().len(), d.launcher().sel), (2, 1)); // app + web row
    }

    #[test]
    fn background_rebuild_keeps_the_selected_row() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Apps(vec![app("b.desktop", "Ab"), app("c.desktop", "Ac")]));
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "a");
        d.on_key(Key::Down);
        assert_eq!(d.preview_name(), Some("Ac"));
        d.on_msg(Msg::Apps(vec![app("a.desktop", "Aa"), app("b.desktop", "Ab"), app("c.desktop", "Ac")]));
        assert_eq!((d.launcher().sel, d.preview_name()), (2, Some("Ac")));
        d.on_msg(Msg::Sway(Snapshot { wins: vec![win(5, "x", Some("1"))], focused: Some(5), ..Default::default() }));
        assert_eq!(d.preview_name(), Some("Ac"));
    }

    impl Daemon {
        fn preview_name(&self) -> Option<&str> {
            match self.rows.get(self.launcher.sel)? {
                Row::App { idx, .. } => Some(&self.apps[*idx].name),
                _ => None,
            }
        }
    }

    #[test]
    fn window_rows_tie_in_most_recent_order() {
        let wins = || {
            let mut w = vec![win(1, "a", Some("1")), win(2, "b", Some("1"))];
            w.iter_mut().for_each(|w| w.title = "notes".into());
            w
        };
        let mut d = daemon(wins(), Some(1));
        d.on_msg(Msg::Sway(Snapshot { wins: wins(), focused: Some(2), ..Default::default() }));
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "notes");
        let cons: Vec<i64> = d.rows().iter().filter_map(|r| if let Row::Window { con_id, .. } = r { Some(*con_id) } else { None }).collect();
        assert_eq!(cons, [2, 1]);
    }

    #[test]
    fn windows_prev_opens_on_last() {
        let mut d = daemon(vec![win(1, "a", Some("1")), win(2, "b", Some("1")), win(3, "c", Some("1"))], Some(1));
        d.on_msg(Msg::Ctl(Cmd::WindowsPrev));
        assert_eq!(d.switcher().unwrap().sel, 2);
        d.on_msg(Msg::Ctl(Cmd::WindowsPrev));
        assert_eq!(d.switcher().unwrap().sel, 1);
    }

    #[test]
    fn views_replace_each_other() {
        let mut d = daemon(vec![win(1, "a", Some("1")), win(2, "b", Some("1"))], Some(1));
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "fi");
        assert_eq!(d.on_msg(Msg::Ctl(Cmd::Windows)), vec![Effect::Show(View::Switcher)]);
        assert_eq!(d.view(), View::Switcher);
        assert_eq!(d.on_msg(Msg::Ctl(Cmd::Apps)), vec![Effect::Show(View::Launcher)]);
        let l = d.launcher();
        assert_eq!((l.query.as_str(), l.sel, l.mode), ("", 0, Mode::Search));
        d.on_key(Key::Esc);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        assert_eq!(d.launcher().query, "");
    }

    fn hidden_firefox() -> Daemon {
        let mut d = daemon(vec![win(9, "firefox", None)], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "fire");
        assert!(matches!(d.rows()[0], Row::App { running: true, .. }));
        d
    }

    #[test]
    fn running_app_focuses() {
        let mut d = hidden_firefox();
        assert_eq!(d.on_key(Key::Enter), vec![Effect::Sway("[con_id=9] scratchpad show".into()), Effect::Hide]);
    }

    #[test]
    fn shift_enter_launches_anyway() {
        let mut d = hidden_firefox();
        assert_eq!(d.on_key(Key::ShiftEnter), vec![Effect::Shell("firefox".into(), None), Effect::Hide]);
    }

    #[test]
    fn calc_row_copies_and_web_is_one_down() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "2-5");
        assert_eq!(d.on_key(Key::Enter), vec![Effect::Copy(ClipData::Text("-3".into())), Effect::Hide]);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "2-5");
        d.on_key(Key::Down);
        assert!(matches!(&d.on_key(Key::Enter)[0], Effect::Argv(a) if a[0] == "firefox"));
    }

    #[test]
    fn web_row_opens_firefox() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "  rust egui ");
        assert_eq!(d.rows(), [Row::Web("rust egui".into())]);
        assert_eq!(
            d.on_key(Key::Enter),
            vec![Effect::Argv(vec!["firefox".into(), "https://duckduckgo.com/?q=rust%20egui".into()]), Effect::Hide]
        );
        assert_eq!(d.history.queries(), ["rust egui"]);
    }

    #[test]
    fn activation_bumps_usage() {
        let mut d = hidden_firefox();
        d.on_key(Key::Enter);
        assert!((d.history.frecency("app:firefox.desktop", crate::history::now_secs()) - 1.0).abs() < 1e-3);
        assert_eq!(d.history.queries(), ["fire"]);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        type_query(&mut d, "ls -la");
        assert_eq!(d.on_key(Key::CtrlEnter), vec![Effect::Shell("ls -la".into(), None), Effect::Hide]);
        assert!((d.history.frecency("cmd:ls", crate::history::now_secs()) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn opened_apps_head_the_launcher_as_recents() {
        let mut d = daemon(vec![], None);
        d.on_msg(Msg::Apps(vec![app("firefox.desktop", "Firefox"), app("gimp.desktop", "Gimp")]));
        d.on_msg(Msg::Ctl(Cmd::Apps));
        assert_eq!(d.recent_rows(), 0, "no recents yet");
        type_query(&mut d, "gimp");
        d.on_key(Key::Enter);
        d.on_msg(Msg::Ctl(Cmd::Apps));
        let a = |idx| Row::App { idx, running: false, hl: vec![] };
        assert_eq!((d.rows(), d.recent_rows(), d.launcher.sel), (&[a(1), a(0)][..], 1, 0));
        type_query(&mut d, "g");
        assert_eq!(d.recent_rows(), 0, "only on an empty search");
        d.recent_count = 0;
        type_query(&mut d, "");
        assert_eq!(d.recent_rows(), 0, "0 shows none");
    }

    #[test]
    fn thumbnails_scheduled_from_sway() {
        let wins = || vec![win(1, "a", Some("1")), win(2, "b", Some("1"))];
        let mut d = daemon(wins(), Some(1));
        let drain = |d: &mut Daemon| std::iter::from_fn(|| d.sched_mut().next_oneshot()).collect::<Vec<_>>();
        assert_eq!(drain(&mut d), [1, 2], "seeded at start");
        d.on_msg(Msg::Sway(Snapshot { wins: wins(), focused: Some(2), ..Default::default() }));
        assert_eq!(drain(&mut d), [1], "lost focus");
        d.sched_mut().focus_lost(2, Instant::now());
        d.on_msg(Msg::Sway(Snapshot { wins: vec![win(1, "a", Some("1"))], focused: Some(1), ..Default::default() }));
        assert_eq!(drain(&mut d), [] as [i64; 0], "closed: forgotten");
    }

    #[test]
    fn sway_gone_exits() {
        assert_eq!(daemon(vec![], None).on_msg(Msg::SwayGone), vec![Effect::Exit]);
    }
}
