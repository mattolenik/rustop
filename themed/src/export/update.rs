//! Makes other toolkits' apps show a palette, and puts back what was there before. Everything
//! done outside the files goes through [`Tools`].

use crate::export::files::{self, Originals, Paths};
use crate::export::{adw, breeze, kde};
use rustop_theme::Palette;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(5);
/// For the session check of a reply: well within the 5 s the client waits.
const REPLY_LIMIT: Duration = Duration::from_secs(1);
/// Longer than GTK 3's reload module needs after a file changed, about 0.1 s.
const SETTLE: Duration = Duration::from_millis(200);
const FLIPPED: Duration = Duration::from_millis(300);
const INTERFACE: &str = "org.gnome.desktop.interface";
const A11Y: &str = "org.gnome.desktop.a11y.interface";
const APPLY: &str = "plasma-apply-colorscheme";
/// In the state folder while `high-contrast` is flipped: the value it had before.
const FLIP: &str = "apps-flip";

pub trait Tools: Send + Sync {
    /// Runs a command, program first, and gives its standard output. A missing or failing
    /// program, or one still running after `limit`, is an error.
    fn run(&self, args: &[&str], limit: Duration) -> io::Result<String>;
    fn sleep(&self, d: Duration);
    /// Whether `program` is installed.
    fn has(&self, program: &str) -> bool;
    /// Whether the Unix socket at this path accepts a connection now.
    fn connects(&self, socket: &Path) -> bool;
    /// Connects to the Unix socket at this path and waits, however long, until the other end
    /// closes the connection. Returns at once if it cannot connect.
    fn wait_closed(&self, socket: &Path);
}

/// A sway session that is running.
#[derive(Debug, PartialEq)]
pub struct Session {
    /// Where sway listens, if the environment says.
    pub socket: Option<PathBuf>,
}

fn run(t: &dyn Tools, args: &[&str]) -> Result<String, String> {
    t.run(args, LIMIT)
        .map_err(|e| format!("{}: {e}", args.join(" ")))
}

fn get(t: &dyn Tools, schema: &str, key: &str) -> Result<String, String> {
    let args = ["gsettings", "get", schema, key];
    let printed = run(t, &args)?;
    unquote(printed.trim()).ok_or_else(|| format!("{}: printed {printed:?}", args.join(" ")))
}

fn set(t: &dyn Tools, schema: &str, key: &str, value: &str) -> Result<(), String> {
    run(t, &["gsettings", "set", schema, key, value]).map(drop)
}

/// The value in GVariant text. `None` for the escapes of unprintable characters: a wrong guess
/// would be restored as the user's own value.
fn unquote(text: &str) -> Option<String> {
    let Some(quote) = text.chars().next().filter(|c| "'\"".contains(*c)) else {
        return Some(text.to_owned());
    };
    let mut chars = text[1..].strip_suffix(quote)?.chars();
    let mut value = String::new();
    while let Some(c) = chars.next() {
        value.push(match c {
            '\\' => chars.next().filter(|c| "\\'\"".contains(*c))?,
            c => c,
        });
    }
    Some(value)
}

/// The session, if it is sway. The environment outlives a logout, so sway's socket, if it is
/// named, must answer too. A check that takes longer than `limit` counts as "not sway".
pub fn session(t: &dyn Tools, limit: Duration) -> Option<Session> {
    let check = ["systemctl", "--user", "show-environment"];
    let environment = t.run(&check, limit).ok()?;
    let value = |name| environment.lines().find_map(|line| line.strip_prefix(name));
    let desktop: &str = value("XDG_CURRENT_DESKTOP=")?;
    let sway = desktop.split(':').any(|d| d.eq_ignore_ascii_case("sway"));
    let socket = value("SWAYSOCK=").map(PathBuf::from);
    let live = socket.as_ref().is_none_or(|s| t.connects(s));
    (sway && live).then_some(Session { socket })
}

fn has_breeze(p: &Paths) -> bool {
    [p.root.join("usr/share/themes"), p.data.join("themes")]
        .iter()
        .any(|folder| folder.join("Breeze").is_dir())
}

/// Whether KDE's live reload module for GTK 3 is installed.
pub fn reload_module(p: &Paths) -> bool {
    let usr = p.root.join("usr");
    let nested = fs::read_dir(usr.join("lib")).into_iter().flatten();
    [usr.join("lib"), usr.join("lib64")]
        .into_iter()
        .chain(nested.flatten().map(|e| e.path()))
        .any(|lib| {
            lib.join("gtk-3.0/modules/libcolorreload-gtk-module.so")
                .exists()
        })
}

/// What cannot run on this machine, for the picker.
pub fn unavailable(p: &Paths, t: &dyn Tools) -> Vec<String> {
    [
        (session(t, REPLY_LIMIT).is_some(), "not a sway session"),
        (t.has("gsettings"), "GTK: gsettings not installed"),
        (has_breeze(p), "GTK: Breeze theme not installed"),
        (reload_module(p), "GTK 3: live reload not installed"),
        (t.has(APPLY), "Qt: plasma-apply-colorscheme not installed"),
    ]
    .into_iter()
    .filter(|(there, _)| !there)
    .map(|(_, text)| text.to_owned())
    .collect()
}

