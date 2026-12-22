//! Desktop entry index: parse and scan `.desktop` files.
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub generic: Option<String>,
    pub comment: Option<String>,
    pub keywords: Vec<String>,
    pub exec: String,
    pub icon: Option<String>,
    pub terminal: bool,
    pub path: Option<PathBuf>,
    pub wm_class: Option<String>,
}

pub fn parse(id: &str, text: &str) -> Option<App> {
    let mut in_entry = false;
    let mut kv = std::collections::HashMap::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some((k, v)) = line.split_once('=') {
            kv.entry(k.trim()).or_insert_with(|| v.trim());
        }
    }
    let get = |k: &str| kv.get(k).copied().filter(|v| !v.is_empty());
    let list = |k: &str| -> Vec<String> {
        get(k).map_or_else(Vec::new, |v| v.split(';').filter(|s| !s.is_empty()).map(String::from).collect())
    };
    let flag = |k: &str| get(k) == Some("true");
    if get("Type").is_some_and(|t| t != "Application") || flag("NoDisplay") || flag("Hidden") {
        return None;
    }
    if get("OnlyShowIn").is_some() && !list("OnlyShowIn").iter().any(|s| s == "sway") {
        return None;
    }
    if list("NotShowIn").iter().any(|s| s == "sway") {
        return None;
    }
    let own = |k: &str| get(k).map(String::from);
    Some(App {
        id: id.into(),
        name: own("Name")?,
        generic: own("GenericName"),
        comment: own("Comment"),
        keywords: list("Keywords"),
        exec: own("Exec")?,
        icon: own("Icon"),
        terminal: flag("Terminal"),
        path: get("Path").map(PathBuf::from),
        wm_class: own("StartupWMClass"),
    })
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<App>, seen: &mut HashSet<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        // file_type doesn't follow symlinks: a symlinked dir could loop forever.
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            walk(root, &p, out, seen);
        } else if p.extension().is_some_and(|x| x == "desktop") {
            let Ok(rel) = p.strip_prefix(root) else { continue };
            let id = rel.to_string_lossy().replace('/', "-");
            if seen.contains(&id) {
                continue;
            }
            let Ok(bytes) = fs::read(&p) else { continue };
            if let Some(app) = parse(&id, &String::from_utf8_lossy(&bytes)) {
                out.push(app);
            }
            // Hidden/NoDisplay entries still shadow the same id in later dirs.
            seen.insert(id);
        }
    }
}

pub fn scan(dirs: &[PathBuf]) -> Vec<App> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for d in dirs {
        walk(d, d, &mut out, &mut seen);
    }
    out.sort_by_cached_key(|a| a.name.to_lowercase());
    out
}

pub fn app_dirs() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let home = env("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let sys = env("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(sys.split(':').filter(|s| !s.is_empty()).map(PathBuf::from))
        .map(|d| d.join("applications"))
        .collect()
}

/// shortcut: desktop-spec quoting is treated as shell quoting, correct for the entries on this machine; implement the spec's escape rules if an entry breaks.
pub fn command_line(app: &App) -> String {
    let mut out = String::new();
    let mut chars = app.exec.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
        } else if chars.next() == Some('%') {
            out.push('%');
        }
    }
    let out = out.trim().to_string();
    if app.terminal { format!("ghostty -e {out}") } else { out }
}

