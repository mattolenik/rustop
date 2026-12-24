//! The folders programs keep their files in, by the XDG rules: a variable that is unset or
//! not an absolute path counts as unset. And writing a file there safely.

use std::io;
use std::path::{Path, PathBuf};

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute())
}

fn under_home(var: &str, folder: &str) -> PathBuf {
    env_dir(var).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(folder))
}

/// `$XDG_RUNTIME_DIR`, or `/tmp`: sockets and lock files.
pub fn runtime_dir() -> PathBuf {
    env_dir("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into())
}

/// `$XDG_STATE_HOME`, or `~/.local/state`.
pub fn state_dir() -> PathBuf {
    under_home("XDG_STATE_HOME", ".local/state")
}

/// `$XDG_CONFIG_HOME`, or `~/.config`.
pub fn config_dir() -> PathBuf {
    under_home("XDG_CONFIG_HOME", ".config")
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
pub fn data_dir() -> PathBuf {
    under_home("XDG_DATA_HOME", ".local/share")
}

/// The sway config lines that system-settings' Windows page writes (space between windows,
/// corner radius), for sway's config to include and for programs that draw to match.
pub fn windows_conf() -> PathBuf {
    config_dir().join("system-settings/windows.conf")
}

/// Replaces `path` by writing a temporary file beside it and renaming that, so a reader
/// never sees half a file; creates the folder if needed.
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let done = std::fs::write(&temp, contents).and_then(|()| std::fs::rename(&temp, path));
    if done.is_err() {
        _ = std::fs::remove_file(&temp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_replaces_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("rustop-common-dirs-{}", std::process::id()));
        let path = dir.join("sub/file");
        write_atomic(&path, "one").unwrap();
        write_atomic(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(std::fs::read_dir(dir.join("sub")).unwrap().count(), 1);
        // A folder in the way: the write fails and the temporary file is removed.
        assert!(write_atomic(&dir.join("sub"), "x").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
