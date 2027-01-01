//! Properties: what is known of the things it was opened for, and who may do what with them.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Key, Label, RichText, ScrollArea, UiBuilder, Vec2, vec2};
use rustop_common::cur;
use crate::names::items as items_text;
use rustop_common::dialog::files::{bytes_text, date_text, unix_seconds};
use rustop_common::dialog::frame::Icon;
use rustop_common::dialog::progress;

use super::super::App;
use super::super::marks::{self, Mark};
use super::super::menu::{self, MenuItem};
use super::super::open::{self, OpensWith};
use super::super::quicklook::sum_lines;
use super::super::textures::Icons;
use super::Sheet;
use crate::cmd::Cmd;
use crate::entry::{self, Entry, Kind};
use crate::look::Sum;
use crate::names::one_line;
use crate::ops::Op;
use crate::place::Place;
use crate::properties::{Boxes, Facts, Found, Reader, Volume, clicked_bits, shared};
use crate::trash;

const ICON: f32 = 48.0;
/// The names of the lines, before what they say.
const NAMES: f32 = 96.0;
/// What the sheet has over and under what scrolls, with the space around it.
const REST: f32 = 110.0;
/// How far an arrow scrolls.
const STEP: f32 = 48.0;
/// The line of the application that files of the type open with.
const OPENS: &str = "Opens with";

pub struct Properties {
    /// How many it was opened for, which is what Apply changes and no others.
    count: usize,
    /// Something of it is in the Trash, where nothing is changed.
    trashed: bool,
    reader: Reader,
    /// As listed, until they are read anew (`read`).
    facts: Facts,
    pub(in super::super) read: bool,
    sum: Option<Sum>,
    clicked: Boxes,
    all: All,
    /// What they open with, if they are of one type and that is known; and what Change… picked for it.
    pub(in super::super) opens: Option<OpensWith>,
    picked: Option<String>,
    /// Why the application that was picked last is not the default.
    pub(in super::super) unset: Option<String>,
}

/// What all of them come to, worked out when they are read and not in every frame: they can be very many.
struct All {
    /// The folder they are in, or were in.
    place: Option<String>,
    /// How many are links.
    links: usize,
    permissions: Option<Permissions>,
    /// Why the permissions are only to be looked at, if they are.
    fixed: Option<String>,
}

/// What they have in common; None: some have it and some not.
struct Permissions {
    boxes: Boxes,
    owner: Option<u32>,
    group: Option<u32>,
}

/// Those that have permissions: a link has none of its own.
fn having(facts: &Facts) -> impl Iterator<Item = &Entry> {
    facts.entries.iter().filter(|e| e.link.is_none())
}

/// The folder it is in; in the Trash, the one it was in.
fn place(e: &Entry) -> Option<&Path> {
    e.origin.as_ref().unwrap_or(&e.path).parent()
}

impl All {
    fn of(facts: &Facts, trashed: bool) -> All {
        let own = trash::own_uid();
        let foreign = having(facts).filter(|e| e.uid != own).count();
        // (mode, owner, group) of each, or of what one link leads to.
        let mut whose: Vec<(u32, u32, u32)> = having(facts).map(|e| (e.mode, e.uid, e.gid)).collect();
        let links = facts.entries.len() - whose.len();
        let fixed = match whose.len() {
            _ if trashed => Some("What is in the Trash can't be changed: restore it first.".into()),
            0 if facts.target.is_some() => Some("A link has no permissions of its own: these are of what it leads to.".into()),
            _ if foreign == 0 => None,
            1 => Some("Only its owner can change them.".into()),
            all => Some(format!("Only the owner can change them, and {foreign} of the {all} are not yours.")),
        };
        if whose.is_empty() {
            whose.extend(facts.target);
        }
        let permissions = whose.first().map(|&(_, uid, gid)| Permissions {
            boxes: std::array::from_fn(|nth| shared(whose.iter().map(|w| w.0), nth)),
            owner: whose.iter().all(|w| w.1 == uid).then_some(uid),
            group: whose.iter().all(|w| w.2 == gid).then_some(gid),
        });
        let first = facts.entries.first().and_then(place);
        let one = facts.entries.iter().all(|e| place(e) == first);
        let place = if one { first.map(|folder| one_line(folder.as_os_str())) } else { Some("Several folders".into()) };
        All { place, links, permissions, fixed }
    }
}

