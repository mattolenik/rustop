//! The file chooser: a call's options as a dialog, and the answer as the call's reply.

use super::uri::from_bytes;
use super::{Options, Reply, accepted, cancelled, failed, option};
use crate::request::{Answer, Dialog, Files, FilesMode, Filter, How, Kind, Value};
use crate::text::without_mnemonic;
use rustop_common::dialog::files::places::{mime_globs, to_uri};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use zbus::zvariant;

const GLOB: u32 = 0;
const MIME: u32 = 1;

/// A filter in the caller's form: its name, and globs and MIME types.
type Given = (String, Vec<(u32, String)>);

pub fn open_request(title: &str, options: &Options, globs2: &str) -> Dialog {
    let on = |key| option(options, key).unwrap_or(false);
    let (mode, default) = match (on("directory"), on("multiple")) {
        (false, false) => (FilesMode::Open, "Open"),
        (false, true) => (FilesMode::OpenMany, "Open"),
        (true, false) => (FilesMode::Folder, "Select Folder"),
        (true, true) => (FilesMode::Folders, "Select Folder"),
    };
    dialog(or(title, default), with_filters(Files { mode, folder: folder(options), ..Default::default() }, options, globs2), options)
}

pub fn save_request(title: &str, options: &Options, globs2: &str) -> Dialog {
    let mut files = Files { mode: FilesMode::Save, folder: folder(options), ..Default::default() };
    files.name = option(options, "current_name").filter(|name: &String| !name.is_empty()).map(OsString::from);
    // The file that is being saved again says more than a suggestion.
    let current = option(options, "current_file").and_then(from_bytes).map(PathBuf::from);
    if let Some((folder, name)) = current.as_deref().and_then(|file| Some((file.parent()?, file.file_name()?))) {
        (files.folder, files.name) = (Some(folder.into()), Some(name.into()));
    }
    dialog(or(title, "Save As"), with_filters(files, options, globs2), options)
}

/// Asks for a folder. The title is the only text of a file dialog, so it has the files' names.
pub fn save_files_request(title: &str, options: &Options) -> Dialog {
    let names: Vec<_> = names(options).unwrap_or_default().iter().map(|name| name.to_string_lossy().into_owned()).collect();
    let title = format!("{}: {}", or(title, "Select Folder"), names.join(", "));
    dialog(&title, Files { mode: FilesMode::Folder, folder: folder(options), accept: Some("Save".into()), ..Default::default() }, options)
}

/// The names SaveFiles is about; None unless each is one that a folder can have, as `../x` is not.
pub fn names(options: &Options) -> Option<Vec<OsString>> {
    let names: Vec<Vec<u8>> = option(options, "files")?;
    let plain = |name: &OsString| Path::new(name).file_name() == Some(name);
    let names: Vec<_> = names.into_iter().map(|name| from_bytes(name).filter(plain)).collect::<Option<_>>()?;
    (!names.is_empty()).then_some(names)
}

/// Takes the filters without any pattern out of `options`, so that an answer's index counts the same
/// filters as the dialog's. A `current_filter` without a list becomes the list.
pub fn drop_empty_filters(options: &mut Options, globs2: &str) {
    let mut filters: Vec<Given> = option(options, "filters").unwrap_or_default();
    if filters.is_empty() {
        filters.extend(option::<Given>(options, "current_filter"));
    }
    filters.retain(|filter| !patterns(filter, globs2).is_empty());
    if let Ok(filters) = zvariant::Value::from(filters).try_into() {
        options.insert("filters".into(), filters);
    }
}

/// Whether the filters can only be understood with the system's table of MIME types.
pub fn has_mime_types(options: &Options) -> bool {
    let filters: Vec<Given> = option(options, "filters").unwrap_or_default();
    filters.into_iter().chain(option::<Given>(options, "current_filter")).any(|(_, rules)| rules.iter().any(|(kind, _)| *kind == MIME))
}

/// `options` are those of the call after `drop_empty_filters`.
pub fn files_reply(answer: &Answer, options: &Options, save_files: bool) -> Reply {
    if answer.how != How::Ok {
        return cancelled();
    }
    let Value::Files { paths, filter } = &answer.value else { return failed() };
    let Some(first) = paths.first() else { return failed() };
    let mut results = Vec::new();
    if save_files {
        let Some(names) = names(options) else { return failed() };
        let mut files = Vec::new();
        for name in names {
            files.push(unused(first, &name, &files));
        }
        results.push(("uris", uris(&files)));
    } else {
        results.push(("uris", uris(paths)));
        let filters: Vec<Given> = option(options, "filters").unwrap_or_default();
        if let Some(filter) = filters.into_iter().nth(*filter) {
            results.push(("current_filter", filter.into()));
        }
    }
    accepted(results)
}

