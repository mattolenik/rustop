//! The files the export writes, and putting back what was there before. Paths come from the caller.

use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

pub(super) const SAVED: &str = "apps-saved";
/// Each GTK config folder, the save file for its `colors.css`, and the `apps-saved` key that
/// holds the link's target instead when `colors.css` was a symbolic link.
const COPIES: [(&str, &str, &str); 2] = [
    ("gtk-3.0", "apps-saved-gtk3.css", "gtk3_link"),
    ("gtk-4.0", "apps-saved-gtk4.css", "gtk4_link"),
];

pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
    pub root: PathBuf,
}

impl Paths {
    /// `saved` is the saved-choice file; its folder is rustop's state folder.
    pub fn from_env(saved: &Path) -> Option<Paths> {
        let var = |name| std::env::var_os(name);
        let (config, data) = folders(var("XDG_CONFIG_HOME"), var("XDG_DATA_HOME"), var("HOME"))?;
        Some(Paths {
            config,
            data,
            state: saved.parent()?.to_owned(),
            root: "/".into(),
        })
    }
}

/// The config and data folders. A relative value counts as unset, as in the XDG spec.
fn folders(
    config: Option<OsString>,
    data: Option<OsString>,
    home: Option<OsString>,
) -> Option<(PathBuf, PathBuf)> {
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let home = absolute(home);
    let pick = |v, under: &str| absolute(v).or_else(|| Some(home.as_ref()?.join(under)));
    Some((pick(config, ".config")?, pick(data, ".local/share")?))
}

