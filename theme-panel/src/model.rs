//! The picker's list, the two picks and the mode. No I/O.

use eframe::egui::Color32;
use rustop_common::{Palette, Scheme, Theme};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Both,
    LightOnly,
    DarkOnly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Check {
    None,
    Half,
    Full,
}

/// What was clicked or keyed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Row,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Light,
    Dark,
    Auto,
}

impl Mode {
    /// In the switch's order.
    pub const ALL: [Mode; 3] = [Mode::Light, Mode::Dark, Mode::Auto];

    /// As themed spells it.
    pub fn word(self) -> &'static str {
        match self {
            Mode::Light => "light",
            Mode::Dark => "dark",
            Mode::Auto => "auto",
        }
    }

    pub fn parse(word: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.word() == word)
    }
}

/// Everything one `choose` says.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub light: String,
    pub dark: String,
    pub mode: Mode,
}

pub struct Row {
    pub name: String,
    pub kind: Kind,
    pub light: Option<String>,
    pub dark: Option<String>,
    /// The background, then the eight hues, as the apps draw them.
    pub light_strip: Option<[Color32; 9]>,
    pub dark_strip: Option<[Color32; 9]>,
}

fn strip(s: &Scheme) -> [Color32; 9] {
    let p = Palette::from_scheme(s);
    [
        p.bg, p.red, p.orange, p.yellow, p.green, p.cyan, p.blue, p.purple, p.brown,
    ]
}

impl Row {
    fn new(t: Theme) -> Row {
        Row {
            name: t.name,
            kind: match (&t.light, &t.dark) {
                (Some(_), Some(_)) => Kind::Both,
                (Some(_), None) => Kind::LightOnly,
                (None, _) => Kind::DarkOnly,
            },
            light_strip: t.light.as_ref().map(strip),
            dark_strip: t.dark.as_ref().map(strip),
            light: t.light.map(|s| s.id),
            dark: t.dark.map(|s| s.id),
        }
    }
}

pub struct Model {
    pub rows: Vec<Row>,
    /// The highlighted row.
    pub sel: usize,
    /// The picks and the mode; `None` while themed's are not known, and then nothing can change.
    now: Option<Want>,
    /// The first ones known, for Escape.
    found: Option<Want>,
    /// Escape is final: nothing changes or sends after it.
    escaped: bool,
    /// Whether other apps follow, and what of that cannot run; `None` while themed has not
    /// shown that it knows the switch.
    apps: Option<(bool, Vec<String>)>,
}

impl Model {
    /// `themes` sorted by name and not empty; `now` is `None` until themed has answered.
    pub fn new(themes: Vec<Theme>, now: impl Into<Option<Want>>) -> Model {
        let mut rows: Vec<Row> = themes.into_iter().map(Row::new).collect();
        rows.sort_by_key(|r| r.kind as u8);
        let now = now.into();
        Model {
            rows,
            sel: 0,
            found: now.clone(),
            now,
            escaped: false,
            apps: None,
        }
    }

    /// The groups that have rows, in display order.
    pub fn groups(&self) -> Vec<(&'static str, Range<usize>)> {
        let mut start = 0;
        self.rows
            .chunk_by(|a, b| a.kind == b.kind)
            .map(|rows| {
                let label = match rows[0].kind {
                    Kind::Both => "Themes",
                    Kind::LightOnly => "Light",
                    Kind::DarkOnly => "Dark",
                };
                let range = start..start + rows.len();
                start = range.end;
                (label, range)
            })
            .collect()
    }

    pub fn mode(&self) -> Option<Mode> {
        self.now.as_ref().map(|now| now.mode)
    }

    pub fn apps(&self) -> Option<(bool, &[String])> {
        self.apps.as_ref().map(|(on, notes)| (*on, &notes[..]))
    }

    pub fn show_apps(&mut self, apps: Option<bool>, notes: Vec<String>) {
        self.apps = apps.map(|on| (on, notes));
    }