fn uris(paths: &[PathBuf]) -> zvariant::Value<'static> {
    paths.iter().map(|path| to_uri(path)).collect::<Vec<_>>().into()
}

/// `name` in `folder`, as `name (1)` if that is there or one of `others`: the user has only seen the
/// folder, and was not asked about replacing a file.
fn unused(folder: &Path, name: &OsStr, others: &[PathBuf]) -> PathBuf {
    let numbered = |n: u32| {
        let path = Path::new(name);
        let mut name = path.file_stem().unwrap_or(name).to_owned();
        name.push(format!(" ({n})"));
        if let Some(extension) = path.extension() {
            name.push(".");
            name.push(extension);
        }
        folder.join(name)
    };
    let free = |path: &PathBuf| path.symlink_metadata().is_err() && !others.contains(path);
    std::iter::once(folder.join(name)).chain((1..).map(numbered)).find(free).unwrap_or_else(|| folder.join(name))
}

fn or<'a>(title: &'a str, default: &'a str) -> &'a str {
    if title.is_empty() { default } else { title }
}

fn folder(options: &Options) -> Option<PathBuf> {
    option(options, "current_folder").and_then(from_bytes).map(PathBuf::from)
}

fn patterns((_, rules): &Given, globs2: &str) -> Vec<String> {
    let of = |(kind, pattern): &(u32, String)| match *kind {
        GLOB => vec![pattern.clone()],
        MIME => mime_globs(globs2, pattern),
        _ => Vec::new(),
    };
    rules.iter().flat_map(of).collect()
}

fn with_filters(files: Files, options: &Options, globs2: &str) -> Files {
    let mut options = options.clone();
    drop_empty_filters(&mut options, globs2);
    let filters: Vec<Given> = option(&options, "filters").unwrap_or_default();
    let current: Option<Given> = option(&options, "current_filter");
    Files {
        filter: filters.iter().position(|filter| Some(filter) == current.as_ref()).unwrap_or(0),
        filters: filters.iter().map(|filter| Filter { name: filter.0.clone(), patterns: patterns(filter, globs2) }).collect(),
        ..files
    }
}