/// Makes other apps show `palette`. Returns the session and what failed or was skipped, or `None`
/// if the session is not sway, where it changes nothing. `begin` is called in a sway session,
/// before anything is written.
pub fn update(
    p: &Paths,
    t: &dyn Tools,
    palette: &Palette,
    begin: impl FnOnce(),
) -> Option<(Session, Vec<String>)> {
    // First: a flip left over must be undone whatever the session, or if nothing else is to do.
    repair(p, t);
    let session = session(t, LIMIT)?;
    begin();
    let originals = match originals(p, t) {
        Ok(originals) => originals,
        Err(note) => return Some((session, vec![note])),
    };
    let mut changed = false;
    let mut notes = Vec::new();
    let mut did = |result: Result<bool, String>| match result {
        Ok(new) => changed |= new,
        Err(note) => notes.push(note),
    };

    if t.has(APPLY) {
        did(update_qt(p, t, palette));
    } else {
        did(Err(format!("{APPLY}: not installed, Qt skipped")));
    }

    let breeze = has_breeze(p);
    let (three, four) = (p.config.join("gtk-3.0"), p.config.join("gtk-4.0"));
    let mut style = |folder: &Path, name: &str, text: &str| {
        let (file, gtk_css) = (folder.join(name), folder.join("gtk.css"));
        did(files::write(&file, text).map_err(|e| format!("{}: {e}", file.display())));
        did(files::import(&gtk_css, name).map_err(|e| format!("{}: {e}", gtk_css.display())));
    };
    if breeze {
        let colors = breeze::css(palette);
        style(&three, "colors.css", &colors);
        style(&four, "colors.css", &colors);
    }
    style(&four, "rustop.css", &adw::css(palette));

    if !breeze {
        did(Err("Breeze: GTK theme not installed, skipped".into()));
    }
    let gsettings = t.has("gsettings");
    if gsettings {
        if breeze {
            let saved = originals.gtk_theme.is_some();
            did(change(t, "gtk-theme", saved, |_| "Breeze"));
        }
        let icons = if palette.dark {
            "breeze-dark"
        } else {
            "breeze"
        };
        let saved = originals.icon_theme.is_some();
        did(change(t, "icon-theme", saved, |now| match now {
            "breeze" | "breeze-dark" => icons,
            other => other,
        }));
    } else {
        did(Err(
            "gsettings: not installed, GTK settings and reload skipped".into(),
        ));
    }
    if changed && gsettings {
        reload(p, t, &mut notes);
    }
    Some((session, notes))
}

/// The user's own settings, safe on disk; without that nothing may be overwritten.
fn originals(p: &Paths, t: &dyn Tools) -> Result<Originals, String> {
    if let Some(saved) = files::saved(p) {
        return Ok(saved);
    }
    let sha1 = |file: &Path| {
        let printed = run(t, &["sha1sum", file.to_str()?]).ok()?;
        printed.split_whitespace().next().map(str::to_owned)
    };
    let now = Originals {
        gtk_theme: get(t, INTERFACE, "gtk-theme").ok(),
        icon_theme: get(t, INTERFACE, "icon-theme").ok(),
        kde_scheme: files::kde_scheme_name(p, &sha1),
    };
    let why = match files::save_originals(p, &now) {
        Ok(true) => return Ok(now),
        Ok(false) => "it exists but cannot be read".to_owned(),
        Err(e) => e.to_string(),
    };
    let file = p.state.join(files::SAVED);
    Err(format!(
        "{}: cannot save the original settings, nothing changed: {why}",
        file.display()
    ))
}

/// Which of rustop's ids KDE uses now, if any.
fn current_id(p: &Paths) -> Option<&'static str> {
    let name = files::kde_scheme_name(p, &|_| None)?;
    kde::IDS.into_iter().find(|id| *id == name)
}

/// Writes and applies the id that is not current; applying the current one does nothing.
fn update_qt(p: &Paths, t: &dyn Tools, palette: &Palette) -> Result<bool, String> {
    let file = |id: &str| p.data.join(format!("color-schemes/{id}.colors"));
    let current = current_id(p);
    if let Some(id) = current
        && fs::read(file(id)).is_ok_and(|old| old == kde::colors(palette, id).as_bytes())
    {
        return Ok(false);
    }
    let [a, b] = kde::IDS;
    let id = if current == Some(a) { b } else { a };
    files::write(&file(id), &kde::colors(palette, id))
        .map_err(|e| format!("{}: {e}", file(id).display()))?;
    run(t, &[APPLY, id])?;
    Ok(true)
}

/// Sets `key` to what `want` makes of its value. `saved` is whether the original can be restored.
fn change(
    t: &dyn Tools,
    key: &str,
    saved: bool,
    want: impl FnOnce(&str) -> &str,
) -> Result<bool, String> {
    let now = get(t, INTERFACE, key)?;
    let want = want(&now);
    if now == want {
        return Ok(false);
    }
    if !saved {
        return Err(format!(
            "{key}: left alone, its original value is not saved"
        ));
    }
    set(t, INTERFACE, key, want).map(|()| true)
}