    /// What to ask for to flip the other-apps switch; what is shown waits for the answer.
    pub fn toggle_apps(&self) -> Option<bool> {
        self.apps().filter(|_| !self.escaped).map(|(on, _)| !on)
    }

    pub fn check(&self, row: usize) -> Check {
        let picks = (self.picked(row, Part::Light), self.picked(row, Part::Dark));
        match picks {
            (false, false) => Check::None,
            (true, false) | (false, true) if self.rows[row].kind == Kind::Both => Check::Half,
            _ => Check::Full,
        }
    }

    /// Whether that scheme of the row is a current pick; for [`Part::Row`], whether either is.
    pub fn picked(&self, row: usize, part: Part) -> bool {
        let (Some(now), row) = (&self.now, &self.rows[row]) else {
            return false;
        };
        let light = row.light.as_ref() == Some(&now.light);
        let dark = row.dark.as_ref() == Some(&now.dark);
        match part {
            Part::Row => light || dark,
            Part::Light => light,
            Part::Dark => dark,
        }
    }

    /// Moves the highlight, stopping at the ends.
    pub fn step(&mut self, delta: isize) {
        let last = self.rows.len() - 1;
        self.sel = self.sel.saturating_add_signed(delta).min(last);
    }

    /// Highlights the row that has the scheme `id`, if there is one.
    pub fn aim(&mut self, id: &str) {
        let has = |r: &Row| [&r.light, &r.dark].contains(&&Some(id.to_owned()));
        if let Some(i) = self.rows.iter().position(has) {
            self.sel = i;
        }
    }

    /// Picks the row's schemes, or the one that `part` names; returns what to send, also when
    /// that is already picked, so that an edited scheme can be applied again.
    pub fn apply(&mut self, row: usize, part: Part) -> Option<Want> {
        if self.escaped {
            return None;
        }
        let now = self.now.as_mut()?;
        let r = &self.rows[row];
        let light = r.light.as_ref().filter(|_| part != Part::Dark);
        let dark = r.dark.as_ref().filter(|_| part != Part::Light);
        light.or(dark)?;
        if let Some(id) = light {
            now.light.clone_from(id);
        }
        if let Some(id) = dark {
            now.dark.clone_from(id);
        }
        Some(now.clone())
    }

    /// Moves the switch, stopping at the ends; returns what to send if it moved.
    pub fn switch(&mut self, delta: isize) -> Option<Want> {
        if self.escaped {
            return None;
        }
        let now = self.now.as_mut()?;
        let to = (now.mode as usize).saturating_add_signed(delta);
        let mode = Mode::ALL[to.min(Mode::ALL.len() - 1)];
        if mode == now.mode {
            return None;
        }
        now.mode = mode;
        Some(now.clone())
    }

    /// Goes back to what was found at open, for good; returns what to send if that is a change.
    pub fn escape(&mut self) -> Option<Want> {
        self.escaped = true;
        if self.now.is_none() || self.now == self.found {
            return None;
        }
        self.now.clone_from(&self.found);
        self.now.clone()
    }

    /// Takes over what themed says.
    pub fn sync(&mut self, now: Want) {
        if self.escaped {
            return;
        }
        self.found.get_or_insert_with(|| now.clone());
        self.now = Some(now);
    }