pub fn steam_game(exec: &str) -> Option<&str> {
    let id = exec.split("steam://rungameid/").nth(1)?;
    let id = id.split_whitespace().next()?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Tree(PathBuf);
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn tree(tag: &str) -> Tree {
        let t = std::env::temp_dir().join(format!("wh-apps-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        fs::create_dir_all(&t).unwrap();
        Tree(t)
    }

    #[test]
    fn parses_basic_entry() {
        let a = parse(
            "x.desktop",
            "[Desktop Entry]\nType=Application\nName=X\nGenericName=Gx\nComment=C\nKeywords=a;b;\nExec=x %U\nIcon=xi\nTerminal=true\nPath=/tmp\nStartupWMClass=XX\n",
        )
        .unwrap();
        assert_eq!(a.id, "x.desktop");
        assert_eq!(a.name, "X");
        assert_eq!(a.generic.as_deref(), Some("Gx"));
        assert_eq!(a.comment.as_deref(), Some("C"));
        assert_eq!(a.keywords, ["a", "b"]);
        assert_eq!(a.exec, "x %U");
        assert_eq!(a.icon.as_deref(), Some("xi"));
        assert!(a.terminal);
        assert_eq!(a.path, Some(PathBuf::from("/tmp")));
        assert_eq!(a.wm_class.as_deref(), Some("XX"));
    }

    #[test]
    fn ignores_action_groups() {
        let a = parse("a", "[Desktop Entry]\nName=A\nExec=a\n[Desktop Action new]\nName=B\nExec=b").unwrap();
        assert_eq!((a.name.as_str(), a.exec.as_str()), ("A", "a"));
    }

    #[test]
    fn localized_keys_ignored() {
        assert_eq!(parse("a", "[Desktop Entry]\nName[de]=X\nExec=a"), None);
    }

    #[test]
    fn hidden_entries_skipped() {
        for extra in ["NoDisplay=true", "Hidden=true", "OnlyShowIn=GNOME;", "NotShowIn=sway;", "Type=Link"] {
            let t = format!("[Desktop Entry]\nName=A\nExec=a\n{extra}");
            assert_eq!(parse("a", &t), None, "{extra}");
        }
        assert!(parse("a", "[Desktop Entry]\nName=A\nExec=a\nOnlyShowIn=GNOME;sway;").is_some());
    }

    fn cl(exec: &str, terminal: bool) -> String {
        let t = format!("[Desktop Entry]\nName=A\nExec={exec}\nTerminal={terminal}");
        command_line(&parse("a", &t).unwrap())
    }

    #[test]
    fn field_codes_stripped() {
        assert_eq!(cl("firefox %u", false), "firefox");
        assert_eq!(cl("app --x=%%y %F", false), "app --x=%y");
        assert_eq!(cl("\"/opt/my app/run\" %f", false), "\"/opt/my app/run\"");
    }

    #[test]
    fn terminal_wrapped() {
        assert_eq!(cl("htop", true), "ghostty -e htop");
    }

    #[test]
    fn steam_game_id() {
        assert_eq!(steam_game("steam steam://rungameid/1062090"), Some("1062090"));
        assert_eq!(steam_game("firefox"), None);
    }

    #[test]
    fn user_dir_overrides_system() {
        let t = tree("ovr");
        let (d0, d1) = (t.0.join("0"), t.0.join("1"));
        fs::create_dir_all(&d0).unwrap();
        fs::create_dir_all(&d1).unwrap();
        fs::write(d0.join("a.desktop"), "[Desktop Entry]\nName=User\nExec=a").unwrap();
        fs::write(d1.join("a.desktop"), "[Desktop Entry]\nName=System\nExec=a").unwrap();
        let apps = scan(&[d0, d1]);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "User");
    }

    #[test]
    fn subdir_id_and_bad_utf8() {
        let t = tree("sub");
        fs::create_dir_all(t.0.join("kde")).unwrap();
        let mut bytes = b"[Desktop Entry]\nName=K\nExec=k\nComment=bad ".to_vec();
        bytes.extend([0xff, 0xfe]);
        fs::write(t.0.join("kde/x.desktop"), bytes).unwrap();
        let apps = scan(std::slice::from_ref(&t.0));
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].id, "kde-x.desktop");
        assert!(apps[0].comment.is_some());
    }

    #[test]
    fn symlinked_dir_loop_is_not_followed() {
        let t = tree("loop");
        fs::create_dir_all(t.0.join("sub")).unwrap();
        fs::write(t.0.join("sub/a.desktop"), "[Desktop Entry]\nName=A\nExec=a").unwrap();
        std::os::unix::fs::symlink(&t.0, t.0.join("sub/loop")).unwrap();
        let apps = scan(std::slice::from_ref(&t.0));
        assert_eq!(apps.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["sub-a.desktop"]);
    }

    #[test]
    #[ignore]
    fn live_scan() {
        let apps = scan(&app_dirs());
        println!("{} apps", apps.len());
        assert!(apps.len() > 50);
        assert!(apps.iter().any(|a| a.id == "firefox.desktop"));
    }
}