impl Properties {
    fn new(listed: Vec<Entry>, trashed: bool, ctx: &egui::Context) -> Properties {
        let ctx = ctx.clone();
        let reader = Reader::new(listed.clone(), move || ctx.request_repaint());
        let count = listed.len();
        let facts = Facts::listed(listed);
        let all = All::of(&facts, trashed);
        Properties { count, trashed, reader, facts, read: false, sum: None, clicked: Boxes::default(), all, opens: None, picked: None, unset: None }
    }

    fn hear(&mut self) {
        for found in self.reader.found.try_iter() {
            match found {
                Found::Facts(facts) => {
                    (self.facts, self.read) = (*facts, true);
                    self.all = All::of(&self.facts, self.trashed);
                }
                Found::Sum(sum) => self.sum = Some(sum),
            }
        }
    }

    /// Something was clicked that the files do not all have so.
    fn changed(&self) -> bool {
        self.clicked.iter().any(Option::is_some)
    }

    /// The bits that were clicked, for each file: what else it has then is not touched.
    fn changes(&self) -> Vec<(PathBuf, u32, u32)> {
        if !self.read || !self.changed() || self.all.fixed.is_some() {
            return Vec::new();
        }
        let (mask, bits) = clicked_bits(&self.clicked);
        having(&self.facts).map(|e| (e.path.clone(), mask, bits)).collect()
    }

    /// The lines: what each is called, and what it says.
    pub(in super::super) fn lines(&self) -> Vec<(&'static str, String)> {
        let sum = |none: &Sum| sum_lines(self.sum.as_ref().unwrap_or(none)).join(" · ");
        let Facts { entries, mime, .. } = &self.facts;
        let place_name = if entries.first().is_some_and(|e| e.origin.is_some()) { "Was in" } else { "Location" };
        let mut lines = Vec::new();
        let mut line = |name, text: Option<String>| lines.extend(text.map(|text| (name, text)));
        let opens = self.opens.as_ref().map(|with| if with.default { with.apps[0].name.clone() } else { "No application chosen".into() });
        if self.count > 1 {
            line(place_name, self.all.place.clone());
            line("Size", Some(sum(&Sum::default())));
            line(OPENS, opens);
            return lines;
        }
        let [e] = &entries[..] else { return lines };
        let date = |at: Option<SystemTime>| at.map(|at| full_date(unix_seconds(at)));
        line("Type", (!e.broken && e.kind != Kind::Special).then(|| mime.clone()));
        line(place_name, self.all.place.clone());
        line("Deleted", date(e.deleted));
        line("Points to", e.link.as_ref().map(|to| one_line(to.as_os_str())));
        // A link's own is that of the path in it.
        line("Size", match e.kind {
            _ if e.link.is_some() => None,
            Kind::Folder => Some(sum(&Sum::default())),
            Kind::File => Some(bytes_text(e.size)),
            Kind::Special => None,
        });
        line("Created", date(e.created));
        line("Modified", date(e.modified));
        line("Accessed", date(e.accessed));
        line(OPENS, opens);
        lines
    }

    /// The type and the application that Change… picked for it, once.
    pub(super) fn picked(&mut self) -> Option<(String, String)> {
        Some((self.opens.as_ref()?.mime.clone(), self.picked.take()?))
    }
}