    /// Themed cannot be reached, so nothing is known to be picked.
    pub fn lose(&mut self) {
        self.now = None;
        self.apps = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustop_common::{BUILTIN, Scheme, group, parse};

    fn builtins() -> Vec<Scheme> {
        BUILTIN
            .iter()
            .map(|(id, y)| parse(id, y).unwrap())
            .collect()
    }

    /// The built-ins and "Paper", which is light only.
    fn themes() -> Vec<Theme> {
        let mut yaml = String::from("name: \"Paper\"\nbase00: \"ffffff\"\n");
        for i in 1..16 {
            yaml.push_str(&format!("base0{i:X}: \"000000\"\n"));
        }
        let mut all = builtins();
        all.push(parse("paper", &yaml).unwrap());
        group(all)
    }

    fn want(light: &str, dark: &str, mode: Mode) -> Want {
        Want {
            light: light.into(),
            dark: dark.into(),
            mode,
        }
    }

    fn solarized() -> Model {
        Model::new(
            themes(),
            want("solarized-light", "solarized-dark", Mode::Dark),
        )
    }

    fn at(m: &Model, name: &str) -> usize {
        m.rows.iter().position(|r| r.name == name).unwrap()
    }

    /// Every row that is checked.
    fn checked(m: &Model) -> Vec<(&str, Check)> {
        (0..m.rows.len())
            .map(|i| (m.rows[i].name.as_str(), m.check(i)))
            .filter(|(_, c)| *c != Check::None)
            .collect()
    }

    #[test]
    fn three_groups_in_order_and_empty_ones_hidden() {
        let now = want("solarized-light", "solarized-dark", Mode::Dark);
        let mut few = builtins();
        few.retain(|s| s.id.starts_with("solarized") || s.id == "twilight");
        let m = Model::new(group(few), now);
        assert_eq!(m.groups(), [("Themes", 0..1), ("Dark", 1..2)]);
        let m = solarized();
        assert_eq!(
            m.groups(),
            [("Themes", 0..78), ("Light", 78..107), ("Dark", 107..297)]
        );
        for (_, rows) in m.groups() {
            assert!(m.rows[rows].is_sorted_by_key(|r| r.name.to_lowercase()));
        }
    }

    #[test]
    fn strips_start_with_the_background() {
        let m = solarized();
        let paper = &m.rows[at(&m, "Paper")];
        assert_eq!(paper.light_strip.unwrap()[0], Color32::WHITE);
        assert_eq!(paper.dark_strip, None);
    }

    #[test]
    fn matts_sequence() {
        let mut m = solarized();
        let row = |name| at(&solarized(), name);
        assert_eq!(checked(&m), [("Solarized", Check::Full)]);
        assert_eq!(
            m.apply(row("Paper"), Part::Row),
            Some(want("paper", "solarized-dark", Mode::Dark))
        );
        assert_eq!(
            checked(&m),
            [("Solarized", Check::Half), ("Paper", Check::Full)]
        );
        assert_eq!(
            m.apply(row("Twilight"), Part::Row),
            Some(want("paper", "twilight", Mode::Dark))
        );
        assert_eq!(
            checked(&m),
            [("Paper", Check::Full), ("Twilight", Check::Full)]
        );
        assert_eq!(
            m.apply(row("Solarized"), Part::Row),
            Some(want("solarized-light", "solarized-dark", Mode::Dark))
        );
        assert_eq!(checked(&m), [("Solarized", Check::Full)]);
    }

    #[test]
    fn halves_of_two_both_themes() {
        let mut m = Model::new(themes(), want("paper", "twilight", Mode::Auto));
        let (sol, gruv) = (at(&m, "Solarized"), at(&m, "Gruvbox, medium"));
        m.apply(sol, Part::Light);
        assert_eq!(
            m.apply(gruv, Part::Dark),
            Some(want("solarized-light", "gruvbox-dark-medium", Mode::Auto))
        );
        assert_eq!(
            checked(&m),
            [("Gruvbox, medium", Check::Half), ("Solarized", Check::Half)]
        );
        assert!(m.picked(sol, Part::Light) && !m.picked(sol, Part::Dark));
        assert!(m.picked(gruv, Part::Dark) && !m.picked(gruv, Part::Light));
    }

    #[test]
    fn a_part_the_row_lacks_does_nothing() {
        let mut m = solarized();
        let (twilight, paper) = (at(&m, "Twilight"), at(&m, "Paper"));
        assert_eq!(m.apply(twilight, Part::Light), None);
        assert_eq!(m.apply(paper, Part::Dark), None);
        assert_eq!(checked(&m), [("Solarized", Check::Full)]);
    }

    #[test]
    fn applying_what_is_already_picked_still_sends() {
        let mut m = solarized();
        assert_eq!(
            m.apply(at(&m, "Solarized"), Part::Row),
            Some(want("solarized-light", "solarized-dark", Mode::Dark))
        );
    }

    #[test]
    fn step_only_moves_the_highlight() {
        let mut m = solarized();
        m.step(-999);
        for i in 0..m.rows.len() {
            assert_eq!(m.sel, i);
            m.step(1);
        }
        assert_eq!(m.sel, m.rows.len() - 1);
        m.step(-999);
        m.step(-1);
        assert_eq!(m.sel, 0);
        assert_eq!(checked(&m), [("Solarized", Check::Full)]);
    }

    #[test]
    fn aim_finds_the_row_of_either_scheme() {
        let mut m = solarized();
        for (id, name) in [
            ("tomorrow", "Tomorrow"),
            ("tomorrow-night", "Tomorrow"),
            ("twilight", "Twilight"),
            ("gone", "Twilight"),
        ] {
            m.aim(id);
            assert_eq!(m.rows[m.sel].name, name, "{id}");
        }
    }

    #[test]
    fn switch_moves_and_clamps() {
        let mut m = solarized();
        let to = |mode| Some(want("solarized-light", "solarized-dark", mode));
        assert_eq!(m.switch(1), to(Mode::Auto));
        assert_eq!(m.switch(1), None);
        assert_eq!(m.switch(-2), to(Mode::Light));
        assert_eq!(m.switch(-1), None);
        assert_eq!(m.mode(), Some(Mode::Light));
    }

    #[test]
    fn escape_restores_everything_once() {
        let mut m = solarized();
        m.apply(at(&m, "Twilight"), Part::Row);
        m.switch(1);
        let found = want("solarized-light", "solarized-dark", Mode::Dark);
        assert_eq!(m.escape(), Some(found));
        assert_eq!(m.apply(0, Part::Row), None);
        assert_eq!(m.switch(1), None);
        m.sync(want("paper", "twilight", Mode::Auto));
        assert_eq!(m.escape(), None);
        assert_eq!(checked(&m), [("Solarized", Check::Full)]);
        assert_eq!(m.mode(), Some(Mode::Dark));

        assert_eq!(solarized().escape(), None);
    }

    #[test]
    fn a_pick_that_is_not_in_the_list() {
        let mut m = Model::new(themes(), want("gone-light", "twilight", Mode::Dark));
        assert_eq!(checked(&m), [("Twilight", Check::Full)]);
        assert!((0..m.rows.len()).all(|i| !m.picked(i, Part::Light)));
        assert_eq!(
            m.apply(at(&m, "Paper"), Part::Row),
            Some(want("paper", "twilight", Mode::Dark))
        );
    }

    #[test]
    fn without_themed_nothing_is_chosen_or_sent() {
        let quiet = |m: &mut Model| {
            assert_eq!(m.apply(0, Part::Row), None);
            assert_eq!(m.switch(1), None);
            assert!(checked(m).is_empty());
            assert_eq!(m.mode(), None);
        };
        let mut m = Model::new(themes(), None);
        quiet(&mut m);
        // The first state is what Escape restores, not one that follows an outage.
        let first = want("paper", "twilight", Mode::Light);
        m.sync(first.clone());
        assert_eq!(m.mode(), Some(Mode::Light));
        m.lose();
        quiet(&mut m);
        m.sync(want("solarized-light", "twilight", Mode::Auto));
        assert_eq!(m.escape(), Some(first));

        m = solarized();
        m.lose();
        assert_eq!(m.escape(), None);
    }

    #[test]
    fn mode_words_round_trip() {
        for mode in Mode::ALL {
            assert_eq!(Mode::parse(mode.word()), Some(mode));
        }
        assert_eq!(Mode::parse("dusk"), None);
    }
}
