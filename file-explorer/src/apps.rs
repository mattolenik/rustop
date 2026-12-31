//! The applications for a type of file, starting one, and the terminal. All of it blocks: call it on
//! a thread of its own, not on the window's nor the worker's, whose listings would wait for it.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use rustop_common::icons::{app_dirs, app_name, icon_name};

/// How long `gio` gets.
const LIMIT: Duration = Duration::from_secs(5);

/// Desktop ids, as `org.kde.kate.desktop`; `others` without the default.
#[derive(Debug, PartialEq, Default)]
pub struct Apps {
    pub default: Option<String>,
    pub others: Vec<String>,
}

/// Reads what `gio mime <type>` prints in English.
pub fn parse_gio_mime(output: &str) -> Apps {
    let mut apps = Apps::default();
    for line in output.lines() {
        if let Some(id) = line.strip_prefix('\t') {
            // Most are listed as registered and as recommended.
            if apps.default.as_deref() != Some(id) && !apps.others.iter().any(|other| other == id) {
                apps.others.push(id.into());
            }
        } else if let Some((_, id)) = line.strip_prefix("Default application for ").and_then(|rest| rest.split_once(": ")) {
            apps.default = Some(id.into());
        }
    }
    apps
}

/// None at all, too, if `gio` is not there or fails.
pub fn apps_for(mime: &str) -> Apps {
    parse_gio_mime(&rustop_common::run(&["gio", "mime", mime], LIMIT).unwrap_or_default())
}

/// Starts an application, a desktop id, with these files. Their paths must be absolute: `gio` keeps the `--` as a
/// file of its own before one that starts with a `-`.
pub fn launch(app: &str, paths: &[PathBuf]) -> Result<(), String> {
    let file = entry_of(app, &app_dirs()).ok_or_else(|| format!("{app} is not installed"))?;
    if !started(&launch_argv(&file, paths))? {
        return Err(format!("{} could not be started", look_up(app).map_or(app.into(), |(name, _)| name)));
    }
    Ok(())
}

/// Opens a file as `gio` sees fit: for a desktop without a session bus, and so without a portal.
pub fn open(path: &Path) -> Result<(), String> {
    let opened = started(&["gio".into(), "open".into(), path.into()])?;
    if opened { Ok(()) } else { Err(format!("“{}” could not be opened", path.file_name().unwrap_or_default().display())) }
}

/// Whether a `gio` that starts something succeeded. It ends as soon as the application has started: one that takes
/// longer is not known to have failed.
fn started(argv: &[OsString]) -> Result<bool, String> {
    Ok(start(argv, &rustop_common::home_dir())?.recv_timeout(LIMIT) != Ok(false))
}

/// The name of an application, a desktop id, and its icon's.
pub fn look_up(app: &str) -> Option<(String, Option<String>)> {
    let entry = std::fs::read(entry_of(app, &app_dirs())?).ok()?;
    let entry = String::from_utf8_lossy(&entry);
    Some((app_name(&entry)?, icon_name(&entry)))
}

/// The file of a desktop id, by its name alone: `icons::find_desktop` also takes other capitals and a window's class, another application's.
// shortcut: an entry in a folder below `applications` (`wine-Programs-x.desktop`) is not found; look for its `-` as `/` if one is wanted.
fn entry_of(app: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let name = format!("{}.desktop", app.strip_suffix(".desktop").unwrap_or(app));
    dirs.iter().map(|dir| dir.join(&name)).find(|file| file.is_file())
}

fn launch_argv(file: &Path, paths: &[PathBuf]) -> Vec<OsString> {
    let paths = paths.iter().map(|path| path.as_os_str());
    ["gio".as_ref(), "launch".as_ref(), file.as_os_str(), "--".as_ref()].into_iter().chain(paths).map(OsStr::to_owned).collect()
}

/// Makes an application, a desktop id, the one files of this type open with.
pub fn set_default(mime: &str, app: &str) -> Result<(), String> {
    rustop_common::run(&default_argv(mime, app), LIMIT).map(drop)
}

fn default_argv<'a>(mime: &'a str, app: &'a str) -> [&'a str; 4] {
    ["gio", "mime", mime, app]
}

/// The terminal's command: the setting, `$TERMINAL`, or the first of those known that is installed.
pub fn terminal(setting: &str, env: &dyn Fn(&str) -> Option<String>, installed: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    // shortcut: split at spaces, so no argument can hold one; read quotes if a setting needs it.
    let words = |command: &str| Some(command.split_whitespace().map(String::from).collect::<Vec<_>>()).filter(|words| !words.is_empty());
    let there = |words: &Vec<String>| installed(&words[0]);
    let known = ["xdg-terminal-exec", "ghostty", "alacritty", "foot", "kitty"];
    words(setting).or_else(|| words(&env("TERMINAL")?).filter(there)).or_else(|| known.into_iter().filter_map(words).find(there))
}

/// Opens the terminal in a folder. `setting` is the user's command for it, or empty.
pub fn open_terminal(folder: &Path, setting: &str) -> Result<(), String> {
    let argv = terminal(setting, &|name| std::env::var(name).ok(), &installed).ok_or("No terminal was found: name one in the settings")?;
    start(&argv.into_iter().map(OsString::from).collect::<Vec<_>>(), folder).map(drop)
}

