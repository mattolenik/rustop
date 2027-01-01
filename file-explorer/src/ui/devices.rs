//! The volumes in the window: the sidebar's Devices, what a click on one and on its ⏏ does, and the free space in the
//! status row.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{self, FontId, Rect, pos2};
use rustop_common::dialog::files::{self, bytes_text, places};
use rustop_common::{MARGIN, cur};

use super::sheets::{Sheet, Unlock};
use super::{App, FAILED, SILENT, SLOW};
use crate::cmd::Cmd;
use crate::pane::Pane;
use crate::place::Place;
use crate::volumes::{self, Act, Done, Volume, unnamed};
use crate::worker::{Req, Requests};

/// One stick plugged in is reported several times: so long after the first of them it is looked what there is.
const QUIET: Duration = Duration::from_millis(300);
/// A look that UDisks2 did not answer is made again so often, each so long after the one before.
const AGAIN: usize = 3;
const LATER: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 3 });

/// An entry of the sidebar's Devices.
#[derive(Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub mounted: Option<places::Place>,
    /// As UDisks2 has it; None for `/`, and for a mount that only the kernel tells of, as a network's.
    pub volume: Option<Volume>,
}

impl Device {
    pub fn can_eject(&self) -> bool {
        self.volume.as_ref().is_some_and(|v| (v.mount.is_some() || v.ejectable) && !v.in_use_by_system)
    }
}

/// The system's own file system, `/`, first; UDisks2's volumes that the system does not run from, those plugged in before the computer's own; then the mounts it
/// does not know, each mount point once.
pub(super) fn devices(volumes: &[Volume], mounts: &[places::Place]) -> Vec<Device> {
    let known = |v: &Volume| {
        let mounted = v.mount.as_ref().map(|at| places::Place { name: v.name.clone(), path: at.clone() });
        Device { name: v.name.clone(), mounted, volume: Some(v.clone()) }
    };
    let root = Path::new("/");
    let label = volumes.iter().find(|v| v.is_root && v.name != unnamed(v.size)).map(|v| v.name.clone());
    let name = label.unwrap_or_else(|| "System".into());
    // Always mounted, and without its volume: nothing is to be done to it.
    let system = Device { name: name.clone(), mounted: Some(places::Place { name, path: root.into() }), volume: None };
    let mut others: Vec<Device> = volumes.iter().filter(|v| !v.in_use_by_system).map(known).collect();
    others.sort_by_key(|device| device.volume.as_ref().is_some_and(|v| v.system));
    let mut found: Vec<Device> = std::iter::once(system).chain(others).collect();
    for mount in mounts {
        if !found.iter().any(|device| device.mounted.as_ref().is_some_and(|at| at.path == mount.path)) {
            found.push(Device { name: mount.name.clone(), mounted: Some(mount.clone()), volume: None });
        }
    }
    found
}

/// Something is being done to a volume.
pub(super) struct Busy {
    id: String,
    drive: Option<String>,
    /// What, in words.
    doing: String,
}

/// Where a volume is to be shown once it is mounted.
#[derive(Clone)]
pub(super) struct Goal {
    /// The pane the click was for, and what that showed.
    pane: u64,
    from: Place,
    tab: bool,
}

pub(super) enum News {
    There(Vec<Volume>),
    Acted(Box<Volume>, Option<Goal>, Result<Done, String>),
}

/// Mounts, unmounts and ejects: `volumes::act`, or a test's stand-in.
type Acts = Arc<dyn Fn(&Volume, Act) -> Result<Done, String> + Send + Sync>;

pub struct Devices {
    ctx: egui::Context,
    pub(super) act: Acts,
    tell: Sender<News>,
    heard: Receiver<News>,
    pub(super) volumes: Vec<Volume>,
    /// What the sidebar shows.
    pub listed: Vec<Device>,
    /// The free and the total bytes of those that are mounted.
    spaces: HashMap<PathBuf, (u64, u64)>,
    /// The paths whose space is being asked for, and since when. On a mount that hangs one stays here, and is asked
    /// for again only after a while (`worker::Apart`).
    pub(super) asking: HashMap<PathBuf, Instant>,
    pub(super) busy: Vec<Busy>,
    /// The folder whose free space the status row asked for last, with which listing of it, and when.
    pub(super) asked: Option<(PathBuf, Instant, Instant)>,
    /// The last answer to that.
    pub(super) free: Option<(PathBuf, u64)>,
}