/// The contents of `path`; `None` if there is nothing there.
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::metadata(path) {
        // Reading a FIFO would block.
        Ok(m) if !m.is_file() => Err(io::Error::other(format!(
            "{} is not a file",
            path.display()
        ))),
        Ok(_) => fs::read(path).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Puts a new file at `path` by rename, so readers never see half of it.
fn replace(path: &Path, bytes: &[u8], mode: Option<fs::Permissions>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    let done = fs::File::create(&temp)
        .and_then(|mut file| {
            if let Some(mode) = mode {
                file.set_permissions(mode)?;
            }
            file.write_all(bytes)?;
            // Without this a power cut can leave the new name with no data.
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, path));
    if done.is_err() {
        _ = fs::remove_file(&temp);
    }
    done
}

/// Puts a symbolic link to `target` at `path`, in place of any file there.
fn relink(path: &Path, target: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    remove(&temp)?;
    let done = symlink(target, &temp).and_then(|()| fs::rename(&temp, path));
    if done.is_err() {
        _ = fs::remove_file(&temp);
    }
    done
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Makes `path` a real file holding `text`; `Ok(false)` if it already is one.
pub fn write(path: &Path, text: &str) -> io::Result<bool> {
    let real = fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    if real && fs::read(path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(false);
    }
    replace(path, text.as_bytes(), None)?;
    Ok(true)
}

/// Adds `@import 'file';` to the top of `gtk_css` unless it imports `file` already.
pub fn import(gtk_css: &Path, file: &str) -> io::Result<bool> {
    // The user's link stays: the file at its end is the one rewritten, there yet or not.
    let mut target = gtk_css.to_owned();
    for _ in 0..40 {
        let Ok(next) = fs::read_link(&target) else {
            break;
        };
        target = target.parent().unwrap_or(Path::new("")).join(next);
    }
    let old = read(&target)?.unwrap_or_default();
    if imports(&String::from_utf8_lossy(&old), file) {
        return Ok(false);
    }
    let mut new = format!("@import '{file}';\n").into_bytes();
    new.extend(old);
    let mode = fs::metadata(&target).ok().map(|m| m.permissions());
    replace(&target, &new, mode)?;
    Ok(true)
}

/// Whether a statement of `css` is `@import` of `file`, quoted or in `url()`.
fn imports(css: &str, file: &str) -> bool {
    css.split([';', '\n']).any(|statement| {
        let Some(rest) = statement.trim().strip_prefix("@import") else {
            return false;
        };
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("url(").unwrap_or(rest);
        let name = rest.trim_matches(|c: char| c.is_whitespace() || "'\")".contains(c));
        name.strip_prefix("./").unwrap_or(name) == file
    })
}

/// The user's own settings, from before the export first ran.
#[derive(Debug, PartialEq)]
pub struct Originals {
    pub gtk_theme: Option<String>,
    pub icon_theme: Option<String>,
    pub kde_scheme: Option<String>,
}

/// Saves `o` and the two `colors.css` files; `Ok(false)` if originals are saved already.
pub fn save_originals(p: &Paths, o: &Originals) -> io::Result<bool> {
    let saved = p.state.join(SAVED);
    if saved.try_exists()? {
        return Ok(false);
    }
    let mut json = json!({
        "gtk_theme": o.gtk_theme,
        "icon_theme": o.icon_theme,
        "kde_scheme": o.kde_scheme,
    });
    for (gtk, copy, link) in COPIES {
        let colors = p.config.join(gtk).join("colors.css");
        let copy = p.state.join(copy);
        // An error here means no link; `read` reports anything worse.
        if let Ok(target) = fs::read_link(&colors) {
            let target = target.into_os_string().into_string().map_err(|_| {
                io::Error::other(format!("{}: link target is not UTF-8", colors.display()))
            })?;
            json[link] = target.into();
            remove(&copy)?;
        } else {
            match read(&colors)? {
                Some(bytes) => replace(&copy, &bytes, None)?,
                None => remove(&copy)?,
            }
        }
    }
    // Last, so that a failed copy above is tried again instead of counting as saved.
    replace(&saved, json.to_string().as_bytes(), None)?;
    Ok(true)
}

/// The parsed `apps-saved`; `None` if there is none.
fn marker(p: &Paths) -> io::Result<Option<Value>> {
    let Some(bytes) = read(&p.state.join(SAVED))? else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

pub fn saved(p: &Paths) -> Option<Originals> {
    let json = marker(p).ok()??;
    let get = |key: &str| json[key].as_str().map(str::to_owned);
    Some(Originals {
        gtk_theme: get("gtk_theme"),
        icon_theme: get("icon_theme"),
        kde_scheme: get("kde_scheme"),
    })
}

/// Puts the `colors.css` files or links back, and empties `rustop.css` and a `colors.css` the user
/// did not have: the import lines stay, and must find a file. Does nothing if nothing is saved.
/// Tries all three and returns the first error.
pub fn restore_files(p: &Paths) -> io::Result<()> {
    let Some(json) = marker(p)? else {
        return Ok(());
    };
    let empty = |path: &Path| match fs::symlink_metadata(path) {
        Ok(_) => write(path, "").map(drop),
        Err(_) => Ok(()),
    };
    let [three, four] = COPIES.map(|(gtk, copy, link)| {
        let colors = p.config.join(gtk).join("colors.css");
        if let Some(target) = json[link].as_str() {
            return relink(&colors, target);
        }
        match read(&p.state.join(copy))? {
            Some(bytes) => replace(&colors, &bytes, None),
            None => empty(&colors),
        }
    });
    let emptied = empty(&p.config.join("gtk-4.0/rustop.css"));
    three.and(four).and(emptied)
}

pub fn forget(p: &Paths) {
    // The marker goes first: without it the copies are never used.
    for name in [SAVED, COPIES[0].1, COPIES[1].1] {
        if let Err(e) = remove(&p.state.join(name)) {
            eprintln!("themed: not removing {name}: {e}");
            return;
        }
    }
}

/// The value of `key` in the `[General]` group of a `kdeglobals` file.
fn general(path: &Path, key: &str) -> Option<String> {
    let bytes = read(path).ok()??;
    let mut inside = false;
    let mut found = None;
    for line in String::from_utf8_lossy(&bytes).lines() {
        if line.starts_with('[') {
            inside = line.trim_end() == "[General]";
        } else if inside
            && let Some((k, value)) = line.split_once('=')
            && k == key
        {
            found = Some(value.to_owned());
        }
    }
    found.filter(|v| !v.is_empty())
}

/// The id of the user's KDE colour scheme.
pub fn kde_scheme_name(p: &Paths, sha1: &dyn Fn(&Path) -> Option<String>) -> Option<String> {
    let globals = [
        p.config.join("kdeglobals"),
        p.config.join("kdedefaults/kdeglobals"),
    ];
    let find = |key| globals.iter().find_map(|path| general(path, key));
    if let Some(name) = find("ColorScheme") {
        return Some(name);
    }
    let hash = find("ColorSchemeHash")?;
    [
        p.data.join("color-schemes"),
        p.root.join("usr/share/color-schemes"),
    ]
    .iter()
    .filter_map(|folder| fs::read_dir(folder).ok())
    .flat_map(|entries| entries.flatten().map(|e| e.path()))
    .filter(|path| path.extension().is_some_and(|e| e == "colors"))
    .find(|path| sha1(path).as_deref() == Some(hash.as_str()))
    .and_then(|path| Some(path.file_stem()?.to_str()?.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("tf-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn paths(&self) -> Paths {
            Paths {
                config: self.0.join("config"),
                data: self.0.join("data"),
                state: self.0.join("state"),
                root: self.0.join("root"),
            }
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn get(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn originals(theme: &str) -> Originals {
        Originals {
            gtk_theme: Some(theme.into()),
            icon_theme: None,
            kde_scheme: Some("BreezeDark".into()),
        }
    }

    #[test]
    fn write_reports_change_and_leaves_same_content_alone() {
        let t = Temp::new("write");
        let path = t.0.join("a/b/colors.css");
        assert!(write(&path, "x").unwrap());
        let old = std::time::SystemTime::UNIX_EPOCH;
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(!write(&path, "x").unwrap());
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), old);
        assert_eq!(get(&path), "x");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn write_replaces_a_link_and_keeps_its_target() {
        let t = Temp::new("write-link");
        let (link, target) = (t.0.join("colors.css"), t.0.join("elsewhere.css"));
        // The same text too: the link itself has to go.
        for new in ["new", "old"] {
            let _ = fs::remove_file(&link);
            put(&target, "old");
            symlink("elsewhere.css", &link).unwrap();
            assert!(write(&link, new).unwrap());
            assert!(fs::symlink_metadata(&link).unwrap().is_file());
            assert_eq!((get(&link), get(&target)), (new.into(), "old".into()));
        }
    }

    #[test]
    fn import_adds_one_line_and_keeps_the_rest() {
        let t = Temp::new("import");
        let css = t.0.join("gtk.css");
        put(&css, "@import 'colors.css';\n.x{color:red}");
        assert!(import(&css, "rustop.css").unwrap());
        let want = "@import 'rustop.css';\n@import 'colors.css';\n.x{color:red}";
        assert_eq!(get(&css), want);
        assert!(!import(&css, "rustop.css").unwrap());
        assert_eq!(get(&css), want);

        let fresh = t.0.join("new/gtk.css");
        assert!(import(&fresh, "colors.css").unwrap());
        assert_eq!(get(&fresh), "@import 'colors.css';\n");
    }

    #[test]
    fn import_knows_other_spellings() {
        let t = Temp::new("spellings");
        let css = t.0.join("gtk.css");
        for text in [
            "@import \"colors.css\";\n",
            "@import url(\"colors.css\");\n",
            "@import  'colors.css' ;\n",
            "@import url(colors.css);\n",
            ".a{} \n@import 'a.css'; @import './colors.css';\n",
        ] {
            put(&css, text);
            assert!(!import(&css, "colors.css").unwrap(), "{text}");
            assert_eq!(get(&css), text);
        }
        for text in [
            "/* @import 'colors.css'; */\n",
            "@import 'my-colors.css';\n",
        ] {
            put(&css, text);
            assert!(import(&css, "colors.css").unwrap(), "{text}");
        }
    }

    #[test]
    fn import_writes_through_a_link() {
        let t = Temp::new("import-link");
        let (link, real) = (t.0.join("gtk.css"), t.0.join("real.css"));
        // The second round has a link whose target is not there yet.
        for before in [Some(".x{}"), None] {
            let _ = fs::remove_file(&link);
            let _ = fs::remove_file(&real);
            if let Some(text) = before {
                put(&real, text);
            }
            symlink("real.css", &link).unwrap();
            assert!(import(&link, "colors.css").unwrap());
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert!(get(&real).starts_with("@import 'colors.css';\n"));
        }
    }

    #[test]
    fn originals_are_saved_once() {
        let t = Temp::new("once");
        let p = t.paths();
        assert_eq!(saved(&p), None);
        put(&p.config.join("gtk-3.0/colors.css"), "three");
        put(&p.config.join("gtk-4.0/colors.css"), "four");
        assert!(save_originals(&p, &originals("Materia")).unwrap());
        put(&p.config.join("gtk-3.0/colors.css"), "later");
        assert!(!save_originals(&p, &originals("Breeze")).unwrap());
        assert_eq!(saved(&p), Some(originals("Materia")));
        assert_eq!(get(&p.state.join("apps-saved-gtk3.css")), "three");
        forget(&p);
        assert_eq!(saved(&p), None);
        assert_eq!(fs::read_dir(&p.state).unwrap().count(), 0);
    }

    #[test]
    fn restore_files_puts_back_and_empties() {
        let t = Temp::new("restore");
        let p = t.paths();
        let three = p.config.join("gtk-3.0/colors.css");
        let four = p.config.join("gtk-4.0/colors.css");
        let adw = p.config.join("gtk-4.0/rustop.css");
        put(&three, "mine");
        // With nothing saved, the user's file must survive.
        restore_files(&p).unwrap();
        assert_eq!(get(&three), "mine");

        save_originals(&p, &originals("Materia")).unwrap();
        write(&three, "ours").unwrap();
        write(&four, "ours").unwrap();
        write(&adw, "ours").unwrap();
        restore_files(&p).unwrap();
        assert_eq!(get(&three), "mine");
        // Not removed: `gtk.css` still imports it.
        assert_eq!(get(&four), "");
        assert_eq!(get(&adw), "");
    }

    #[test]
    fn restore_files_makes_no_new_files() {
        let t = Temp::new("restore-none");
        let p = t.paths();
        save_originals(&p, &originals("Materia")).unwrap();
        restore_files(&p).unwrap();
        assert!(!p.config.exists());
    }

    #[test]
    fn restore_files_puts_back_both_folders() {
        let t = Temp::new("restore-both");
        let p = t.paths();
        let three = p.config.join("gtk-3.0/colors.css");
        let four = p.config.join("gtk-4.0/colors.css");
        put(&three, "three");
        put(&four, "four");
        save_originals(&p, &originals("Materia")).unwrap();
        write(&three, "ours").unwrap();
        write(&four, "ours").unwrap();
        restore_files(&p).unwrap();
        assert_eq!((get(&three), get(&four)), ("three".into(), "four".into()));
    }

    #[test]
    fn one_failing_folder_does_not_stop_the_restore() {
        let t = Temp::new("restore-fail");
        let p = t.paths();
        let three = p.config.join("gtk-3.0/colors.css");
        let four = p.config.join("gtk-4.0/colors.css");
        let adw = p.config.join("gtk-4.0/rustop.css");
        put(&three, "three");
        put(&four, "four");
        save_originals(&p, &originals("Materia")).unwrap();
        write(&four, "ours").unwrap();
        write(&adw, "ours").unwrap();
        fs::remove_file(&three).unwrap();
        fs::create_dir(&three).unwrap();
        assert!(restore_files(&p).is_err());
        assert_eq!((get(&four), get(&adw)), ("four".into(), String::new()));
    }

    #[test]
    fn restore_files_puts_links_back() {
        let t = Temp::new("restore-link");
        let p = t.paths();
        let three = p.config.join("gtk-3.0/colors.css");
        let four = p.config.join("gtk-4.0/colors.css");
        let target = t.0.join("dotfiles/colors.css");
        put(&target, "theirs");
        fs::create_dir_all(three.parent().unwrap()).unwrap();
        fs::create_dir_all(four.parent().unwrap()).unwrap();
        symlink(&target, &three).unwrap();
        symlink("gone.css", &four).unwrap();

        save_originals(&p, &originals("Materia")).unwrap();
        assert!(!p.state.join("apps-saved-gtk3.css").exists());
        write(&three, "ours").unwrap();
        write(&four, "ours").unwrap();
        assert_eq!(get(&target), "theirs");
        // Twice: a retry finds the links already back.
        for _ in 0..2 {
            restore_files(&p).unwrap();
            assert_eq!(fs::read_link(&three).unwrap(), target);
            assert_eq!(fs::read_link(&four).unwrap(), Path::new("gone.css"));
            assert_eq!(get(&target), "theirs");
            assert!(!four.with_file_name("gone.css").exists());
        }
        assert_eq!(saved(&p), Some(originals("Materia")));
    }

    #[test]
    fn a_failed_copy_leaves_nothing_marked_saved() {
        let t = Temp::new("failed");
        let p = t.paths();
        // A folder where a file belongs cannot be read.
        fs::create_dir_all(p.config.join("gtk-4.0/colors.css")).unwrap();
        assert!(save_originals(&p, &originals("Materia")).is_err());
        assert_eq!(saved(&p), None);
    }

    #[test]
    fn kde_scheme_name_in_order() {
        let t = Temp::new("kde");
        let p = t.paths();
        let sha1 = |path: &Path| fs::read_to_string(path).ok();
        assert_eq!(kde_scheme_name(&p, &sha1), None);

        put(&p.root.join("usr/share/color-schemes/Sys.colors"), "abc");
        put(&p.data.join("color-schemes/Other.colors"), "zzz");
        let globals = p.config.join("kdeglobals");
        put(
            &globals,
            "[KDE]\nColorScheme=No\n[General]\nColorSchemeHash=abc\n",
        );
        assert_eq!(kde_scheme_name(&p, &sha1).as_deref(), Some("Sys"));
        put(&p.data.join("color-schemes/Mine.colors"), "abc");
        assert_eq!(kde_scheme_name(&p, &sha1).as_deref(), Some("Mine"));

        put(
            &p.config.join("kdedefaults/kdeglobals"),
            "[General]\nColorScheme=Default\n",
        );
        assert_eq!(kde_scheme_name(&p, &sha1).as_deref(), Some("Default"));

        put(&globals, "[General]\nColorScheme=User\n[Icons]\nTheme=x\n");
        assert_eq!(kde_scheme_name(&p, &sha1).as_deref(), Some("User"));
    }

    #[test]
    fn folders_come_from_the_variables_or_home() {
        let v = |s: &str| Some(OsString::from(s));
        let both = |a: &str, b: &str| Some((PathBuf::from(a), PathBuf::from(b)));
        assert_eq!(folders(None, None, None), None);
        assert_eq!(folders(v(""), v(""), v("")), None);
        assert_eq!(folders(v("/c"), None, None), None);
        assert_eq!(folders(v("/c"), v("/d"), None), both("/c", "/d"));
        assert_eq!(
            folders(v(""), None, v("/h")),
            both("/h/.config", "/h/.local/share")
        );
    }
}
