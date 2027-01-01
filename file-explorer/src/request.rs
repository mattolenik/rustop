//! What another launch or program asked to be shown, looked at on the disk. It blocks: call it on a worker.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustop_common::dialog::files::absolute;

use crate::entry::{self, Entry};
use crate::ipc::Request;
use crate::names::one_line;

/// So many tabs at the most are opened at once.
pub const MOST: usize = 20;

/// What is to be shown.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// The folders, each with what is to be selected in it.
    pub folders: Vec<(PathBuf, Vec<PathBuf>)>,
    /// The items whose properties are asked for.
    pub items: Vec<Entry>,
    /// What was not there, and what was too much.
    pub news: Option<String>,
}

/// Said when `more` folders than `MOST` were asked for.
pub fn too_many(more: usize) -> Option<String> {
    (more > 0).then(|| format!("{MOST} folders are shown, {} more are not", crate::names::count(more as u64)))
}

/// What was not there: the first by its name, and how many.
fn lost(lost: &[(PathBuf, io::Error)]) -> Option<String> {
    let (path, error) = lost.first()?;
    let name = one_line(path.file_name().unwrap_or(path.as_os_str()));
    Some(match lost.len() - 1 {
        0 if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => format!("“{name}” is not there"),
        0 => format!("“{name}” can't be shown: {error}"),
        more => format!("“{name}” and {} more can't be shown", crate::names::count(more as u64)),
    })
}

/// A folder is shown itself if it was to be opened; anything else is shown in the folder it is in. Nothing is opened
/// or read: a path can be a pipe.
pub fn look(request: Request) -> Found {
    let (paths, open, properties) = match request {
        Request::Open(paths) => (paths, true, false),
        Request::Select(paths) => (paths, false, false),
        Request::Properties(paths) => (paths, false, true),
    };
    let mut found = Found::default();
    let (mut seen, mut places, mut missing) = (HashSet::new(), HashMap::new(), Vec::new());
    for path in paths.iter().map(|path| absolute(path)) {
        if !seen.insert(path.clone()) {
            continue;
        }
        // The link itself is there, wherever it leads.
        let folder = open && path.is_dir();
        if let Err(e) = path.symlink_metadata() {
            missing.push((path, e));
            continue;
        }
        if properties {
            found.items.extend(entry::read_itself(&path));
        }
        // `/` is in no folder.
        let (place, item) = match path.parent().filter(|_| !folder) {
            Some(parent) => (parent.to_owned(), Some(path)),
            None => (path, None),
        };
        let next = places.len();
        let at = *places.entry(place.clone()).or_insert(next);
        if at == found.folders.len() && at < MOST {
            found.folders.push((place, Vec::new()));
        }
        if let Some((_, items)) = found.folders.get_mut(at) {
            items.extend(item);
        }
    }
    let news: Vec<String> = [lost(&missing), too_many(places.len().saturating_sub(MOST))].into_iter().flatten().collect();
    found.news = (!news.is_empty()).then(|| news.join(" · "));
    found
}

/// This program, to be started for a window of its own with these arguments.
fn window(exe: &Path, args: Vec<OsString>) -> Vec<OsString> {
    // Installed anew while it runs, what it was started from is gone, and what is there now is the new one.
    let exe = exe.to_str().and_then(|exe| exe.strip_suffix(" (deleted)")).map_or(exe, Path::new);
    [exe.into(), "--new-window".into()].into_iter().chain(args).collect()
}

/// What a window of its own is started with to show what was asked for.
fn args(request: Request) -> Vec<OsString> {
    let (select, paths) = match request {
        Request::Open(paths) => (false, paths),
        // (Nothing on the command line asks for properties: what they are of is at least shown.)
        Request::Select(paths) | Request::Properties(paths) => (true, paths),
    };
    select.then(|| "--select".into()).into_iter().chain(paths.into_iter().map(PathBuf::into_os_string)).collect()
}

/// Starts another window, which outlives this one.
pub fn new_window(place: Option<PathBuf>) -> Result<(), String> {
    start(place.map(PathBuf::into_os_string).into_iter().collect())
}

/// The same for what was asked of this one, which is closing.
pub fn pass_on(request: Request) -> Result<(), String> {
    start(args(request))
}