/// Whether it is a program, by its path or on `PATH`.
pub fn installed(program: &str) -> bool {
    let is_program = |path: PathBuf| path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|dir| is_program(dir.join(program)))
}

/// Starts a program that outlives this one. When it ends, what comes says whether it succeeded.
fn start(argv: &[OsString], folder: &Path) -> Result<Receiver<bool>, String> {
    let mut command = Command::new(&argv[0]);
    // A group of its own: Ctrl+C in the terminal this was started from is not for it.
    command.args(&argv[1..]).current_dir(folder).process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let (Some(path), Some(home)) = (std::env::var_os("PATH"), std::env::var_os("HOME")) {
        rustop_common::launch_env(&mut command, &path, home.as_ref());
    }
    let mut child = command.spawn().map_err(|e| format!("{} in {}: {e}", argv[0].display(), folder.display()))?;
    let (tx, ended) = channel();
    std::thread::spawn(move || tx.send(child.wait().is_ok_and(|status| status.success())));
    Ok(ended)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn parses_gio_mime() {
        // As gio 2.90 prints it.
        let text = "Default application for “text/plain”: micro.desktop\n\
            Registered applications:\n\tmicro.desktop\n\torg.kde.kate.desktop\n\tvim.desktop\n\
            Recommended applications:\n\tmicro.desktop\n\torg.kde.kate.desktop\n\torg.kde.kwrite.desktop\n";
        let others = ids(&["org.kde.kate.desktop", "vim.desktop", "org.kde.kwrite.desktop"]);
        assert_eq!(parse_gio_mime(text), Apps { default: Some("micro.desktop".into()), others });
        assert_eq!(parse_gio_mime("No default applications for “application/x-nonexistent-type”\n"), Apps::default());
        assert_eq!(parse_gio_mime(""), Apps::default());
    }

    #[test]
    fn the_terminal_in_order() {
        let pick = |setting: &str, var: Option<&str>, there: &[&str]| terminal(setting, &|name| var.filter(|_| name == "TERMINAL").map(Into::into), &|program| there.contains(&program));
        let all = ["mine", "xdg-terminal-exec", "ghostty", "alacritty", "foot", "kitty"];
        // The setting also when it is not there: that is then said, not passed over.
        assert_eq!(pick(" my-term  --new ", Some("mine"), &all), Some(ids(&["my-term", "--new"])));
        assert_eq!(pick(" ", Some("mine -x"), &all), Some(ids(&["mine", "-x"])));
        for rest in 1..all.len() {
            assert_eq!(pick("", Some("mine"), &all[rest..]), Some(ids(&[all[rest]])));
            assert_eq!(pick("", Some(""), &all[rest..]), Some(ids(&[all[rest]])));
            assert_eq!(pick("", None, &all[rest..]), Some(ids(&[all[rest]])));
        }
        assert_eq!(pick("", None, &[]), None);
    }

    #[test]
    fn the_commands() {
        let argv = launch_argv("/usr/share/applications/x.desktop".as_ref(), &["/a b".into(), OsStr::from_bytes(b"/\xff\n%").into()]);
        let expected: [&[u8]; 6] = [b"gio", b"launch", b"/usr/share/applications/x.desktop", b"--", b"/a b", b"/\xff\n%"];
        assert_eq!(argv, expected.map(OsStr::from_bytes));
        assert_eq!(default_argv("text/plain", "x.desktop"), ["gio", "mime", "text/plain", "x.desktop"]);
    }

    #[test]
    fn an_id_is_a_files_name_not_a_windows_class() {
        let dir = std::env::temp_dir().join(format!("file-explorer-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("org.x.One.desktop"), "[Desktop Entry]\nName=One\nStartupWMClass=two\n").unwrap();
        let dirs = [dir.clone()];
        assert_eq!(entry_of("org.x.One.desktop", &dirs), Some(dir.join("org.x.One.desktop")));
        assert_eq!(entry_of("two.desktop", &dirs), None);
        // Two that differ in capitals are two applications, whichever is listed first.
        for name in ["Foo.desktop", "foo.desktop"] {
            std::fs::write(dir.join(name), "[Desktop Entry]\n").unwrap();
        }
        for name in ["Foo.desktop", "foo.desktop"] {
            assert_eq!(entry_of(name, &dirs), Some(dir.join(name)));
        }
        assert_eq!(entry_of("FOO.desktop", &dirs), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_program_started() {
        let run = |argv: &[&str]| start(&argv.iter().map(OsString::from).collect::<Vec<_>>(), Path::new("/")).map(|ended| ended.recv_timeout(LIMIT));
        assert_eq!(run(&["true"]), Ok(Ok(true)));
        assert_eq!(run(&["false"]), Ok(Ok(false)));
        // In the folder it is given.
        assert_eq!(run(&["sh", "-c", "[ \"$(pwd -P)\" = / ]"]), Ok(Ok(true)));
        assert!(run(&["no-such-program-xyz"]).unwrap_err().contains("no-such-program-xyz"));
        assert_eq!(launch("no-such-app-xyz.desktop", &[]), Err("no-such-app-xyz.desktop is not installed".into()));
    }

    #[test]
    fn a_program_on_the_path() {
        assert!(installed("sh") && installed("/bin/sh"));
        assert!(!installed("no-such-program-xyz") && !installed("/etc/passwd") && !installed("/etc"));
    }
}