/// Some(true): `changes` are to be made; Some(false): it is closed. Nothing is an answer until the sheet is `ready`.
pub fn show(ui: &mut egui::Ui, of: &mut Properties, icons: &mut Icons, ready: bool) -> Option<bool> {
    of.hear();
    let t = cur();
    let most = (ui.ctx().content_rect().height() - REST).max(60.0);
    // While Change…'s menu is open the keys are its own: the arrows go through it, and Escape closes it and no more.
    let menu = egui::Popup::is_any_open(ui.ctx());
    menu::beside_handle(ui);
    let scrolled = ScrollArea::vertical().max_height(most).auto_shrink([false, true]).show(ui, |ui| {
        // The arrows scroll it, unless Tab has reached a box.
        if !menu && ui.memory(|m| m.focused().is_none()) {
            for (key, by) in [(Key::ArrowUp, STEP), (Key::ArrowDown, -STEP)] {
                if super::pressed(ui, key) {
                    ui.scroll_with_delta(vec2(0.0, by));
                }
            }
        }
        head(ui, of, icons);
        for (name, text) in of.lines() {
            line(ui, name, |ui| {
                if name == OPENS {
                    opens(ui, of, &text, ready);
                    if let Some(why) = &of.unset {
                        super::note(ui, why, t.error);
                    }
                } else if name == "Location" || name == "Was in" {
                    // A path goes on in the next line after a folder's name, not in the middle of one.
                    let fits = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), egui::TextStyle::Body.resolve(ui.style()), t.text).size().x <= ui.available_width();
                    ui.add(Label::new(RichText::new(at_slashes(&text, fits)).color(t.text)).wrap());
                } else {
                    ui.add(Label::new(RichText::new(text).color(t.text)).wrap());
                }
            });
        }
        if let Some(volume) = &of.facts.volume {
            capacity(ui, volume);
        }
        if let Some(error) = &of.facts.error {
            let what = if of.count == 1 { "It".into() } else { items_text(of.facts.lost as u64) };
            super::note(ui, &format!("{what} can't be read: {error}"), t.error);
        }
        permissions(ui, of, ready);
    });
    menu::more(ui, &scrolled);
    let changed = of.changed();
    let ready = ready && !menu;
    let pressed = match of.all.fixed.is_some() || of.all.permissions.is_none() {
        true => super::buttons(ui, &["Close"], 0, ready),
        // Enter closes it while there is nothing to apply.
        false => super::buttons_if(ui, &["Close", "Apply"], &[true, changed], usize::from(changed), ready),
    };
    pressed.map(|pressed| pressed == 1)
}

/// A date with its year and its time, whenever it was: `Dec 27 2024 14:02`.
fn full_date(time: i64) -> String {
    // (`date_text` has the year of what is long ago, and the time of what is not.)
    let (day, recent) = (date_text(time, time.saturating_add(800 * 24 * 3600)), date_text(time, time));
    format!("{day} {}", recent.rsplit(' ').next().unwrap_or_default())
}

/// A path with a new line before a folder's name wherever the line so far and that name would not `fit` together.
fn at_slashes(path: &str, fits: impl Fn(&str) -> bool) -> String {
    let mut lines = vec![String::new()];
    for (n, name) in path.split('/').enumerate() {
        let part = if n == 0 { name.to_owned() } else { format!("/{name}") };
        let last = lines.len() - 1;
        if lines[last].is_empty() || fits(&format!("{}{part}", lines[last])) { lines[last].push_str(&part) } else { lines.push(part) }
    }
    lines.join("\n")
}

/// What it is, large.
fn head(ui: &mut egui::Ui, of: &Properties, icons: &mut Icons) {
    let t = cur();
    match &of.facts.entries[..] {
        [e] if of.count == 1 => drop(ui.horizontal_top(|ui| {
            let (square, _) = ui.allocate_exact_size(Vec2::splat(ICON), egui::Sense::hover());
            icons.entry(ui, e, square, if e.kind == Kind::Folder { t.accent } else { t.subtle });
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add(Label::new(RichText::new(one_line(&e.name)).size(15.0).color(t.strong)).wrap());
                ui.add(Label::new(RichText::new(&of.facts.kind).color(t.subtle)).wrap());
            });
        })),
        _ if of.count == 1 => super::head(ui, Some(Icon::Error), "Properties"),
        _ => super::head(ui, None, &items_text(of.count as u64)),
    }
    ui.add_space(6.0);
}

