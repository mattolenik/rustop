//! Preferences in `$XDG_CONFIG_HOME/woodhouse/woodhouse.ini` (parsed by rust-ini), read once
//! when the daemon starts.
use std::path::{Path, PathBuf};

const DEFAULT: &str = "# Woodhouse preferences. Restart to apply: systemctl --user restart woodhouse\n\n\
# Recently opened apps listed above the app list on an empty search (0 hides the section).\n\
recent_items_count = 6\n";

#[derive(Debug, PartialEq)]
pub struct Config {
    pub recent_items_count: usize,
}

impl Default for Config {
    fn default() -> Config {
        Config { recent_items_count: 6 }
    }
}

/// `$XDG_CONFIG_HOME/woodhouse/woodhouse.ini`, else under `~/.config`.
pub fn path() -> PathBuf {
    let var = |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_CONFIG_HOME")
        .or_else(|| var("HOME").map(|h| h.join(".config")))
        .unwrap_or_else(std::env::temp_dir)
        .join("woodhouse/woodhouse.ini")
}

/// Reads the file, writing one with the defaults if there is none.
pub fn load(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let wrote = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(path, DEFAULT));
            if let Err(e) = wrote {
                eprintln!("woodhouse: {}: {e}", path.display());
            }
            Config::default()
        }
        Err(e) => {
            eprintln!("woodhouse: {}: {e}", path.display());
            Config::default()
        }
    }
}

/// Keys outside a section; unknown keys and bad values are reported and skipped.
pub fn parse(text: &str) -> Config {
    let mut c = Config::default();
    let ini = match ini::Ini::load_from_str(text) {
        Ok(ini) => ini,
        Err(e) => {
            eprintln!("woodhouse: woodhouse.ini: {e}");
            return c;
        }
    };
    for (k, v) in ini.general_section().iter() {
        match k {
            "recent_items_count" => match v.parse() {
                Ok(n) => c.recent_items_count = n,
                Err(_) => eprintln!("woodhouse: woodhouse.ini: recent_items_count: not a count: {v}"),
            },
            _ => eprintln!("woodhouse: woodhouse.ini: unknown key {k}"),
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_values_comments_and_sections() {
        assert_eq!(parse("# x\n; y\n  recent_items_count =  10 \n[other]\nrecent_items_count = 3\n").recent_items_count, 10);
        assert_eq!(parse("recent_items_count = -1\nbogus\n"), Config::default());
        assert_eq!(parse(DEFAULT), Config::default());
    }

    #[test]
    fn missing_file_gets_the_defaults_written() {
        let d = std::env::temp_dir().join(format!("woodhouse-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("woodhouse/woodhouse.ini");
        assert_eq!(load(&p), Config::default());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), DEFAULT);
        std::fs::write(&p, "recent_items_count = 2\n").unwrap();
        assert_eq!(load(&p).recent_items_count, 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
