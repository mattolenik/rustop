//! Properties: what is known of the things it was opened for, and who may do what with them.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui::{self, Checkbox, Key, Label, RichText, ScrollArea, UiBuilder, Vec2, vec2};
use rustop_common::cur;
use rustop_common::dialog::files::{bytes_text, date_text, items_text, unix_seconds};
use rustop_common::dialog::frame::Icon;
use rustop_common::dialog::progress;

use super::super::App;
use super::super::quicklook::sum_lines;
use super::super::textures::Icons;
use super::Sheet;
use crate::entry::{self, Entry, Kind};
use crate::look::Sum;
use crate::names::one_line;
use crate::ops::Op;
use crate::place::Place;
use crate::properties::{Boxes, Facts, Found, Reader, Volume, shared, with_boxes};
use crate::trash;

const ICON: f32 = 48.0;
/// The names of the lines, before what they say.
const NAMES: f32 = 96.0;
/// What the sheet has over and under what scrolls, with the space around it.
const REST: f32 = 110.0;
/// How far an arrow scrolls.
const STEP: f32 = 48.0;

pub struct Properties {
    /// How many it was opened for, which is what Apply changes and no others.
    count: usize,
    /// Something of it is in the Trash, where nothing is changed.
    trashed: bool,
    reader: Reader,
    /// As listed, until they are read anew (`read`).
    facts: Facts,
    read: bool,
    sum: Option<Sum>,
    clicked: Boxes,
}

impl Properties {
    fn new(listed: Vec<Entry>, trashed: bool, ctx: &egui::Context) -> Properties {
        let ctx = ctx.clone();
        let reader = Reader::new(listed.clone(), move || ctx.request_repaint());
        Properties { count: listed.len(), trashed, reader, facts: Facts::listed(listed), read: false, sum: None, clicked: Boxes::default() }
    }

    fn hear(&mut self) {
        for found in self.reader.found.try_iter() {
            match found {
                Found::Facts(facts) => (self.facts, self.read) = (*facts, true),
                Found::Sum(sum) => self.sum = Some(sum),
            }
        }
    }

    /// Those that have permissions: a link has none of its own.
    fn having(&self) -> impl Iterator<Item = &Entry> {
        self.facts.entries.iter().filter(|e| e.link.is_none())
    }

    /// Why the permissions are only to be looked at, if they are.
    fn fixed(&self) -> Option<String> {
        let own = trash::own_uid();
        let foreign = self.having().filter(|e| e.uid != own).count();
        match self.having().count() {
            _ if self.trashed => Some("What is in the Trash can't be changed: restore it first.".into()),
            0 if self.facts.target.is_some() => Some("A link has no permissions of its own: these are of what it leads to.".into()),
            _ if foreign == 0 => None,
            1 => Some("Only its owner can change them.".into()),
            all => Some(format!("Only the owner can change them, and {foreign} of the {all} are not yours.")),
        }
    }

    /// Each file that gets another mode by what was clicked, with that.
    // shortcut: from the mode it had when the sheet read it, so a change by another program since is overwritten; have `Op::Chmod` take the clicked bits if that is met.
    pub(in super::super) fn changes(&self) -> Vec<(PathBuf, u32)> {
        if !self.read || self.fixed().is_some() {
            return Vec::new();
        }
        let changed = self.having().map(|e| (e, with_boxes(e.mode, &self.clicked))).filter(|(e, mode)| e.mode & 0o7777 != *mode);
        changed.map(|(e, mode)| (e.path.clone(), mode)).collect()
    }

    /// The lines: what each is called, and what it says.
    pub(in super::super) fn lines(&self) -> Vec<(&'static str, String)> {
        let sum = |none: &Sum| sum_lines(self.sum.as_ref().unwrap_or(none)).join(" · ");
        let Facts { entries, mime, .. } = &self.facts;
        // The folder it is in; in the Trash, the one it was in.
        fn place(e: &Entry) -> Option<&Path> {
            e.origin.as_ref().unwrap_or(&e.path).parent()
        }
        let shown = |place: &Path| one_line(place.as_os_str());
        let place_name = if entries.iter().any(|e| e.origin.is_some()) { "Was in" } else { "Location" };
        let mut lines = Vec::new();
        let mut line = |name, text: Option<String>| lines.extend(text.map(|text| (name, text)));
        if self.count > 1 {
            let first = entries.first().and_then(place);
            let one = entries.iter().all(|e| place(e) == first);
            line(place_name, if one { first.map(shown) } else { Some("Several folders".into()) });
            line("Size", Some(sum(&Sum::default())));
            return lines;
        }
        let [e] = &entries[..] else { return lines };
        let now = unix_seconds(SystemTime::now());
        let date = |at: Option<SystemTime>| at.map(|at| date_text(unix_seconds(at), now));
        line("Type", (!e.broken && e.kind != Kind::Special).then(|| mime.clone()));
        line(place_name, place(e).map(shown));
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
        // shortcut: no line "Opens with" with its Change…, which needs the choosing of applications (Task 13); it goes here once that is merged.
        lines
    }
}