fn line(ui: &mut egui::Ui, name: &str, what: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(NAMES, 0.0), |ui| {
            ui.set_width(NAMES);
            ui.colored_label(cur().dim, name);
        });
        ui.vertical(what);
    });
}

/// The application's icon and name, and Change…, whose menu has the type's applications: the one picked is its default
/// from then on.
fn opens(ui: &mut egui::Ui, of: &mut Properties, name: &str, ready: bool) {
    let Some(with) = &of.opens else { return };
    ui.horizontal(|ui| {
        if let Some(icon) = with.apps.first().filter(|_| with.default).and_then(|app| app.icon.as_ref()) {
            ui.image(egui::load::SizedTexture::new(icon.id(), Vec2::splat(open::ICON)));
        }
        ui.label(RichText::new(name).color(cur().text));
        // As the applications of Open with ▸ are drawn; here the command only says which one was picked.
        let items: Vec<MenuItem> = with.apps.iter().map(|app| MenuItem::App { name: app.name.clone(), icon: app.icon.as_ref().map(|icon| icon.id()), cmd: Cmd::OpenWith(app.id.clone()) }).collect();
        let mut picked = Vec::new();
        ui.menu_button("Change…", |ui| menu::scrolled(ui, |ui| menu::show(ui, &items, &mut picked)));
        if let (Some(Cmd::OpenWith(app)), true) = (picked.pop(), ready) {
            (of.picked, of.unset) = (Some(app), None);
        }
    });
}

/// Of what is mounted there: its file system, and how full it is.
fn capacity(ui: &mut egui::Ui, volume: &Volume) {
    if let Some(system) = &volume.system {
        line(ui, "File system", |ui| drop(ui.label(system)));
    }
    if let Some((free, total)) = volume.space {
        line(ui, "Capacity", |ui| {
            ui.add_space(6.0);
            progress::bar(ui, Some(total.saturating_sub(free) as f32 / total as f32));
            ui.label(format!("{} free of {}", bytes_text(free), bytes_text(total)));
        });
    }
}

/// The owner, the group and the nine boxes.
fn permissions(ui: &mut egui::Ui, of: &mut Properties, ready: bool) {
    let t = cur();
    let All { links, permissions, fixed, .. } = &of.all;
    let links = *links;
    ui.add_space(8.0);
    let Some(Permissions { boxes, owner, group }) = permissions else {
        if links > 0 {
            super::note(ui, if links == 1 { "A link has no permissions of its own, and this one leads nowhere." } else { "Links have no permissions of their own." }, t.subtle);
        }
        return;
    };
    ui.label(RichText::new("Permissions").color(t.strong));
    // Who is asked for by name only once the names are read, which is with the facts.
    let named = |id: Option<u32>, name: fn(u32) -> String| if of.read { id.map_or("several".into(), name) } else { String::new() };
    let rows = [("Owner", named(*owner, entry::owner)), ("Group", named(*group, entry::group)), ("Others", String::new())];
    // Of its own, so that a line that comes over it does not take the keyboard from its box.
    let id = ui.scope_id().with("permissions");
    ui.scope_builder(UiBuilder::new().scope_id(id), |ui| {
        egui::Grid::new("boxes").spacing(vec2(ui.spacing().item_spacing.x, 4.0)).show(ui, |ui| {
            for (row, (who, name)) in rows.into_iter().enumerate() {
                for (text, ink) in [(who, t.dim), (name.as_str(), t.text)] {
                    ui.scope(|ui| {
                        ui.set_width(NAMES);
                        ui.add(Label::new(RichText::new(text).color(ink)).truncate());
                    });
                }
                for (column, what) in ["Read", "Write", "Execute"].into_iter().enumerate() {
                    let nth = row * 3 + column;
                    let was = boxes[nth];
                    let now = of.clicked[nth].or(was);
                    let mut on = now.unwrap_or(false);
                    let mark = now.map_or(Mark::Some, Mark::from);
                    let response = ui.add_enabled_ui(fixed.is_none(), |ui| marks::labelled(ui, mark, false, what)).inner;
                    on ^= response.clicked();
                    // The three rows' boxes are not all called the same to a screen reader.
                    let label = format!("{who}: {what}");
                    response.widget_info(|| match now {
                        Some(on) => egui::WidgetInfo::selected(egui::Role::CheckBox, response.enabled(), on, &label),
                        None => egui::WidgetInfo::labeled(egui::Role::CheckBox, response.enabled(), &label),
                    });
                    menu::into_view(ui, &response);
                    if response.clicked() && ready && of.read {
                        // Back at what they all have, or once round (mixed, set, cleared, mixed): left as each has it.
                        let back = was == Some(on) || (now == Some(false) && was.is_none());
                        of.clicked[nth] = (!back).then_some(on);
                    }
                }
                ui.end_row();
            }
        });
    });
    if let Some(why) = fixed {
        super::note(ui, why, t.subtle);
    } else if links > 0 {
        super::note(ui, &if links == 1 { "A link has no permissions of its own: 1 is left out.".into() } else { format!("Links have no permissions of their own: {links} are left out.") }, t.subtle);
    }
}