/// Makes running apps read the files again. Firefox drops the theme at the flip and takes it up
/// at the font nudge, so that comes last.
fn reload(p: &Paths, t: &dyn Tools, notes: &mut Vec<String>) {
    t.sleep(SETTLE);
    notes.extend(flip(p, t).err());
    t.sleep(SETTLE);
    let nudge = get(t, INTERFACE, "font-name").and_then(|font| match nudged(&font) {
        Some(font) => set(t, INTERFACE, "font-name", &font),
        None => Ok(()),
    });
    notes.extend(nudge.err());
}

/// The same font spelled with other spacing before its size; `None` if it has no size.
fn nudged(font: &str) -> Option<String> {
    let (name, size) = font.rsplit_once(' ')?;
    // `parse` alone would take "Inf" and "NaN".
    if !size.starts_with(|c: char| c.is_ascii_digit()) || size.parse::<f64>().is_err() {
        return None;
    }
    let gap = if name.ends_with(' ') { " " } else { "  " };
    Some(format!("{}{gap}{size}", name.trim_end_matches(' ')))
}

/// Changes `high-contrast` for a moment, which GTK 4 apps answer by reading their colours again.
fn flip(p: &Paths, t: &dyn Tools) -> Result<(), String> {
    // With a marker left over, the value in effect is not the user's own.
    let before = match before_flip(p)? {
        Some(before) => before,
        None => {
            let now = get(t, A11Y, "high-contrast")?;
            now.parse()
                .map_err(|_| format!("high-contrast: is {now:?}"))?
        }
    };
    let marker = p.state.join(FLIP);
    files::write(&marker, &before.to_string())
        // The new name must survive a power cut too, not only the text.
        .and_then(|_| fs::File::open(&p.state)?.sync_all())
        .map_err(|e| format!("{}: {e}", marker.display()))?;
    let flipped = set(t, A11Y, "high-contrast", &(!before).to_string());
    if flipped.is_ok() {
        t.sleep(FLIPPED);
    }
    // Also after an error: a command over its limit may still have changed the value.
    // Twice, because after a restore nothing else may run for a long time.
    unflip(p, t, before).or_else(|_| unflip(p, t, before))?;
    flipped
}

fn unflip(p: &Paths, t: &dyn Tools, before: bool) -> Result<(), String> {
    set(t, A11Y, "high-contrast", &before.to_string())?;
    let marker = p.state.join(FLIP);
    fs::remove_file(&marker).map_err(|e| format!("{}: {e}", marker.display()))
}