impl Devices {
    /// Knows no volumes and touches none until `start`.
    pub fn new(ctx: &egui::Context) -> Devices {
        let (tell, heard) = channel();
        let act: Acts = Arc::new(|_, _| Err("UDisks2 is not in use".into()));
        Devices { ctx: ctx.clone(), act, tell, heard, volumes: Vec::new(), listed: Vec::new(), spaces: HashMap::new(), asking: HashMap::new(), busy: Vec::new(), asked: None, free: None }
    }

    /// From now on they are the computer's.
    pub fn start(&mut self) {
        self.act = Arc::new(volumes::act);
        let tell = self.teller();
        let (changed, changes) = channel();
        std::thread::spawn(move || look(&changes, volumes::snapshot, tell));
        volumes::watch(move || {
            let _ = changed.send(()); // as in `teller`
        });
    }

    fn teller(&self) -> impl Fn(News) + Send + 'static {
        let (tell, ctx) = (self.tell.clone(), self.ctx.clone());
        move |news| {
            // The window is gone if nobody takes it.
            let _ = tell.send(news);
            ctx.request_repaint();
        }
    }

    pub fn space(&self, mount: &Path) -> Option<(u64, u64)> {
        self.spaces.get(mount).copied()
    }

    /// Whether something is being done to it, or to another volume of its drive: an eject is of the whole drive.
    pub fn busy(&self, volume: &Volume) -> bool {
        self.doing(volume).is_some()
    }

    fn doing(&self, volume: &Volume) -> Option<&Busy> {
        self.busy.iter().find(|busy| busy.id == volume.id || volume.drive.is_some() && busy.drive == volume.drive)
    }

    /// Asks for the space of the volume a path is on, unless that is being asked: apart, since a mount that hangs
    /// never answers.
    fn measure(&mut self, path: &Path, requests: &Requests) -> bool {
        if self.asking.get(path).is_some_and(|since| since.elapsed() < SILENT) {
            return false;
        }
        self.asking.insert(path.into(), Instant::now());
        requests.send(Req::Space(path.into()));
        true
    }

    pub(super) fn measured(&mut self, path: PathBuf, space: Option<(u64, u64)>) {
        self.asking.remove(&path);
        if self.asked.as_ref().is_some_and(|(asked, ..)| *asked == path) {
            self.free = space.map(|(free, _)| (path.clone(), free));
        }
        if self.listed.iter().filter_map(|device| device.mounted.as_ref()).any(|at| at.path == path) {
            match space {
                Some(space) => drop(self.spaces.insert(path, space)),
                None => drop(self.spaces.remove(&path)),
            }
        }
    }

    /// Has the free space of the pane's volume asked for when it shows another folder, or has read it again.
    fn follow(&mut self, pane: &Pane, requests: &Requests) {
        let Some(folder) = pane.place().base() else {
            (self.asked, self.free) = (None, None);
            return;
        };
        let same = self.asked.as_ref().is_some_and(|(path, listing, _)| path == folder && *listing == pane.asked);
        if !same && self.measure(folder, requests) {
            self.asked = Some((folder.into(), pane.asked, Instant::now()));
        }
    }

    /// What the right of the status row says: what is being done to a volume, else the free space of the pane's.
    pub fn text(&self, pane: &Pane) -> Option<String> {
        if let Some(busy) = self.busy.first() {
            return Some(busy.doing.clone());
        }
        let (path, free) = self.free.as_ref()?;
        // Until the answer for another folder is there the last one stays, or it would flicker at every step.
        let fresh = pane.place().base() == Some(path) || self.asked.as_ref().is_some_and(|(_, _, when)| when.elapsed() < SLOW);
        fresh.then(|| format!("{} free", bytes_text(*free)))
    }

    /// Does it on a thread of its own: it can wait for minutes, for a password or a slow stick.
    fn begin(&mut self, volume: Volume, act: Act, goal: Option<Goal>) {
        if self.busy(&volume) {
            return;
        }
        let doing = match act {
            Act::Eject => "Ejecting",
            Act::Unlock(_) => "Unlocking",
            _ => "Mounting",
        };
        self.busy.push(Busy { id: volume.id.clone(), drive: volume.drive.clone(), doing: format!("{doing} {}…", volume.name) });
        let (acts, tell) = (self.act.clone(), self.teller());
        std::thread::spawn(move || {
            let result = acts(&volume, act);
            tell(News::Acted(Box::new(volume), goal, result));
        });
    }
}

