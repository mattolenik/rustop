//! The environment of a program rustop starts on the user's behalf: it finds rustop's dialog
//! shims (`zenity`, `kdialog`, `qarma`) first, and GTK 3 asks the portal for its file chooser.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Looked for on every call: it appears when rustop-dialog is installed.
fn shims(home: &Path) -> Option<PathBuf> {
    let dir = home.join(".local/bin/rustop");
    dir.is_dir().then_some(dir)
}

/// `~/.local/bin/rustop` first in `path` (once, and only if that folder exists).
pub fn shim_path(path: &OsStr, home: &Path) -> OsString {
    let Some(dir) = shims(home) else { return path.to_owned() };
    // An empty PATH splits into one empty entry, which would mean the current folder.
    let rest = std::env::split_paths(path).filter(|p| !path.is_empty() && *p != dir);
    std::env::join_paths(std::iter::once(dir.clone()).chain(rest)).unwrap_or_else(|_| path.to_owned())
}

/// For a program rustop starts on the user's behalf: PATH with the shims first, and GTK_USE_PORTAL=1.
/// `path` is the PATH the caller would have given it. Without the shims, `cmd` is left alone.
pub fn launch_env(cmd: &mut Command, path: &OsStr, home: &Path) {
    if shims(home).is_some() {
        cmd.env("PATH", shim_path(path, home)).env("GTK_USE_PORTAL", "1");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    /// An empty home, and one with the shims' folder.
    fn homes(tag: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("rustop-common-launch-{tag}-{}", std::process::id()));
        let (with, without) = (root.join("with"), root.join("without"));
        std::fs::create_dir_all(with.join(".local/bin/rustop")).unwrap();
        std::fs::create_dir_all(&without).unwrap();
        (with, without)
    }

    #[test]
    fn shims_first_once_and_only_if_there() {
        let (with, without) = homes("path");
        let w = with.display();
        assert_eq!(shim_path("/usr/bin:/bin".as_ref(), &with), format!("{w}/.local/bin/rustop:/usr/bin:/bin").as_str());
        let already = format!("/usr/bin:{w}/.local/bin/rustop");
        assert_eq!(shim_path(already.as_ref(), &with), format!("{w}/.local/bin/rustop:/usr/bin").as_str());
        assert_eq!(shim_path("/usr/bin".as_ref(), &without), "/usr/bin");
        assert_eq!(shim_path("".as_ref(), &with), format!("{w}/.local/bin/rustop").as_str());
        let odd = shim_path(OsStr::from_bytes(b"/\xff:/bin"), &with);
        assert!(odd.as_bytes().ends_with(b"/.local/bin/rustop:/\xff:/bin"));
        std::fs::remove_dir_all(with.parent().unwrap()).unwrap();
    }

    #[test]
    fn launch_env_sets_both() {
        let (with, without) = homes("env");
        let mut c = Command::new("true");
        launch_env(&mut c, "/usr/bin".as_ref(), &without);
        assert_eq!(c.get_envs().count(), 0);
        launch_env(&mut c, "/usr/bin".as_ref(), &with);
        let env: Vec<_> = c.get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect();
        assert!(env.contains(&("GTK_USE_PORTAL".into(), Some("1".into()))));
        let path = format!("{}/.local/bin/rustop:/usr/bin", with.display());
        assert!(env.contains(&("PATH".into(), Some(path.into()))));
        std::fs::remove_dir_all(with.parent().unwrap()).unwrap();
    }
}
