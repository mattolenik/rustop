//! The light pick, the dark pick and the mode, and the file that remembers them.

use rustop_common::{DEFAULT_ID, DEFAULT_LIGHT_ID, Scheme, group, read_id, write_atomic};
use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Light,
    Dark,
    Auto,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Option<Mode> {
        [Self::Light, Self::Dark, Self::Auto]
            .into_iter()
            .find(|m| m.as_str() == s)
    }

    /// The mode that always shows a scheme of this kind.
    fn of(s: &Scheme) -> Mode {
        if s.is_dark() { Self::Dark } else { Self::Light }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub light: String,
    pub dark: String,
    pub mode: Mode,
    /// Whether other toolkits' apps follow the scheme.
    pub apps: bool,
}

/// `choice`, beside the saved-choice file.
pub fn choice_file(saved: &Path) -> PathBuf {
    saved.with_file_name("choice")
}

fn is_kind(id: &str, dark: bool, all: &[Scheme]) -> bool {
    all.iter().any(|s| s.id == id && s.is_dark() == dark)
}

/// The default pick, or the first scheme of its kind by name when a user file gave the default
/// the other kind's colours.
fn default_pick(dark: bool, all: &[Scheme]) -> String {
    let default = if dark { DEFAULT_ID } else { DEFAULT_LIGHT_ID };
    if is_kind(default, dark, all) {
        return default.into();
    }
    all.iter()
        .filter(|s| s.is_dark() == dark)
        .min_by(|a, b| a.name.cmp(&b.name))
        .map_or_else(|| default.into(), |s| s.id.clone())
}

/// The choice in `choice`, each field repaired; with no such file, the one `saved` implies.
pub fn load(choice: &Path, saved: &Path, all: &[Scheme]) -> Choice {
    if !choice.exists() {
        return migrated(saved, all);
    }
    // Reading a FIFO would block the daemon.
    let text = choice
        .is_file()
        .then(|| std::fs::read(choice).ok())
        .flatten();
    let value: Value = text
        .and_then(|t| serde_json::from_slice(&t).ok())
        .unwrap_or_default();
    let pick = |key: &str, dark: bool| {
        value[key]
            .as_str()
            .filter(|id| is_kind(id, dark, all))
            .map_or_else(|| default_pick(dark, all), str::to_owned)
    };
    Choice {
        light: pick("light", false),
        dark: pick("dark", true),
        mode: value["mode"]
            .as_str()
            .and_then(Mode::parse)
            .unwrap_or(Mode::Dark),
        apps: value["apps"].as_bool().unwrap_or(false),
    }
}

/// The first start with no choice saved: the scheme the link names is one pick.
fn migrated(saved: &Path, all: &[Scheme]) -> Choice {
    let mut c = Choice {
        light: default_pick(false, all),
        dark: default_pick(true, all),
        mode: Mode::Dark,
        apps: false,
    };
    let Some(scheme) = read_id(saved).and_then(|id| all.iter().find(|s| s.id == id)) else {
        return c;
    };
    c.mode = Mode::of(scheme);
    let theme = group(all.to_vec()).into_iter().find(|t| {
        [&t.light, &t.dark]
            .into_iter()
            .flatten()
            .any(|s| s.id == scheme.id)
    });
    if let Some(theme) = theme {
        if let Some(light) = theme.light {
            c.light = light.id;
        }
        if let Some(dark) = theme.dark {
            c.dark = dark.id;
        }
    }
    c
}

/// Replaces the file atomically.
pub fn save(choice: &Path, c: &Choice) -> io::Result<()> {
    let value = json!({
        "light": c.light,
        "dark": c.dark,
        "mode": c.mode.as_str(),
        "apps": c.apps,
    });
    write_atomic(choice, format!("{value}\n"))
}

fn find<'a>(id: &str, all: &'a [Scheme]) -> Result<&'a Scheme, String> {
    all.iter()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("no scheme \"{id}\""))
}

/// `c` with the given fields replaced, or why one of them cannot be.
pub fn changed(
    c: &Choice,
    light: Option<&str>,
    dark: Option<&str>,
    mode: Option<&str>,
    apps: Option<bool>,
    all: &[Scheme],
) -> Result<Choice, String> {
    let pick = |id: &str, dark: bool| {
        let s = find(id, all)?;
        if s.is_dark() != dark {
            let kind = Mode::of(s).as_str();
            return Err(format!("\"{}\" is a {kind} scheme", s.name));
        }
        Ok(s.id.clone())
    };
    let mut new = c.clone();
    new.apps = apps.unwrap_or(c.apps);
    if let Some(id) = light {
        new.light = pick(id, false)?;
    }
    if let Some(id) = dark {
        new.dark = pick(id, true)?;
    }
    if let Some(mode) = mode {
        new.mode =
            Mode::parse(mode).ok_or_else(|| format!("bad request: unknown mode \"{mode}\""))?;
    }
    Ok(new)
}

