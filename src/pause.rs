//! "Off while an app is fullscreen": two flag files shared with the statusbar, which does the watching.
use std::io;
use std::path::{Path, PathBuf};

pub fn dir() -> PathBuf {
    crate::sunsetr::env_dir("XDG_STATE_HOME", ".local/state").join("brightness-panel")
}

/// The toggle: `pause-fullscreen` exists when it is ticked.
pub fn enabled(dir: &Path) -> bool {
    dir.join("pause-fullscreen").exists()
}

pub fn set_enabled(dir: &Path, on: bool) -> io::Result<()> {
    let flag = dir.join("pause-fullscreen");
    if on {
        std::fs::create_dir_all(dir)?;
        return std::fs::write(flag, "");
    }
    match std::fs::remove_file(flag) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A name that is safe to hand to `sunsetr preset`.
pub fn valid_preset(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Ends a pause: removes `paused` and returns the preset to switch back to, unless the mode was
/// changed meanwhile (`active` is no longer "day") or the saved name is not usable.
pub fn take_restore(dir: &Path, active: &str) -> Option<String> {
    let paused = dir.join("paused");
    let saved = std::fs::read_to_string(&paused).ok()?;
    let _ = std::fs::remove_file(&paused);
    let saved = saved.trim();
    (active == "day" && saved != "day" && valid_preset(saved)).then(|| saved.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("brightness-panel-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn toggle_file_round_trip() {
        let d = tmp("toggle");
        assert!(!enabled(&d));
        set_enabled(&d, true).unwrap();
        assert!(enabled(&d));
        set_enabled(&d, false).unwrap();
        assert!(!enabled(&d));
        set_enabled(&d, false).unwrap(); // already off
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn valid_preset_names() {
        assert!(valid_preset("warm"));
        assert!(!valid_preset(""));
        assert!(!valid_preset("a b"));
        assert!(!valid_preset("../x"));
        assert!(!valid_preset(&"a".repeat(65)));
    }

    #[test]
    fn take_restore_rules() {
        let d = tmp("restore");
        std::fs::create_dir_all(&d).unwrap();
        let paused = d.join("paused");
        let case = |saved: &str, active: &str| {
            std::fs::write(&paused, saved).unwrap();
            let r = take_restore(&d, active);
            assert!(!paused.exists(), "paused is removed either way");
            r
        };
        assert_eq!(case("warm\n", "day"), Some("warm".into()));
        assert_eq!(case("default", "warm"), None); // the mode was changed meanwhile
        assert_eq!(case("day", "day"), None);
        assert_eq!(case("", "day"), None);
        assert_eq!(case("rm -rf", "day"), None);
        assert_eq!(take_restore(&d, "day"), None); // no file
        std::fs::remove_dir_all(&d).unwrap();
    }
}
