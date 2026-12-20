//! Preferences in `$XDG_CONFIG_HOME/woodhouse/woodhouse.ini`, read once when the
//! daemon starts.
use crate::clipboard::Limits;
use std::path::{Path, PathBuf};

const DEFAULT: &str = "# Woodhouse preferences. Restart to apply: pkill -f 'woodhouse daemon'\n\n\
# Recently opened apps listed first, above a divider, on an empty search (0 lists none).\n\
recent_items_count = 6\n\n\
# Clipboard history: how many entries to keep (pinned ones count but are never dropped; 0 turns\n\
# recording off), and for how many days.\n\
clipboard_max_items = 200\n\
clipboard_days = 30\n\n\
# Snippets: type a name, Enter copies its text (\\n is a new line).\n\
[snippets]\n\
# shrug = ¯\\_(ツ)_/¯\n";

#[derive(Debug, PartialEq)]
pub struct Config {
    pub recent_items_count: usize,
    pub clipboard: Limits,
    /// `[snippets]`: name, then the text Enter copies.
    pub snippets: Vec<(String, String)>,
}

impl Default for Config {
    fn default() -> Config {
        Config { recent_items_count: 6, clipboard: Limits { max_items: 200, days: 30 }, snippets: Vec::new() }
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
    match std::fs::read(path) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let wrote = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(path, DEFAULT));
            if let Err(e) = wrote {
                eprintln!("woodhouse: {}: {e}", path.display());
            }
            Config::default()
        }
        Err(e) => {
            eprintln!("woodhouse: {}: {e}", path.display());
            // An unread limit must not delete history.
            Config { clipboard: Limits { max_items: usize::MAX, days: u64::MAX }, ..Config::default() }
        }
    }
}

/// Keys outside a section; unknown keys and bad values are reported and skipped.
pub fn parse(text: &str) -> Config {
    let mut c = Config::default();
    // Values as written: no quote stripping, and `\` kept (so `¯\_(ツ)_/¯` survives); only a
    // snippet's `\n` is turned into a newline.
    let mut section = "";
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim();
            continue;
        }
        let Some((k, v)) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) else {
            eprintln!("woodhouse: woodhouse.ini:{}: not key = value: {line}", i + 1);
            continue;
        };
        match (section, k) {
            ("snippets", _) => c.snippets.push((k.to_string(), v.replace("\\n", "\n"))),
            ("", "recent_items_count") => match v.parse() {
                Ok(n) => c.recent_items_count = n,
                Err(_) => eprintln!("woodhouse: woodhouse.ini: recent_items_count: not a count: {v}"),
            },
            ("", "clipboard_max_items") => match v.parse() {
                Ok(n) => c.clipboard.max_items = n,
                Err(_) => eprintln!("woodhouse: woodhouse.ini: clipboard_max_items: not a count: {v}"),
            },
            ("", "clipboard_days") => match v.parse() {
                Ok(n) => c.clipboard.days = n,
                Err(_) => eprintln!("woodhouse: woodhouse.ini: clipboard_days: not a count: {v}"),
            },
            ("", _) => eprintln!("woodhouse: woodhouse.ini: unknown key {k}"),
            _ => {}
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
    fn non_utf8_byte_keeps_the_rest() {
        let p = std::env::temp_dir().join(format!("woodhouse-cfg-{}.ini", std::process::id()));
        std::fs::write(&p, b"clipboard_days = 365\n[snippets]\nsig = caf\xe9\n").unwrap();
        let c = load(&p);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(c.clipboard.days, 365);
        assert_eq!(c.snippets.len(), 1);
        assert_eq!(c.snippets[0].0, "sig");
    }

    #[test]
    fn clipboard_keys_parse() {
        let c = parse("clipboard_max_items = 50\nclipboard_days = 7\n");
        assert_eq!(c.clipboard, Limits { max_items: 50, days: 7 });
        assert_eq!(Config::default().clipboard, Limits { max_items: 200, days: 30 });
        assert_eq!(parse("clipboard_days = soon\n").clipboard, Config::default().clipboard);
    }

    #[test]
    fn snippets_section_parses() {
        let c = parse("recent_items_count = 3\n[snippets]\nsig = Matt\\nSent from my desk\nshrug = ¯\\_(ツ)_/¯\nquote = \"as is\"\n");
        assert_eq!(c.recent_items_count, 3);
        assert_eq!(c.snippets, [
            ("sig".to_string(), "Matt\nSent from my desk".to_string()),
            ("shrug".to_string(), "¯\\_(ツ)_/¯".to_string()),
            ("quote".to_string(), "\"as is\"".to_string()),
        ]);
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

    #[test]
    fn bad_line_keeps_the_rest() {
        let c = parse("clipboard_days = 365\r\n[snippets]\r\nsig = Matt\r\neq = a=b\r\nbogus\r\n");
        assert_eq!(c.clipboard.days, 365);
        assert_eq!(c.snippets, [("sig".to_string(), "Matt".to_string()), ("eq".into(), "a=b".into())]);
    }

    #[test]
    fn unreadable_file_never_prunes() {
        let d = std::env::temp_dir().join(format!("woodhouse-config-dir-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(load(&d).clipboard, Limits { max_items: usize::MAX, days: u64::MAX }); // a dir: read fails
        let _ = std::fs::remove_dir_all(&d);
    }
}
