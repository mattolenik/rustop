//! Handing a call over to the real program, for what `rustop-dialog` cannot or should not answer.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

/// The first executable called `name` on `path` that is not one of ours: not in `skip_dirs`,
/// and not resolving to `this_exe`.
pub fn find(name: &str, path: &OsStr, skip_dirs: &[PathBuf], this_exe: &Path) -> Option<PathBuf> {
    let real = |p: &Path| p.canonicalize().ok();
    let skip: Vec<PathBuf> = skip_dirs.iter().filter_map(|d| real(d)).collect();
    let this_exe = real(this_exe);
    std::env::split_paths(path)
        // An empty entry is the current folder.
        .filter(|dir| !dir.as_os_str().is_empty() && !real(dir).is_some_and(|d| skip.contains(&d)))
        .map(|dir| dir.join(name))
        .find(|file| file.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) && real(file) != this_exe)
}

/// In the environment of what a call was handed over to.
const MARK: &str = "RUSTOP_DIALOG_HANDED_OVER";

/// Refuses a second hand-over: a wrapper on PATH that starts us again would go on for ever.
fn once(mark: Option<&OsStr>) -> std::io::Result<()> {
    match mark {
        Some(_) => Err(std::io::Error::other(format!("handed over once already ({MARK} is set)"))),
        None => Ok(()),
    }
}

/// `find` with the real PATH, `~/.local/bin/rustop` and `<this exe's folder>/rustop`, then exec.
/// Returns only on failure; `NotFound` if there is no such program. Only `once`.
pub fn exec(name: &str, args: &[OsString]) -> std::io::Error {
    if let Err(e) = once(std::env::var_os(MARK).as_deref()) {
        return e;
    }
    let this_exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return e,
    };
    let home = std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/bin/rustop"));
    let beside = this_exe.parent().map(|dir| dir.join("rustop"));
    let skip: Vec<PathBuf> = home.into_iter().chain(beside).collect();
    match std::env::var_os("PATH").and_then(|path| find(name, &path, &skip, &this_exe)) {
        Some(program) => std::process::Command::new(program).args(args).env(MARK, "1").exec(),
        None => std::io::ErrorKind::NotFound.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn a_call_is_handed_over_once() {
        assert!(once(None).is_ok());
        assert!(once(Some(OsStr::new("1"))).unwrap_err().to_string().contains(MARK));
    }

    #[test]
    fn skips_ourselves_and_the_shims() {
        let root = std::env::temp_dir().join(format!("rustop-dialog-handover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let [a, shims, b, plain, dir] = ["a", "shims", "b", "plain", "dir"].map(|d| root.join(d));
        for d in [&a, &shims, &b, &plain, &dir.join("zenity")] {
            fs::create_dir_all(d).unwrap();
        }
        let executable = |path: &Path, mode| {
            fs::write(path, "").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        let this_exe = root.join("this-exe");
        executable(&this_exe, 0o755);
        executable(&shims.join("zenity"), 0o755);
        executable(&b.join("zenity"), 0o755);
        executable(&plain.join("zenity"), 0o644);
        symlink(&this_exe, a.join("zenity")).unwrap();
        // A link to the shims' folder is the shims' folder.
        symlink(&shims, root.join("linked")).unwrap();
        // The empty entry is the current folder.
        let path = std::env::join_paths([Path::new(""), &shims, &root.join("linked"), &a, &plain, &dir, &b]).unwrap();
        assert_eq!(find("zenity", &path, std::slice::from_ref(&shims), &this_exe), Some(b.join("zenity")));
        assert_eq!(find("qarma", &path, &[shims], &this_exe), None);
        fs::remove_dir_all(&root).unwrap();
    }
}
