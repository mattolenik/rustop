//! The path a launch names, and how a second launch hands it to the open window. No egui here.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `file-preview [PATH]`: the picture or folder to show, if any. Made absolute in `cwd`, since
/// the window that takes it over may have another working folder. More arguments are ignored.
pub fn parse(mut args: impl Iterator<Item = OsString>, cwd: &Path) -> Option<PathBuf> {
    args.next().filter(|a| !a.is_empty()).map(|a| cwd.join(a))
}

/// Where a second launch leaves its path.
pub fn file() -> PathBuf {
    rustop_common::runtime_dir().join("file-preview.open")
}

/// The window is already open: leaves it `path`, if there is one, and has sway focus it.
/// A path that was left and not yet read is replaced: the last one asked for is the one shown.
pub fn hand_over(path: Option<&Path>, app_id: &str) {
    if let Some(path) = path
        && let Err(e) = rustop_common::write_atomic(&file(), path.as_os_str().as_bytes())
    {
        eprintln!("file-preview: {e}");
    }
    let focus = format!(r#"[app_id="^{}$"] focus"#, app_id.replace('.', r"\."));
    let _ = rustop_common::run(&["swaymsg", &focus], Duration::from_secs(2));
}

/// The path a second launch left in `file`, once.
pub fn take(file: &Path) -> Option<PathBuf> {
    let path = std::fs::read(file).ok().map(|bytes| PathBuf::from(OsString::from_vec(bytes)));
    let _ = std::fs::remove_file(file);
    path.filter(|p| p.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_in(cwd: &str, args: &[&str]) -> Option<PathBuf> {
        parse(args.iter().map(OsString::from), Path::new(cwd))
    }

    #[test]
    fn the_first_argument_is_the_path_made_absolute() {
        assert_eq!(parse_in("/home/m", &[]), None);
        assert_eq!(parse_in("/home/m", &[""]), None);
        assert_eq!(parse_in("/home/m", &["a.png"]), Some("/home/m/a.png".into()));
        assert_eq!(parse_in("/home/m", &["../pics/"]), Some("/home/m/../pics/".into()));
        assert_eq!(parse_in("/home/m", &["/tmp/b c.png", "ignored.png"]), Some("/tmp/b c.png".into()));
        assert_eq!(parse_in("/home/m", &["-odd name.png"]), Some("/home/m/-odd name.png".into()));
    }

    #[test]
    fn a_request_is_taken_once() {
        let file = std::env::temp_dir().join(format!("file-preview-request-{}", std::process::id()));
        assert_eq!(take(&file), None); // no file
        std::fs::write(&file, "/pics/a b.png").unwrap();
        assert_eq!(take(&file), Some("/pics/a b.png".into()));
        assert_eq!(take(&file), None);
        // Only what `parse` could have made: an absolute path.
        for bad in ["", "relative.png"] {
            std::fs::write(&file, bad).unwrap();
            assert_eq!(take(&file), None, "{bad:?}");
            assert!(!file.exists());
        }
        // A name that is not UTF-8 comes through as it is.
        let odd = PathBuf::from(OsString::from_vec(b"/pics/\xff.png".to_vec()));
        std::fs::write(&file, odd.as_os_str().as_bytes()).unwrap();
        assert_eq!(take(&file), Some(odd));
    }
}