/// Looks what volumes there are, now and after each burst of changes. Without UDisks2 there are none: then what is
/// mounted is all there is to list. A look that fails (UDisks2 took too long to answer) leaves the volumes as they were
/// known, and is made again a few times: without them nothing could be mounted or ejected until the next change.
pub(super) fn look(changes: &Receiver<()>, snapshot: impl Fn() -> Result<Vec<Volume>, String>, tell: impl Fn(News)) {
    let mut again = AGAIN;
    loop {
        match snapshot() {
            Ok(volumes) => {
                again = AGAIN;
                tell(News::There(volumes));
            }
            Err(_) if again > 0 => {
                again -= 1;
                // (A change that comes meanwhile is looked at with this.)
                match changes.recv_timeout(LATER) {
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    _ => continue,
                }
            }
            Err(_) => again = AGAIN,
        }
        if changes.recv().is_err() {
            return;
        }
        std::thread::sleep(QUIET);
        changes.try_iter().for_each(drop);
    }
}

impl App {
    /// Takes what the threads of `Devices` found and did.
    pub(super) fn hear_devices(&mut self) {
        while let Ok(news) = self.devices.heard.try_recv() {
            match news {
                News::There(volumes) => {
                    self.devices.volumes = volumes;
                    self.ask(Req::Sidebar); // the mounts as they are since
                }
                // (Mounted, it is shown in place of the folder that was; ejected, what was shown of it is left.)
                News::Acted(volume, goal, result) => self.or_say_not_given(|app| app.acted(&volume, goal, result)),
            }
        }
    }

    /// The sidebar was read again.
    pub(super) fn sidebar_read(&mut self, listed: files::Sidebar) {
        self.sidebar.listed = listed;
        // A volume that is no longer locked is not asked for its password, also one that was unlocked and could then
        // not be mounted: why it is not shown is for the status row. (Unlocked, it is listed as what is in it, by
        // another id. No volumes at all: UDisks2 did not answer, and nothing is known.)
        let volumes = &self.devices.volumes;
        if let Some(Sheet::Unlock(sheet)) = &self.sheet
            && !volumes.is_empty()
            && !volumes.iter().any(|volume| volume.id == sheet.volume.id && volume.locked)
        {
            let failed = sheet.error().map(str::to_owned);
            self.sheet = None;
            if let Some(error) = failed {
                self.say(error);
                self.news = FAILED;
            }
        }
        // (A volume that UDisks2 does not tell of for a moment is still among the mounts.)
        let now = devices(&self.devices.volumes, &self.sidebar.listed.devices);
        let before = std::mem::replace(&mut self.devices.listed, now);
        let is_mounted = |path: &Path| self.devices.listed.iter().any(|device| device.mounted.as_ref().is_some_and(|at| at.path == path));
        let gone: Vec<_> = before.into_iter().filter_map(|device| device.mounted).filter(|was| !is_mounted(&was.path)).collect();
        self.or_say_not_given(|app| app.leave(&gone));
        let mounted: Vec<PathBuf> = self.devices.listed.iter().filter_map(|device| Some(device.mounted.as_ref()?.path.clone())).collect();
        self.devices.spaces.retain(|path, _| mounted.contains(path));
        for path in mounted {
            self.devices.measure(&path, &self.requests);
        }
        self.devices.asked = None; // and the status row's anew
    }

    /// Panes that show something under a mount that went away go Home.
    fn leave(&mut self, gone: &[places::Place]) {
        let home = Place::Folder(self.roots.home.clone());
        let focused = self.tabs.pane().id();
        let (mut left, mut here) = (None, false);
        for pane in self.tabs.panes_mut().filter(|pane| !pane.starting) {
            if let Some(mount) = pane.place().base().and_then(|folder| gone.iter().find(|mount| folder.starts_with(&mount.path))) {
                left = Some(mount.name.clone());
                here |= pane.id() == focused;
                pane.go(home.clone());
            }
        }
        let Some(name) = left else { return };
        let failure = self.failure();
        if here {
            self.arrived();
        } else {
            self.list(Pane::loading);
        }
        self.said = failure;
        self.say_after(format!("“{name}” is no longer mounted"));
    }

    /// Why something could not be done to a volume, while the status row says so.
    fn failure(&self) -> Option<(String, Instant)> {
        self.said.clone().filter(|(_, when)| self.news == FAILED && when.elapsed() < FAILED)
    }

    /// Says what came of a mount that is gone, but not in place of why an eject failed half-way.
    pub(super) fn say_after(&mut self, what: String) {
        if self.failure().is_none() {
            self.say(what);
        }
    }