/// `c` changed so that `id` is in effect: the pick of its kind, and the mode of its kind.
pub fn from_scheme(c: &Choice, id: &str, all: &[Scheme]) -> Result<Choice, String> {
    let scheme = find(id, all)?;
    let mut new = c.clone();
    new.mode = Mode::of(scheme);
    if scheme.is_dark() {
        new.dark = scheme.id.clone();
    } else {
        new.light = scheme.id.clone();
    }
    Ok(new)
}

/// The id of the scheme in effect; `day` matters only in auto.
pub fn effective(c: &Choice, day: bool) -> &str {
    match c.mode {
        Mode::Light => &c.light,
        Mode::Auto if day => &c.light,
        Mode::Dark | Mode::Auto => &c.dark,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustop_common::{BUILTIN, DEFAULT_ID, DEFAULT_LIGHT_ID, Scheme, parse, point_at};

    /// Points the link at the file a scheme `id` would have; only its name is read here.
    fn write_id(link: &Path, id: &str) -> io::Result<()> {
        point_at(link, Path::new(&format!("/nonexistent/themes/{id}.yaml")))
    }
    use std::path::PathBuf;

    fn all() -> Vec<Scheme> {
        BUILTIN
            .iter()
            .map(|(id, text)| parse(id, text).unwrap())
            .collect()
    }

    /// A scratch state folder, as (saved-choice file, choice file).
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("tc-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn saved(&self) -> PathBuf {
            self.0.join("theme")
        }
        fn choice(&self) -> PathBuf {
            choice_file(&self.saved())
        }
        fn load(&self) -> Choice {
            load(&self.choice(), &self.saved(), &all())
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn choice(light: &str, dark: &str, mode: Mode) -> Choice {
        Choice {
            light: light.into(),
            dark: dark.into(),
            mode,
            apps: false,
        }
    }

    #[test]
    fn effective_by_mode() {
        let mut c = choice(DEFAULT_LIGHT_ID, "twilight", Mode::Light);
        assert_eq!(effective(&c, false), DEFAULT_LIGHT_ID);
        c.mode = Mode::Dark;
        assert_eq!(effective(&c, true), "twilight");
        c.mode = Mode::Auto;
        assert_eq!(effective(&c, true), DEFAULT_LIGHT_ID);
        assert_eq!(effective(&c, false), "twilight");
    }

    fn migrated(name: &str, saved: &str) -> Choice {
        let dir = Temp::new(name);
        write_id(&dir.saved(), saved).unwrap();
        dir.load()
    }

    #[test]
    fn migrates_a_paired_scheme() {
        let want = choice("atelier-cave-light", "atelier-cave", Mode::Dark);
        assert_eq!(migrated("pair", "atelier-cave"), want);
        let want = choice("atelier-cave-light", "atelier-cave", Mode::Light);
        assert_eq!(migrated("pair-light", "atelier-cave-light"), want);
    }

    #[test]
    fn migrates_a_single_scheme() {
        let want = choice(DEFAULT_LIGHT_ID, "twilight", Mode::Dark);
        assert_eq!(migrated("single", "twilight"), want);
    }

    #[test]
    fn migrates_nothing_saved() {
        let want = choice(DEFAULT_LIGHT_ID, DEFAULT_ID, Mode::Dark);
        assert_eq!(Temp::new("nothing").load(), want);
        assert_eq!(migrated("unknown-saved", "gone"), want);
    }

    #[test]
    fn repairs_pick_by_pick() {
        let dir = Temp::new("picks");
        let put = |light: &str, dark: &str, mode: &str| {
            let text = format!(r#"{{"light":"{light}","dark":"{dark}","mode":"{mode}"}}"#);
            std::fs::write(dir.choice(), text).unwrap();
            dir.load()
        };
        let want = choice(DEFAULT_LIGHT_ID, "solarized-dark", Mode::Auto);
        assert_eq!(put("gone", "solarized-dark", "auto"), want);
        assert_eq!(put("twilight", "solarized-dark", "auto"), want);
        let want = choice("solarized-light", DEFAULT_ID, Mode::Dark);
        assert_eq!(put("solarized-light", "tomorrow", "sideways"), want);
    }

    #[test]
    fn repair_never_uses_a_default_of_the_wrong_kind() {
        let dir = Temp::new("kind");
        let colours = |id: &str| BUILTIN.iter().find(|(b, _)| *b == id).unwrap().1;
        let mut all = all();
        for (id, text) in [
            (DEFAULT_LIGHT_ID, colours("twilight")),
            (DEFAULT_ID, colours("solarized-light")),
        ] {
            *all.iter_mut().find(|s| s.id == id).unwrap() = parse(id, text).unwrap();
        }
        let first = |dark: bool| {
            let mut kind: Vec<_> = all.iter().filter(|s| s.is_dark() == dark).collect();
            kind.sort_by(|a, b| a.name.cmp(&b.name));
            kind[0].id.clone()
        };
        let want = choice(&first(false), &first(true), Mode::Dark);
        assert_eq!(load(&dir.choice(), &dir.saved(), &all), want);
        std::fs::write(dir.choice(), "{}").unwrap();
        assert_eq!(load(&dir.choice(), &dir.saved(), &all), want);
    }

    #[test]
    fn garbage_file_is_repaired() {
        let dir = Temp::new("garbage");
        write_id(&dir.saved(), "twilight").unwrap();
        for text in [&b""[..], b"{", b"[1]", &[0xff; 10_000]] {
            std::fs::write(dir.choice(), text).unwrap();
            assert_eq!(dir.load(), choice(DEFAULT_LIGHT_ID, DEFAULT_ID, Mode::Dark));
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = Temp::new("save");
        let c = choice("solarized-light", "twilight", Mode::Auto);
        save(&dir.choice(), &c).unwrap();
        assert_eq!(dir.load(), c);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn a_choice_file_without_apps_is_off() {
        let dir = Temp::new("no-apps");
        let old = r#"{"dark":"twilight","light":"solarized-light","mode":"auto"}"#;
        for text in [
            old,
            r#"{"apps":"yes"}"#,
            r#"{"apps":1}"#,
            r#"{"apps":null}"#,
        ] {
            std::fs::write(dir.choice(), text).unwrap();
            assert!(!dir.load().apps, "{text}");
        }
    }

    #[test]
    fn apps_is_saved_and_loaded() {
        let dir = Temp::new("apps");
        for apps in [true, false] {
            let c = Choice {
                apps,
                ..choice("solarized-light", "twilight", Mode::Auto)
            };
            save(&dir.choice(), &c).unwrap();
            let v: Value = serde_json::from_slice(&std::fs::read(dir.choice()).unwrap()).unwrap();
            assert_eq!(v["apps"], json!(apps));
            assert_eq!(dir.load(), c);
        }
    }

    #[test]
    fn changed_sets_only_apps_when_only_apps_is_given() {
        let off = choice("solarized-light", "twilight", Mode::Auto);
        let on = Choice {
            apps: true,
            ..off.clone()
        };
        let set = |c, apps| changed(c, None, None, None, apps, &all()).unwrap();
        assert_eq!(set(&off, Some(true)), on);
        assert_eq!(set(&on, Some(false)), off);
        assert_eq!(set(&on, None), on);
        assert!(from_scheme(&on, "solarized-dark", &all()).unwrap().apps);
    }

    #[test]
    fn changed_validates() {
        let c = choice(DEFAULT_LIGHT_ID, DEFAULT_ID, Mode::Dark);
        let try_ = |light, dark, mode| changed(&c, light, dark, mode, None, &all());
        assert_eq!(
            try_(Some("twilight"), None, None),
            Err("\"Twilight\" is a dark scheme".into())
        );
        assert_eq!(
            try_(None, Some("solarized-light"), None),
            Err("\"Solarized Light\" is a light scheme".into())
        );
        assert_eq!(
            try_(None, Some("nope"), None),
            Err("no scheme \"nope\"".into())
        );
        assert!(
            try_(None, None, Some("dim"))
                .unwrap_err()
                .starts_with("bad request: ")
        );
        assert!(try_(Some("solarized-light"), Some("nope"), None).is_err());
        assert_eq!(try_(None, None, None), Ok(c.clone()));
        assert_eq!(
            try_(Some("solarized-light"), Some("twilight"), Some("auto")),
            Ok(choice("solarized-light", "twilight", Mode::Auto))
        );
    }

    #[test]
    fn from_scheme_keeps_the_other_pick() {
        let c = choice(DEFAULT_LIGHT_ID, "twilight", Mode::Auto);
        assert_eq!(
            from_scheme(&c, "solarized-light", &all()),
            Ok(choice("solarized-light", "twilight", Mode::Light))
        );
        assert_eq!(
            from_scheme(&c, "solarized-dark", &all()),
            Ok(choice(DEFAULT_LIGHT_ID, "solarized-dark", Mode::Dark))
        );
        assert_eq!(
            from_scheme(&c, "nope", &all()),
            Err("no scheme \"nope\"".into())
        );
    }
}