/// Some(true): `changes` are to be made; Some(false): it is closed. Nothing is an answer until the sheet is `ready`.
pub fn show(ui: &mut egui::Ui, of: &mut Properties, icons: &mut Icons, ready: bool) -> Option<bool> {
    of.hear();
    let t = cur();
    let most = (ui.ctx().content_rect().height() - REST).max(60.0);
    ScrollArea::vertical().max_height(most).auto_shrink([false, true]).show(ui, |ui| {
        // The arrows scroll it, unless Tab has reached a box.
        if ui.memory(|m| m.focused().is_none()) {
            for (key, by) in [(Key::ArrowUp, STEP), (Key::ArrowDown, -STEP)] {
                if super::pressed(ui, key) {
                    ui.scroll_with_delta(vec2(0.0, by));
                }
            }
        }
        head(ui, of, icons);
        for (name, text) in of.lines() {
            line(ui, name, |ui| {
                ui.add(Label::new(RichText::new(text).color(t.text)).wrap());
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
    let changed = !of.changes().is_empty();
    let pressed = match of.fixed().is_some() || of.having().next().is_none() {
        true => super::buttons(ui, &["Close"], 0, ready),
        // Enter closes it while there is nothing to apply.
        false => super::buttons_if(ui, &["Close", "Apply"], &[true, changed], usize::from(changed), ready),
    };
    pressed.map(|pressed| pressed == 1)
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
        _ if of.count == 1 => super::head(ui, Icon::Error, "Properties"),
        _ => super::head(ui, Icon::Info, &items_text(of.count as u64)),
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
    // What they are of: (mode, owner, group) of each, or of what one link leads to.
    let mut whose: Vec<(u32, u32, u32)> = of.having().map(|e| (e.mode, e.uid, e.gid)).collect();
    let links = of.facts.entries.len() - whose.len();
    if whose.is_empty() {
        whose.extend(of.facts.target);
    }
    ui.add_space(8.0);
    let Some(&(_, uid, gid)) = whose.first() else {
        if links > 0 {
            super::note(ui, if links == 1 { "A link has no permissions of its own, and this one leads nowhere." } else { "Links have no permissions of their own." }, t.subtle);
        }
        return;
    };
    ui.label(RichText::new("Permissions").color(t.strong));
    let fixed = of.fixed();
    let several = || "several".to_owned();
    // Who is asked for by name only once the names are read, which is with the facts.
    let named = |all_one: bool, name: fn(u32) -> String, id: u32| if !of.read { String::new() } else if all_one { name(id) } else { several() };
    let rows = [("Owner", named(whose.iter().all(|w| w.1 == uid), entry::owner, uid)), ("Group", named(whose.iter().all(|w| w.2 == gid), entry::group, gid)), ("Others", String::new())];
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
                    let was = shared(whose.iter().map(|w| w.0), nth);
                    let now = of.clicked[nth].or(was);
                    let mut on = now.unwrap_or(false);
                    let response = ui.add_enabled(fixed.is_none(), Checkbox::new(&mut on, what).indeterminate(now.is_none()));
                    // The three rows' boxes are not all called the same to a screen reader.
                    let label = format!("{who}: {what}");
                    response.widget_info(|| match now {
                        Some(on) => egui::WidgetInfo::selected(egui::Role::CheckBox, response.enabled(), on, &label),
                        None => egui::WidgetInfo::labeled(egui::Role::CheckBox, response.enabled(), &label),
                    });
                    if response.gained_focus() {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() && ready && of.read {
                        // Mixed, set, cleared, and mixed again: left as each has it.
                        of.clicked[nth] = if now == Some(false) && was.is_none() { None } else { Some(on) };
                    }
                }
                ui.end_row();
            }
        });
    });
    if let Some(why) = fixed {
        super::note(ui, &why, t.subtle);
    } else if links > 0 {
        super::note(ui, &format!("Without {links} of them: a link has no permissions of its own."), t.subtle);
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
            let sheet = Properties::new(listed, self.in_trash(), &self.ctx);
            self.open(Sheet::Properties(sheet));
        }
    }

    /// Apply was pressed.
    pub(super) fn apply(&mut self, of: &Properties) {
        let modes = of.changes();
        if !modes.is_empty() {
            self.start(Op::Chmod(modes));
        }
    }
}
