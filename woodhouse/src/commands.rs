//! Index of executables on `$PATH`, for the launcher's command mode.
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// PATH entries in order, de-duplicated, with `~/.local/bin` first if absent.
pub fn path_dirs(path: &str, home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for d in path.split(':').filter(|d| !d.is_empty()).map(PathBuf::from) {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    let local = home.join(".local/bin");
    if !out.contains(&local) {
        out.insert(0, local);
    }
    out
}

/// Sorted names of files (or symlinks to files) in `dir` with any execute bit.
pub fn scan_dir(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Per-directory command names, in PATH order.
#[derive(Default)]
pub struct Commands {
    dirs: Vec<(PathBuf, Vec<String>)>,
}

impl Commands {
    /// Replaces one directory's list, keeping its position (new dirs go last).
    pub fn set_dir(&mut self, dir: PathBuf, names: Vec<String>) {
        match self.dirs.iter_mut().find(|(d, _)| *d == dir) {
            Some(slot) => slot.1 = names,
            None => self.dirs.push((dir, names)),
        }
    }

    /// Unique names starting with `q`, shortest first then alphabetical.
    pub fn prefix(&self, q: &str, limit: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut hits: Vec<&String> = self
            .dirs
            .iter()
            .flat_map(|(_, names)| names)
            .filter(|n| n.starts_with(q) && seen.insert(n.as_str()))
            .collect();
        hits.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        hits.into_iter().take(limit).cloned().collect()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.dirs.iter().any(|(_, names)| names.iter().any(|n| n == name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn local_bin_prepended() {
        let got = path_dirs("/usr/bin:/bin:/usr/bin", Path::new("/h"));
        assert_eq!(got, ["/h/.local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    }

    #[test]
    fn local_bin_keeps_path_position() {
        let got = path_dirs("/usr/bin:/h/.local/bin", Path::new("/h"));
        assert_eq!(got, ["/usr/bin", "/h/.local/bin"].map(PathBuf::from));
    }

    #[test]
    fn scan_only_executables() {
        let d = std::env::temp_dir().join(format!("wh-cmds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("c")).unwrap();
        for (n, mode) in [("a", 0o755), ("b", 0o644)] {
            std::fs::write(d.join(n), "").unwrap();
            std::fs::set_permissions(d.join(n), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let got = scan_dir(&d);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(got, ["a"]);
    }

    fn cmds(lists: &[&[&str]]) -> Commands {
        let mut c = Commands::default();
        for (i, l) in lists.iter().enumerate() {
            c.set_dir(PathBuf::from(format!("/d{i}")), l.iter().map(|s| s.to_string()).collect());
        }
        c
    }

    #[test]
    fn prefix_match_only() {
        let c = cmds(&[&["firefox", "fire", "xfire"]]);
        assert_eq!(c.prefix("fire", 5), ["fire", "firefox"]);
        assert!(c.prefix("fox", 5).is_empty());
        assert!(c.contains("xfire") && !c.contains("fox"));
    }

    #[test]
    fn earlier_dir_dedupes() {
        let c = cmds(&[&["ls"], &["ls", "lsof"]]);
        assert_eq!(c.prefix("ls", 5), ["ls", "lsof"]);
    }
}
