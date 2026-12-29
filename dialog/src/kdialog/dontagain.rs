//! `--dontagain file:entry`: answers kept in a KDE config file, which the real kdialog reads too.

use super::args::{Mode, Options};
use crate::request::How;
use std::io;
use std::path::{Path, PathBuf};

const GROUP: &str = "[Notification Messages]";

/// The file and the entry asked for, if there are exactly the two.
pub fn asked(options: &Options) -> Option<(String, String)> {
    let given = options.value("dontagain")?;
    let parts: Vec<&str> = given.split(':').filter(|part| !part.is_empty()).collect();
    if let [file, entry] = parts[..] { Some((file.into(), entry.into())) } else { None }
}

/// Absolute as given, else in the `config` folder.
pub fn file(name: &str, config: &Path) -> PathBuf {
    config.join(name)
}

/// The answer to keep when the box was ticked.
pub fn kept(mode: Mode, how: &How) -> Option<bool> {
    match (mode, how) {
        (Mode::WarningContinueCancel, how) => (*how == How::Ok).then_some(false),
        (_, How::Cancel) => None,
        // An OK is no Yes: after it the box is not shown, and kdialog answers 1.
        (Mode::YesNo | Mode::YesNoCancel | Mode::WarningYesNo | Mode::WarningYesNoCancel, how) => Some(*how == How::Ok),
        _ => Some(false),
    }
}

/// A key as KConfig writes it.
fn escaped(entry: &str) -> String {
    let last = entry.chars().count().saturating_sub(1);
    let mut key = String::new();
    for (i, c) in entry.chars().enumerate() {
        match c {
            ' ' if i == 0 || i == last => key.push_str("\\s"),
            '\n' => key.push_str("\\n"),
            '\t' => key.push_str("\\t"),
            '\r' => key.push_str("\\r"),
            '\\' => key.push_str("\\\\"),
            '=' | '[' | ']' => key.push_str(&format!("\\x{:02x}", u32::from(c))),
            c => key.push(c),
        }
    }
    key
}

/// The value of `line` if it is the one of `key`, which can have flags: `key[$i]=value`.
fn value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (name, value) = line.split_once('=')?;
    let name = name.split_once("[$").map_or(name, |(name, _)| name);
    (name.trim() == key).then(|| value.trim())
}

/// The numbers and the texts of the group's lines, its header included.
fn group(config: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut inside = false;
    config.split('\n').map(str::trim).enumerate().filter(move |(_, line)| {
        if line.starts_with('[') {
            inside = line.strip_prefix(GROUP).is_some_and(|flags| flags.is_empty() || flags.starts_with("[$"));
        }
        inside
    })
}

/// The stored answer for `entry` in a KDE config text: Some(true) for "true", Some(false) for "false".
pub fn read(config: &str, entry: &str) -> Option<bool> {
    let key = escaped(entry);
    match group(config).filter_map(|(_, line)| value(line, &key)).last()?.to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

/// The config text with `entry=value` set in `[Notification Messages]`, everything else kept.
pub fn write(config: &str, entry: &str, value: bool) -> String {
    let key = escaped(entry);
    let new = format!("{key}={value}");
    let old = group(config).filter(|(_, line)| self::value(line, &key).is_some()).last();
    let end = group(config).filter(|(_, line)| !line.is_empty()).last();
    let mut lines: Vec<&str> = config.split('\n').collect();
    match (old, end) {
        (Some((at, _)), _) => lines[at] = &new,
        (None, Some((at, _))) => lines.insert(at + 1, &new),
        (None, None) => {
            if lines.last() == Some(&"") {
                lines.pop();
            }
            if lines.last().is_some_and(|line| !line.is_empty()) {
                lines.push("");
            }
            lines.extend([GROUP, &new]);
        }
    }
    let mut text = lines.join("\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Sets `entry` in the file. One that is not UTF-8 stays as it is.
pub fn save(file: &Path, entry: &str, value: bool) -> io::Result<()> {
    // A link stays one.
    let file = file.canonicalize().unwrap_or_else(|_| file.into());
    let (config, permissions) = match std::fs::read_to_string(&file) {
        Ok(config) => (config, Some(file.metadata()?.permissions())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Default::default(),
        Err(e) => return Err(e),
    };
    rustop_common::write_atomic(&file, write(&config, entry, value))?;
    permissions.map_or(Ok(()), |permissions| std::fs::set_permissions(&file, permissions))
}