fn dialog(title: &str, mut files: Files, options: &Options) -> Dialog {
    if let Some(label) = option::<String>(options, "accept_label").filter(|label| !label.is_empty()) {
        files.accept = Some(without_mnemonic(&label));
    }
    Dialog { title: title.into(), buttons: files.buttons(), default: Some(1), kind: Kind::Files(files), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::super::opts;
    use super::*;
    use crate::request::Button;
    use std::os::unix::ffi::OsStringExt;
    use zbus::zvariant::Value as Variant;

    const GLOBS: &str = "50:image/png:*.png\n";

    fn files(d: &Dialog) -> &Files {
        let Kind::Files(f) = &d.kind else { panic!() };
        f
    }

    fn given(name: &str, kind: u32, pattern: &str) -> Given {
        (name.into(), vec![(kind, pattern.into())])
    }

    fn uris(reply: &Reply) -> Vec<String> {
        <Vec<String>>::try_from(reply.1["uris"].clone()).unwrap()
    }

    fn picked(paths: &[&str], filter: usize) -> Answer {
        Answer { how: How::Ok, dont_again: false, value: Value::Files { paths: paths.iter().map(PathBuf::from).collect(), filter } }
    }

    #[test]
    fn open_file_request() {
        let g = GLOBS;
        let filters = Variant::from(vec![("Pictures".to_string(), vec![(0u32, "*.jpg".to_string()), (1u32, "image/png".to_string())])]);
        let d = open_request("Pick", &opts(&[("multiple", true.into()), ("accept_label", "_Send".into()), ("filters", filters),
            ("current_folder", Variant::from(b"/tmp/x\0".to_vec()))]), g);
        assert_eq!(d.title, "Pick");
        assert_eq!(d.buttons.last().unwrap(), &Button { label: "Send".into(), how: How::Ok });
        assert_eq!(d.default, Some(1));
        let f = files(&d);
        assert_eq!((f.mode.clone(), f.folder.clone()), (FilesMode::OpenMany, Some("/tmp/x".into())));
        assert_eq!(f.filters, [Filter { name: "Pictures".into(), patterns: vec!["*.jpg".into(), "*.png".into()] }]);
        assert_eq!(open_request("", &opts(&[("directory", true.into())]), g).title, "Select Folder");
        // An option of the wrong type is as good as none.
        assert_eq!(open_request("", &opts(&[("multiple", "yes".into()), ("filters", 3.into())]), g), open_request("", &opts(&[]), g));
    }

    #[test]
    fn save_file_request() {
        let d = save_request("", &opts(&[("current_name", "a.txt".into()), ("current_folder", Variant::from(b"/tmp\0".to_vec()))]), "");
        assert_eq!((d.title.as_str(), d.buttons[1].label.as_str()), ("Save As", "Save"));
        assert_eq!((files(&d).folder.clone(), files(&d).name.clone()), (Some("/tmp".into()), Some("a.txt".into())));
        let d = save_request("", &opts(&[("current_name", "a.txt".into()), ("current_file", Variant::from(b"/srv/\xff\0".to_vec()))]), "");
        assert_eq!((files(&d).folder.clone(), files(&d).name.clone()), (Some("/srv".into()), Some(OsString::from_vec(vec![0xff]))));
    }

    #[test]
    fn save_files_asks_for_a_folder() {
        let names = |names: &[&[u8]]| opts(&[("files", Variant::from(names.iter().map(|n| n.to_vec()).collect::<Vec<_>>()))]);
        let d = save_files_request("", &names(&[b"one.txt\0", b"two.txt\0"]));
        assert_eq!((d.title.as_str(), d.buttons[1].label.as_str()), ("Select Folder: one.txt, two.txt", "Save"));
        assert_eq!(files(&d).mode, FilesMode::Folder);
        // Nothing outside the folder the user chose.
        for bad in [&b"../x\0"[..], b"/etc/x\0", b"..\0", b"a/b\0", b"a/\0", b"\0"] {
            let o = names(&[b"ok\0", bad]);
            assert_eq!(super::names(&o), None);
            assert_eq!(files_reply(&picked(&["/dst"], 0), &o, true).0, 2);
        }
        assert_eq!(super::names(&opts(&[])), None);
    }

    #[test]
    fn save_files_replaces_nothing() {
        let dir = std::env::temp_dir().join(format!("rustop-dialog-portal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "").unwrap();
        let got = [("a.txt", vec![]), ("b", vec![dir.join("b"), dir.join("b (1)")]), ("c", vec![])].map(|(name, others)| unused(&dir, name.as_ref(), &others));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, ["a (1).txt", "b (2)", "c"].map(|name| dir.join(name)));
    }

    #[test]
    fn the_filter_answered_is_the_callers() {
        let (none, png, all) = (given("None", MIME, "x/y"), given("PNG", MIME, "image/png"), given("All", GLOB, "*"));
        let list = Variant::from(vec![none.clone(), png.clone(), all.clone()]);
        let mut o = opts(&[("filters", list), ("current_filter", all.clone().into())]);
        assert!(has_mime_types(&o));
        let d = open_request("", &o, GLOBS);
        assert_eq!(files(&d).filters.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["PNG", "All"]);
        assert_eq!(files(&d).filter, 1);
        drop_empty_filters(&mut o, GLOBS);
        let answered = |o: &Options, i| files_reply(&picked(&["/a"], i), o, false).1.get("current_filter").map(|f| Given::try_from(f.clone()).unwrap());
        assert_eq!((answered(&o, 0), answered(&o, 1), answered(&o, 2)), (Some(png), Some(all.clone()), None));
        // Without the table nothing is left of it.
        let mut o = opts(&[("filters", Variant::from(vec![none]))]);
        assert!(files(&open_request("", &o, "")).filters.is_empty());
        drop_empty_filters(&mut o, "");
        assert_eq!(answered(&o, 0), None);
        // A current filter on its own is the only one.
        let mut o = opts(&[("current_filter", all.clone().into())]);
        assert!(!has_mime_types(&o));
        assert_eq!(files(&open_request("", &o, "")).filters.len(), 1);
        drop_empty_filters(&mut o, "");
        assert_eq!(answered(&o, 0), Some(all));
    }

    #[test]
    fn replies() {
        let o = opts(&[]);
        let ok = picked(&["/a b"], 0);
        let reply = files_reply(&ok, &o, false);
        assert_eq!(reply.0, 0);
        assert_eq!(uris(&reply), ["file:///a%20b"]);
        assert_eq!(files_reply(&Answer { how: How::Cancel, ..ok.clone() }, &o, false).0, 1);
        assert_eq!(files_reply(&Answer { how: How::Closed, ..ok.clone() }, &o, false).0, 1);
        assert_eq!(files_reply(&Answer { value: Value::None, ..ok.clone() }, &o, false).0, 2);
        assert_eq!(files_reply(&picked(&[], 0), &o, false).0, 2);
        // SaveFiles: the folder joined with each name
        let s = opts(&[("files", Variant::from(vec![b"one.txt\0".to_vec(), b"two.txt\0".to_vec()]))]);
        assert_eq!(uris(&files_reply(&picked(&["/dst"], 0), &s, true)), ["file:///dst/one.txt", "file:///dst/two.txt"]);
    }
}