/// The value in the marker, if there is one.
fn before_flip(p: &Paths) -> Result<Option<bool>, String> {
    let marker = p.state.join(FLIP);
    let named = |e: &dyn std::fmt::Display| format!("{}: {e}", marker.display());
    match fs::read_to_string(&marker) {
        Ok(text) => text.trim().parse().map(Some).map_err(|e| named(&e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(named(&e)),
    }
}

/// Undoes a `high-contrast` flip that was cut short. If that fails the marker stays for next time.
pub fn repair(p: &Paths, t: &dyn Tools) {
    let done = before_flip(p).and_then(|before| before.map_or(Ok(()), |b| unflip(p, t, b)));
    if let Err(e) = done {
        eprintln!("themed: apps: {e}");
    }
}

/// Puts back what was there before the first update, in any session. A KDE scheme that is
/// gone is skipped. If something else fails the originals stay saved, and the next call does it
/// all again.
pub fn restore(p: &Paths, t: &dyn Tools) {
    // First: the flip of an earlier restore may be all that is left to undo.
    repair(p, t);
    let log = |what: &str| eprintln!("themed: apps: {what}");
    let Some(originals) = files::saved(p) else {
        let file = p.state.join(files::SAVED);
        if file.exists() {
            log(&format!(
                "{}: cannot be read, nothing restored",
                file.display()
            ));
        }
        return;
    };
    let mut failed: Vec<String> = Vec::new();
    // A scheme the user chose since stays.
    if current_id(p).is_some() {
        // What KDE itself uses when none is named.
        let id = originals.kde_scheme.as_deref().unwrap_or("BreezeLight");
        let file = format!("color-schemes/{id}.colors");
        let there = p.data.join(&file).exists() || p.root.join("usr/share").join(&file).exists();
        if t.has(APPLY) && there {
            failed.extend(run(t, &[APPLY, id]).err());
        } else {
            log(&format!(
                "KDE colour scheme {id}: it or {APPLY} is gone, skipped"
            ));
        }
    }
    // Not checked for: GTK has built-in themes, and falls back by itself if this one is gone.
    if let Some(theme) = &originals.gtk_theme {
        failed.extend(set(t, INTERFACE, "gtk-theme", theme).err());
    }
    if let Some(theme) = &originals.icon_theme {
        failed.extend(set(t, INTERFACE, "icon-theme", theme).err());
    }
    failed.extend(files::restore_files(p).err().map(|e| e.to_string()));
    let mut notes = Vec::new();
    if t.has("gsettings") {
        reload(p, t, &mut notes);
    }
    if failed.is_empty() {
        files::forget(p);
    } else {
        notes.push("not everything was restored; the originals stay saved".into());
    }
    failed.iter().chain(&notes).for_each(|note| log(note));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::fake::{Fake, put};
    use rustop_theme::{BUILTIN, parse};
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;
    use std::time::SystemTime;

    const CHECK: &str = "systemctl --user show-environment";
    const HC: &str = "gsettings set org.gnome.desktop.a11y.interface high-contrast";
    const UI: &str = "gsettings set org.gnome.desktop.interface";

    fn update(p: &Paths, t: &dyn Tools, palette: &Palette) -> Option<(Session, Vec<String>)> {
        super::update(p, t, palette, || ())
    }

    /// The `n`th built-in palette that is dark, or light.
    fn palette(dark: bool, n: usize) -> Palette {
        BUILTIN
            .iter()
            .map(|(id, y)| Palette::from_scheme(&parse(id, y).unwrap()))
            .filter(|p| p.dark == dark)
            .nth(n)
            .unwrap()
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The reload of an update, when `high-contrast` is off and the font has two spaces.
    fn reload_lines() -> Vec<String> {
        vec![
            "sleep 200".into(),
            format!("{HC} true"),
            "sleep 300".into(),
            format!("{HC} false"),
            "sleep 200".into(),
            format!("{UI} font-name Noto Sans 10"),
        ]
    }

    fn state_files(p: &Paths) -> usize {
        fs::read_dir(&p.state).map_or(0, |d| d.count())
    }

    /// Every file under the scratch folder with its text and modification time.
    fn snapshot(dir: &Path) -> Vec<(PathBuf, String, SystemTime)> {
        let mut found = Vec::new();
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(snapshot(&path));
            } else {
                let modified = entry.metadata().unwrap().modified().unwrap();
                found.push((path.clone(), read(&path), modified));
            }
        }
        found.sort();
        found
    }

    #[test]
    fn first_update_runs_the_proved_order() {
        let mut t = Fake::new("order");
        let p = t.paths();
        let dark = palette(true, 0);
        put(&p.config.join("gtk-3.0/colors.css"), "mine");
        let sleeps = std::sync::atomic::AtomicUsize::new(0);
        t.hook = Some(Box::new(move |p, line| {
            let pal = palette(true, 0);
            if !line.starts_with("sleep") {
                return;
            }
            match sleeps.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
                0 => {
                    let scheme = p.data.join("color-schemes/RustopA.colors");
                    assert_eq!(read(&scheme), kde::colors(&pal, "RustopA"));
                    let three = p.config.join("gtk-3.0");
                    let four = p.config.join("gtk-4.0");
                    assert_eq!(read(&three.join("colors.css")), breeze::css(&pal));
                    assert_eq!(read(&four.join("colors.css")), breeze::css(&pal));
                    assert_eq!(read(&four.join("rustop.css")), adw::css(&pal));
                    assert!(read(&three.join("gtk.css")).contains("@import 'colors.css';"));
                    assert!(read(&four.join("gtk.css")).contains("@import 'colors.css';"));
                    assert!(read(&four.join("gtk.css")).contains("@import 'rustop.css';"));
                    let saved = files::saved(p).unwrap();
                    assert_eq!(saved.gtk_theme.as_deref(), Some("Materia"));
                    assert_eq!(saved.icon_theme.as_deref(), Some("breeze"));
                    assert_eq!(saved.kde_scheme.as_deref(), Some("BreezeDark"));
                    assert_eq!(read(&p.state.join("apps-saved-gtk3.css")), "mine");
                    assert!(!p.state.join("apps-flip").exists());
                }
                1 => assert_eq!(read(&p.state.join("apps-flip")), "false"),
                _ => assert!(!p.state.join("apps-flip").exists()),
            }
        }));
        assert_eq!(update(&p, &t, &dark).unwrap().1, [""; 0]);
        let mut want = vec![
            CHECK.to_owned(),
            "plasma-apply-colorscheme RustopA".into(),
            format!("{UI} gtk-theme Breeze"),
            format!("{UI} icon-theme breeze-dark"),
        ];
        want.extend(reload_lines());
        assert_eq!(t.take_actions(), want);
        assert!(!p.state.join("apps-flip").exists());
    }

    #[test]
    fn begin_comes_before_the_first_change_and_only_in_sway() {
        let mut t = Fake::new("begin");
        let p = t.paths();
        put(&p.config.join("gtk-3.0/colors.css"), "mine");
        let before = snapshot(&t.dir);
        let mut begun = 0;
        super::update(&p, &t, &palette(true, 0), || {
            begun += 1;
            assert_eq!(t.take_log(), [CHECK]);
            assert_eq!(snapshot(&t.dir), before);
        });
        assert_eq!(begun, 1);
        assert_ne!(snapshot(&t.dir), before);

        t.environment = "XDG_CURRENT_DESKTOP=KDE\n".into();
        super::update(&p, &t, &palette(true, 1), || begun += 1);
        assert_eq!(begun, 1);
    }

    #[test]
    fn a_second_update_with_nothing_new_is_silent() {
        let t = Fake::new("silent");
        let p = t.paths();
        update(&p, &t, &palette(true, 0));
        t.take_log();
        let before = snapshot(&t.dir);
        assert_eq!(update(&p, &t, &palette(true, 0)).unwrap().1, [""; 0]);
        let log = t.take_log();
        assert_eq!(log[0], CHECK);
        assert!(
            log[1..].iter().all(|l| l.starts_with("gsettings get")),
            "{log:?}"
        );
        assert_eq!(snapshot(&t.dir), before);
    }

    #[test]
    fn a_new_palette_alternates_the_qt_id() {
        let t = Fake::new("alternate");
        let p = t.paths();
        update(&p, &t, &palette(true, 0));
        let saved = read(&p.state.join("apps-saved"));
        for (n, id) in [(1, "RustopB"), (2, "RustopA")] {
            t.take_log();
            update(&p, &t, &palette(true, n));
            let apply = format!("plasma-apply-colorscheme {id}");
            assert!(t.take_log().contains(&apply), "{apply}");
            assert_eq!(read(&p.state.join("apps-saved")), saved);
        }
    }

    #[test]
    fn light_palette_sets_the_light_icon_theme() {
        let t = Fake::new("light");
        t.set("icon-theme", "breeze-dark");
        update(&t.paths(), &t, &palette(false, 0));
        assert_eq!(t.setting("icon-theme"), "breeze");
    }

    #[test]
    fn a_foreign_icon_theme_is_left() {
        let t = Fake::new("papirus");
        t.set("icon-theme", "Papirus");
        update(&t.paths(), &t, &palette(true, 0));
        let set = format!("{UI} icon-theme");
        assert!(!t.take_log().iter().any(|l| l.starts_with(&set)));
    }

    #[test]
    fn the_flip_restores_what_it_found() {
        let t = Fake::new("flip-true");
        t.set("high-contrast", "true");
        update(&t.paths(), &t, &palette(true, 0));
        let log = t.take_actions();
        let at = log.iter().position(|l| l.starts_with(HC)).unwrap();
        let want = [
            format!("{HC} false"),
            "sleep 300".into(),
            format!("{HC} true"),
        ];
        assert_eq!(log[at..at + 3], want);
    }

    #[test]
    fn a_failed_flip_back_is_finished_later() {
        let t = Fake::new("flip-fails");
        let p = t.paths();
        let back = "gsettings set org.gnome.desktop.a11y.interface high-contrast false";
        t.failing.lock().unwrap().push(back);
        let notes = update(&p, &t, &palette(true, 0)).unwrap().1;
        assert!(notes.iter().any(|n| n.contains(back)), "{notes:?}");
        // The font nudge still runs.
        assert_eq!(t.setting("font-name"), "Noto Sans 10");
        // While it keeps failing, `true` must not be taken for the user's own value.
        update(&p, &t, &palette(true, 1));
        assert_eq!(t.setting("high-contrast"), "true");
        assert_eq!(read(&p.state.join("apps-flip")), "false");
        // Then even an update with nothing else to do puts it right.
        t.failing.lock().unwrap().clear();
        update(&p, &t, &palette(true, 1));
        assert_eq!(t.setting("high-contrast"), "false");
        assert!(!p.state.join("apps-flip").exists());
    }

    #[test]
    fn a_failed_flip_back_in_a_restore_is_not_left() {
        let back = "gsettings set org.gnome.desktop.a11y.interface high-contrast false";
        for failures in [1, 2] {
            let t = Fake::new("restore-flip");
            let p = t.paths();
            update(&p, &t, &palette(true, 0));
            *t.failing_once.lock().unwrap() = vec![back; failures];
            restore(&p, &t);
            assert_eq!(files::saved(&p), None);
            if failures == 2 {
                assert_eq!(read(&p.state.join("apps-flip")), "false");
                t.take_log();
                // Nothing is saved any more; the marker alone says what is left to do.
                restore(&p, &t);
                assert_eq!(t.take_log(), [back]);
            }
            assert_eq!(t.setting("high-contrast"), "false", "{failures}");
            assert_eq!(state_files(&p), 0, "{failures}");
        }
    }

    #[test]
    fn a_left_over_flip_is_repaired_outside_sway_too() {
        let mut t = Fake::new("flip-not-sway");
        let p = t.paths();
        t.environment.clear();
        t.set("high-contrast", "true");
        let before = snapshot(&t.dir);
        put(&p.state.join("apps-flip"), "false");
        assert_eq!(update(&p, &t, &palette(true, 0)), None);
        assert_eq!(t.take_log(), [format!("{HC} false"), CHECK.into()]);
        assert_eq!(t.setting("high-contrast"), "false");
        assert_eq!(snapshot(&t.dir), before);
    }

    #[test]
    fn a_flip_that_reports_failure_is_still_undone() {
        let t = Fake::new("flip-first");
        let p = t.paths();
        t.failing
            .lock()
            .unwrap()
            .push("gsettings set org.gnome.desktop.a11y.interface high-contrast true");
        update(&p, &t, &palette(true, 0));
        assert!(t.take_log().contains(&format!("{HC} false")));
        assert!(!p.state.join("apps-flip").exists());
    }

    #[test]
    fn no_flip_without_its_marker_on_disk() {
        let t = Fake::new("no-marker");
        let p = t.paths();
        fs::create_dir_all(p.state.join("apps-flip")).unwrap();
        let notes = update(&p, &t, &palette(true, 0)).unwrap().1;
        assert!(notes.iter().any(|n| n.contains("apps-flip")), "{notes:?}");
        assert!(!t.take_log().iter().any(|l| l.starts_with(HC)));
        assert_eq!(t.setting("font-name"), "Noto Sans 10");
    }

    #[test]
    fn not_sway_does_nothing() {
        for (n, environment) in ["XDG_CURRENT_DESKTOP=KDE\n", "HOME=/h\n", "", "fail"]
            .into_iter()
            .enumerate()
        {
            let mut t = Fake::new(&format!("not-sway-{n}"));
            t.environment = environment.into();
            if environment == "fail" {
                t.environment = "XDG_CURRENT_DESKTOP=sway\n".into();
                t.failing.lock().unwrap().push("systemctl");
            }
            let before = snapshot(&t.dir);
            assert_eq!(update(&t.paths(), &t, &palette(true, 0)), None);
            assert_eq!(t.take_log(), [CHECK]);
            assert_eq!(snapshot(&t.dir), before);
        }
        for value in ["sway:wlroots", "Sway"] {
            let mut t = Fake::new("is-sway");
            t.environment = format!("XDG_CURRENT_DESKTOP={value}\n");
            assert!(session(&t, LIMIT).is_some(), "{value}");
        }
    }

    #[test]
    fn each_missing_part_skips_alone() {
        let mut t = Fake::new("no-plasma");
        let p = t.paths();
        t.missing = vec!["plasma-apply-colorscheme"];
        let notes = update(&p, &t, &palette(true, 0)).unwrap().1;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(p.config.join("gtk-3.0/colors.css").exists());
        let log = t.take_actions();
        assert_eq!(log[1], format!("{UI} gtk-theme Breeze"));
        assert_eq!(log[3..], reload_lines());

        let t = Fake::new("no-breeze");
        let p = t.paths();
        fs::remove_dir(p.root.join("usr/share/themes/Breeze")).unwrap();
        let notes = update(&p, &t, &palette(true, 0)).unwrap().1;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(t.setting("gtk-theme"), "Materia");
        assert!(!p.config.join("gtk-3.0").exists());
        assert!(!p.config.join("gtk-4.0/colors.css").exists());
        assert!(p.config.join("gtk-4.0/rustop.css").exists());
        let gtk_css = read(&p.config.join("gtk-4.0/gtk.css"));
        assert_eq!(gtk_css, "@import 'rustop.css';\n");
        let log = t.take_actions();
        assert_eq!(log[log.len() - 6..], reload_lines());

        let mut t = Fake::new("no-gsettings");
        let p = t.paths();
        t.missing = vec!["gsettings"];
        let notes = update(&p, &t, &palette(true, 0)).unwrap().1;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(p.config.join("gtk-3.0/colors.css").exists());
        assert!(p.config.join("gtk-4.0/rustop.css").exists());
        assert_eq!(
            t.take_actions(),
            [CHECK, "plasma-apply-colorscheme RustopA"]
        );
    }

    #[test]
    fn an_unwritable_target_stops_only_its_part() {
        let t = Fake::new("unwritable");
        let p = t.paths();
        update(&p, &t, &palette(true, 0));
        t.set("font-name", "Noto Sans  10");
        t.take_log();
        let four = p.config.join("gtk-4.0/colors.css");
        fs::remove_file(&four).unwrap();
        fs::create_dir(&four).unwrap();
        let new = palette(true, 1);
        let notes = update(&p, &t, &new).unwrap().1;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains(four.to_str().unwrap()), "{notes:?}");
        let three = p.config.join("gtk-3.0/colors.css");
        assert_eq!(read(&three), breeze::css(&new));
        let log = t.take_actions();
        assert_eq!(log[log.len() - 6..], reload_lines());
    }

    #[test]
    fn without_safe_originals_nothing_is_touched() {
        // The user's file cannot be copied, or an earlier save cannot be read.
        for broken in ["config/gtk-4.0/colors.css/x", "state/apps-saved"] {
            let t = Fake::new("unsafe");
            let p = t.paths();
            put(&t.dir.join(broken), "{");
            let before = snapshot(&t.dir);
            let notes = update(&p, &t, &palette(true, 0)).unwrap().1;
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert!(notes[0].contains("cannot save"), "{notes:?}");
            assert_eq!(t.take_actions(), [CHECK]);
            assert_eq!(snapshot(&t.dir), before);
        }
    }

    #[test]
    fn a_setting_whose_original_is_unknown_is_left() {
        let t = Fake::new("unknown");
        let p = t.paths();
        let get = "gsettings get org.gnome.desktop.interface gtk-theme";
        t.failing.lock().unwrap().push(get);
        update(&p, &t, &palette(true, 0));
        t.failing.lock().unwrap().clear();
        let notes = update(&p, &t, &palette(true, 1)).unwrap().1;
        assert!(notes[0].contains("gtk-theme"), "{notes:?}");
        assert_eq!(t.setting("gtk-theme"), "Materia");
        assert_eq!(t.setting("icon-theme"), "breeze-dark");
    }

    #[test]
    fn font_name_shapes() {
        for (printed, want) in [
            ("'Noto Sans  10'", Some("Noto Sans 10")),
            ("'Noto Sans 10'", Some("Noto Sans  10")),
            ("'Monospace Bold 10.5'", Some("Monospace Bold  10.5")),
            ("'Sans'", None),
            (r"'Matt\'s Sans 10'", Some("Matt's Sans  10")),
            // Beyond the five: how GLib really prints an apostrophe, and other oddities.
            ("\"Matt's Sans 10\"", Some("Matt's Sans  10")),
            ("'Sans   10'", Some("Sans 10")),
            ("'Sans NaN'", None),
            ("'10'", None),
            ("''", None),
        ] {
            let value = unquote(printed).unwrap();
            assert_eq!(nudged(&value).as_deref(), want, "{printed}");
        }
        assert_eq!(unquote(r"'a\u00adb'"), None);
        assert_eq!(unquote("'half"), None);
    }

    const WITH_SOCKET: &str = "XDG_CURRENT_DESKTOP=sway\nSWAYSOCK=/x\n";

    /// As after a logout, which leaves the variables behind.
    #[test]
    fn a_dead_sway_socket_is_not_a_sway_session() {
        let mut t = Fake::new("dead-socket");
        t.environment = WITH_SOCKET.into();
        t.live.store(false, Ordering::SeqCst);
        let before = snapshot(&t.dir);
        assert_eq!(update(&t.paths(), &t, &palette(true, 0)), None);
        assert_eq!(t.take_log(), [CHECK]);
        assert_eq!(snapshot(&t.dir), before);
        let missing = unavailable(&t.paths(), &t);
        assert!(
            missing.contains(&"not a sway session".into()),
            "{missing:?}"
        );
    }

    #[test]
    fn a_live_sway_socket_is_a_sway_session() {
        let mut t = Fake::new("live-socket");
        t.environment = WITH_SOCKET.into();
        let (session, notes) = update(&t.paths(), &t, &palette(true, 0)).unwrap();
        assert_eq!(session.socket.as_deref(), Some(Path::new("/x")));
        assert_eq!(notes, [""; 0]);
        assert_eq!(t.setting("gtk-theme"), "Breeze");
        let missing = unavailable(&t.paths(), &t);
        assert!(
            !missing.contains(&"not a sway session".into()),
            "{missing:?}"
        );
        // A live socket alone does not make it sway.
        t.environment = WITH_SOCKET.replace("=sway", "=KDE");
        assert_eq!(session_of(&t), None);
    }

    #[test]
    fn without_swaysock_the_desktop_name_decides() {
        let mut t = Fake::new("no-swaysock");
        t.live.store(false, Ordering::SeqCst);
        assert_eq!(session_of(&t), Some(Session { socket: None }));
        t.environment = "XDG_CURRENT_DESKTOP=KDE\n".into();
        assert_eq!(session_of(&t), None);
    }

    fn session_of(t: &Fake) -> Option<Session> {
        session(t, LIMIT)
    }

    #[test]
    fn restore_puts_everything_back() {
        let mut t = Fake::new("restore");
        let p = t.paths();
        put(&p.config.join("gtk-3.0/colors.css"), "three");
        put(&p.config.join("gtk-4.0/colors.css"), "four");
        update(&p, &t, &palette(true, 0));
        assert_eq!(state_files(&p), 3);
        t.set("font-name", "Noto Sans  10");
        // Not limited to sway, unlike the update.
        t.environment.clear();
        t.take_log();
        restore(&p, &t);
        let mut want = vec![
            "plasma-apply-colorscheme BreezeDark".to_owned(),
            format!("{UI} gtk-theme Materia"),
            format!("{UI} icon-theme breeze"),
        ];
        want.extend(reload_lines());
        assert_eq!(t.take_actions(), want);
        assert_eq!(read(&p.config.join("gtk-3.0/colors.css")), "three");
        assert_eq!(read(&p.config.join("gtk-4.0/colors.css")), "four");
        assert_eq!(read(&p.config.join("gtk-4.0/rustop.css")), "");
        assert_eq!(state_files(&p), 0);
        restore(&p, &t);
        assert_eq!(t.take_log(), [""; 0]);
    }

    #[test]
    fn restore_skips_what_is_gone() {
        let t = Fake::new("gone");
        let p = t.paths();
        update(&p, &t, &palette(true, 0));
        fs::remove_dir(p.root.join("usr/share/themes/Materia")).unwrap();
        fs::remove_file(p.root.join("usr/share/color-schemes/BreezeDark.colors")).unwrap();
        t.take_log();
        restore(&p, &t);
        let log = t.take_actions();
        // GTK falls back by itself, and has themes that no folder shows.
        assert_eq!(log[0], format!("{UI} gtk-theme Materia"));
        assert_eq!(log[1], format!("{UI} icon-theme breeze"));
        assert_eq!(log[2], "sleep 200");
        assert!(!p.config.join("gtk-4.0/colors.css").exists());
        assert_eq!(state_files(&p), 0);
    }

    #[test]
    fn restore_applies_a_kde_scheme_only_over_its_own() {
        // The scheme named before, whether BreezeLight is installed, the one named at the
        // restore if not rustop's, and what is applied.
        for (before, light, now, want) in [
            (None, true, None, Some("BreezeLight")),
            (None, false, None, None),
            (None, true, Some("Oxygen"), None),
            (Some("BreezeDark"), true, None, Some("BreezeDark")),
            (Some("BreezeDark"), true, Some("Oxygen"), None),
        ] {
            let case = format!("{before:?} {light} {now:?}");
            let t = Fake::new("kde-restore");
            let p = t.paths();
            let globals = p.config.join("kdeglobals");
            if before.is_none() {
                fs::remove_file(&globals).unwrap();
            }
            if light {
                put(&p.data.join("color-schemes/BreezeLight.colors"), "");
            }
            update(&p, &t, &palette(true, 0));
            assert_eq!(files::saved(&p).unwrap().kde_scheme.as_deref(), before);
            if let Some(id) = now {
                put(&globals, &format!("[General]\nColorScheme={id}\n"));
            }
            t.take_log();
            restore(&p, &t);
            let mut log = t.take_log();
            log.retain(|l| l.starts_with("plasma"));
            let want: Vec<_> = want.iter().map(|id| format!("{APPLY} {id}")).collect();
            assert_eq!(log, want, "{case}");
            // The user's later choice does not protect the GTK settings.
            assert_eq!(t.setting("gtk-theme"), "Materia", "{case}");
            assert_eq!(state_files(&p), 0, "{case}");
        }
    }

    #[test]
    fn a_failed_restore_keeps_the_originals_for_another_try() {
        for broken in [
            "file",
            "gsettings set org.gnome.desktop.interface gtk-theme",
            "plasma",
        ] {
            let t = Fake::new("retry");
            let p = t.paths();
            let three = p.config.join("gtk-3.0/colors.css");
            put(&three, "three");
            update(&p, &t, &palette(true, 0));
            if broken == "file" {
                fs::remove_file(&three).unwrap();
                fs::create_dir(&three).unwrap();
            } else {
                t.failing.lock().unwrap().push(broken);
            }
            restore(&p, &t);
            // Everything else is back already.
            assert_eq!(t.setting("icon-theme"), "breeze", "{broken}");
            assert_eq!(read(&p.config.join("gtk-4.0/rustop.css")), "", "{broken}");
            assert_eq!(read(&p.state.join("apps-saved-gtk3.css")), "three");
            assert!(files::saved(&p).is_some(), "{broken}");

            t.failing.lock().unwrap().clear();
            let _ = fs::remove_dir(&three);
            restore(&p, &t);
            assert_eq!(t.setting("gtk-theme"), "Materia", "{broken}");
            assert_eq!(read(&three), "three", "{broken}");
            assert!(read(&p.config.join("kdeglobals")).contains("ColorScheme=BreezeDark"));
            assert_eq!(state_files(&p), 0, "{broken}");
        }
    }

    #[test]
    fn repair_restores_a_left_over_flip() {
        let t = Fake::new("repair");
        let p = t.paths();
        repair(&p, &t);
        assert_eq!(t.take_log(), [""; 0]);
        t.set("high-contrast", "true");
        put(&p.state.join("apps-flip"), "false");
        repair(&p, &t);
        assert_eq!(t.take_log(), [format!("{HC} false")]);
        assert_eq!(state_files(&p), 0);
    }

    #[test]
    fn a_command_over_its_limit_is_a_note_not_a_stop() {
        let t = Fake::new("slow");
        let p = t.paths();
        t.failing.lock().unwrap().push("plasma-apply-colorscheme");
        let notes = update(&p, &t, &palette(true, 0)).unwrap().1;
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("plasma-apply-colorscheme RustopA"));
        let log = t.take_actions();
        assert_eq!(log[2], format!("{UI} gtk-theme Breeze"));
        assert_eq!(log[4..], reload_lines());
        // Tried again, but a login with a broken tool stays quiet.
        update(&p, &t, &palette(true, 0));
        assert_eq!(
            t.take_actions(),
            [CHECK, "plasma-apply-colorscheme RustopA"]
        );
    }

    #[test]
    fn only_a_replys_session_check_has_the_short_limit() {
        let t = Fake::new("limits");
        let p = t.paths();
        unavailable(&p, &t);
        let asked = std::mem::take(&mut *t.limits.lock().unwrap());
        assert_eq!(asked, [(CHECK.to_owned(), Duration::from_secs(1))]);

        update(&p, &t, &palette(true, 0));
        restore(&p, &t);
        let ran = t.limits.lock().unwrap();
        assert_eq!(ran[0].0, CHECK);
        for (line, limit) in ran.iter() {
            assert_eq!(*limit, Duration::from_secs(5), "{line}");
        }
    }

    #[test]
    fn unavailable_lists_in_order() {
        let mut t = Fake::new("unavailable");
        let p = t.paths();
        let module = "gtk-3.0/modules/libcolorreload-gtk-module.so";
        assert_eq!(unavailable(&p, &t), ["GTK 3: live reload not installed"]);
        for lib in ["lib", "lib64", "lib/x86_64-linux-gnu"] {
            let file = p.root.join("usr").join(lib).join(module);
            put(&file, "");
            assert!(reload_module(&p), "{lib}");
            assert_eq!(unavailable(&p, &t), [""; 0]);
            fs::remove_file(&file).unwrap();
        }
        fs::remove_dir(p.root.join("usr/share/themes/Breeze")).unwrap();
        t.environment.clear();
        t.missing = vec!["gsettings", "plasma-apply-colorscheme"];
        assert_eq!(
            unavailable(&p, &t),
            [
                "not a sway session",
                "GTK: gsettings not installed",
                "GTK: Breeze theme not installed",
                "GTK 3: live reload not installed",
                "Qt: plasma-apply-colorscheme not installed",
            ]
        );
        fs::create_dir_all(p.data.join("themes")).unwrap();
        symlink("/", p.data.join("themes/Breeze")).unwrap();
        assert!(!unavailable(&p, &t).contains(&"GTK: Breeze theme not installed".into()));
    }
}