impl App {
    /// The sheet of what is selected, or of the folder shown.
    pub(in super::super) fn properties(&mut self) {
        let pane = self.tabs.pane();
        let mut listed: Vec<Entry> = pane.selected().into_iter().map(|i| pane.entries()[i].clone()).collect();
        if let (true, Place::Folder(folder)) = (listed.is_empty(), pane.place()) {
            listed.push(Entry::bare(Path::to_owned(folder), Kind::Folder));
        }
        if !listed.is_empty() {
            self.properties_of(listed);
        }
    }

    pub(in super::super) fn properties_of(&mut self, things: Vec<Entry>) {
        let trashed = |e: &Entry| e.path.parent().is_some_and(|folder| self.is_trashed(&Place::Folder(folder.into())));
        let trashed = self.in_trash() || things.iter().any(trashed);
        // (Not of what is in the Trash, where nothing is opened or changed.)
        let files: Vec<PathBuf> = things.iter().filter(|_| !trashed).map(|e| e.path.clone()).collect();
        let sheet = Properties::new(things, trashed, &self.ctx);
        self.open(Sheet::Properties(sheet));
        if !files.is_empty() {
            self.look_up_opens_with(files);
        }
    }

    /// Apply was pressed.
    pub(super) fn apply(&mut self, of: &Properties) {
        let changes = of.changes();
        if !changes.is_empty() {
            self.start(Op::Chmod(changes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_has_its_year_and_its_time() {
        // Local noon of 2024-12-27, and of yesterday.
        // SAFETY: all zeros is a `tm`; `mktime` reads and fixes up the one it is given.
        let noon = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_isdst) = (124, 11, 27, 14, 2, -1);
            libc::mktime(&mut tm)
        };
        assert_eq!(full_date(noon), "Dec 27 2024 14:02");
        let yesterday = full_date(unix_seconds(SystemTime::now()) - 24 * 3600);
        assert_eq!(yesterday.split(' ').count(), 4, "{yesterday}");
    }

    #[test]
    fn a_path_is_broken_at_its_slashes() {
        let broken = |path: &str, most: usize| at_slashes(path, |text| text.chars().count() <= most);
        assert_eq!(broken("/run/user/1000/file-explorer-test/home/Documents", 30), "/run/user/1000\n/file-explorer-test/home\n/Documents");
        assert_eq!(broken("/home/me", 30), "/home/me");
        assert_eq!(broken("/a/a name that is longer than a line/b", 10), "/a\n/a name that is longer than a line\n/b", "a long name has a line of its own");
        assert_eq!((broken("/", 3), broken("", 3), broken("relative/path", 9)), ("/".into(), String::new(), "relative\n/path".into()));
    }
}