    /// Where a pane goes whose folder is gone: `nearest`, what is left of the way to it, or Home if the mount it was on
    /// is gone.
    pub(super) fn instead(&self, gone: &Place, nearest: PathBuf) -> PathBuf {
        let on = |mount: &places::Place| gone.folder().is_some_and(|folder| folder.starts_with(&mount.path)) && !nearest.starts_with(&mount.path);
        if self.devices.listed.iter().filter_map(|device| device.mounted.as_ref()).any(on) { self.roots.home.clone() } else { nearest }
    }

    pub(super) fn open_volume(&mut self, id: &str, tab: bool) {
        let Some(volume) = self.devices.volumes.iter().find(|volume| volume.id == id).cloned() else { return };
        if let Some(busy) = self.devices.doing(&volume) {
            return self.say(format!("“{}” can't be opened now: {}", volume.name, busy.doing));
        }
        let pane = self.tabs.pane();
        let goal = Goal { pane: pane.id(), from: pane.place().clone(), tab };
        if volume.locked {
            // Its password is asked for first: `unlock` goes on from there.
            return self.open(Sheet::Unlock(Unlock::new(volume, goal)));
        }
        self.devices.begin(volume, Act::Mount, Some(goal));
    }

    /// Sends the password of the sheet, which stays until UDisks2 has answered: unlocked, the volume is mounted and
    /// shown as one that was clicked.
    pub(super) fn unlock(&mut self, sheet: &mut Unlock) {
        if let Some(password) = sheet.sent() {
            self.devices.begin(sheet.volume.clone(), Act::Unlock(password), Some(sheet.goal.clone()));
        }
    }

    pub(super) fn eject(&mut self, id: &str) {
        if let Some(volume) = self.devices.volumes.iter().find(|volume| volume.id == id).cloned() {
            self.devices.begin(volume, Act::Eject, None);
        }
    }

    fn acted(&mut self, volume: &Volume, goal: Option<Goal>, result: Result<Done, String>) {
        self.devices.busy.retain(|busy| busy.id != volume.id);
        // The sheet that asked for its password goes, or says why it stays: not the status row under it.
        if let Some(Sheet::Unlock(sheet)) = &mut self.sheet
            && sheet.volume.id == volume.id
        {
            match result {
                Err(error) => return sheet.failed(error),
                Ok(_) => self.sheet = None,
            }
        }
        let name = &volume.name;
        match result {
            Err(error) => {
                self.say(error);
                self.news = FAILED;
            }
            Ok(Done::Mounted(at)) => {
                let pane = self.tabs.pane();
                match goal {
                    Some(Goal { tab: true, .. }) => self.run(Cmd::OpenTab(Place::Folder(at))),
                    Some(goal) if goal.pane == pane.id() && goal.from == *pane.place() => self.go(Place::Folder(at)),
                    // Whoever clicked is somewhere else by now, and stays there.
                    _ => self.say(format!("“{name}” is mounted")),
                }
            }
            Ok(Done::Unlocked) => self.say(format!("“{name}” is unlocked, with nothing in it to mount")),
            Ok(done) => {
                // Now, and not when the mounts are read again: that would be said in place of this.
                let whole = done == Done::Ejected && volume.drive.is_some();
                // As it was: by now it can be known to be unmounted.
                let others = self.devices.volumes.iter().filter(|other| whole && other.drive == volume.drive);
                let gone: Vec<_> = std::iter::once(volume).chain(others).filter_map(|other| Some(places::Place { name: other.name.clone(), path: other.mount.clone()? })).collect();
                self.leave(&gone);
                self.say(if done == Done::Ejected { format!("“{name}” is safe to remove") } else { format!("“{name}” is unmounted") });
            }
        }
    }

    /// Writes the free space at the right of the status row; the answer is what is left of the row.
    pub(super) fn space_left(&mut self, ui: &egui::Ui, row: Rect) -> Rect {
        self.devices.follow(self.tabs.pane(), &self.requests);
        let Some(text) = self.devices.text(self.tabs.pane()) else { return row };
        let ink = cur().subtle;
        let mut job = LayoutJob::simple_singleline(text, FontId::proportional(12.0), ink);
        job.wrap = TextWrapping::truncate_at_width(row.width() / 2.0);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let at = pos2(row.right() - MARGIN - galley.size().x, row.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, ink);
        row.with_max_x(at.x)
    }
}