fn start(args: Vec<OsString>) -> Result<(), String> {
    let failed = |e: io::Error| format!("A new window can't be opened: {e}");
    let argv = window(&std::env::current_exe().map_err(failed)?, args);
    let mut command = Command::new(&argv[0]);
    // A group of its own: Ctrl+C in the terminal this was started from is not for it.
    command.args(&argv[1..]).process_group(0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(failed)?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    /// `a/` (`x`, `y`, `pipe`, `broken`, a link to nowhere) and `b/`.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("file-explorer-request-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        ["x", "y"].iter().for_each(|file| fs::write(dir.join("a").join(file), "").unwrap());
        assert!(Command::new("mkfifo").arg(dir.join("a/pipe")).status().unwrap().success());
        symlink("nowhere", dir.join("a/broken")).unwrap();
        dir
    }

    #[test]
    fn what_each_path_comes_to() {
        let dir = folder("each");
        let at = |paths: &[&str]| paths.iter().map(|path| dir.join(path)).collect::<Vec<_>>();
        let (a, b) = (dir.join("a"), dir.join("b"));
        let odd = at(&["b", "a/x", "a/pipe", "b/../a/broken", "a/x", "a"]);
        // A folder is opened, and what is none is selected in its own.
        assert_eq!(look(Request::Open(odd.clone())), Found { folders: vec![(b.clone(), vec![]), (a.clone(), at(&["a/x", "a/pipe", "a/broken"]))], ..Found::default() });
        // Selected, a folder is an item too.
        let selected = look(Request::Select(odd.clone()));
        assert_eq!(selected.folders, [(dir.clone(), at(&["b", "a"])), (a.clone(), at(&["a/x", "a/pipe", "a/broken"]))]);
        assert!(selected.items.is_empty());
        let properties = look(Request::Properties(odd));
        assert_eq!((properties.folders, properties.items.len()), (selected.folders, 5));
        assert_eq!(look(Request::Select(vec!["/".into()])).folders, [("/".into(), vec![])]);
        assert_eq!(look(Request::Open(vec![])), Found::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_is_missing_is_said() {
        let dir = folder("missing");
        let news = |paths: &[&str]| look(Request::Open(paths.iter().map(|path| dir.join(path)).collect()));
        assert_eq!(news(&["no\npe"]), Found { news: Some("“no pe” is not there".into()), ..Found::default() });
        assert_eq!(news(&["a/x/y"]).news.unwrap(), "“y” is not there");
        let some = news(&["nope", "b", "a/neither"]);
        assert_eq!((some.folders.len(), some.news.unwrap().as_str()), (1, "“nope” and 1 more can't be shown"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn at_most_twenty_folders() {
        let dir = folder("many");
        let folders: Vec<PathBuf> = (0..MOST + 3).map(|n| dir.join(format!("{n}"))).collect();
        for folder in &folders {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join("x"), "").unwrap();
        }
        let found = look(Request::Open(folders.clone()));
        assert_eq!((found.folders.len(), found.news.unwrap().as_str()), (MOST, "20 folders are shown, 3 more are not"));
        // What is in those shown is selected, wherever it comes among them.
        let mut items: Vec<PathBuf> = folders.iter().map(|folder| folder.join("x")).collect();
        fs::write(dir.join("0/y"), "").unwrap();
        items.push(dir.join("0/y"));
        let found = look(Request::Select(items));
        assert_eq!((found.folders.len(), &found.folders[0]), (MOST, &(dir.join("0"), vec![dir.join("0/x"), dir.join("0/y")])));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn another_window_is_this_program_s() {
        let argv = |exe: &str, args: Vec<OsString>| window(exe.as_ref(), args).join(" ".as_ref());
        assert_eq!(argv("/bin/file-explorer", vec!["/a b".into()]), "/bin/file-explorer --new-window /a b");
        assert_eq!(argv("/bin/file-explorer (deleted)", vec![]), "/bin/file-explorer --new-window");
        // What was asked of one that closes.
        let paths = || vec!["/a".into(), "/b c".into()];
        assert_eq!(argv("fe", args(Request::Open(paths()))), "fe --new-window /a /b c");
        assert_eq!(argv("fe", args(Request::Select(paths()))), "fe --new-window --select /a /b c");
        assert_eq!(argv("fe", args(Request::Properties(paths()))), "fe --new-window --select /a /b c");
    }
}
