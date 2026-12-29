//! zenity's options: one table, read the way GLib's GOption reads arguments.

use super::Dialect;
use crate::request::Fail;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Calendar,
    Entry,
    Error,
    Info,
    FileSelection,
    List,
    Notification,
    Progress,
    Question,
    Warning,
    Scale,
    TextInfo,
    ColorSelection,
    Password,
    Forms,
    About,
    Version,
}
use Mode::*;

#[derive(Clone, Copy)]
enum Arg {
    /// Chooses the dialog.
    Mode(Mode),
    Flag,
    Str,
    Int,
}

/// The modes that end with "not supported for this dialog"; the others ignore an option not theirs.
#[derive(Clone, Copy)]
enum Refused {
    Never,
    In(&'static [Mode]),
    /// Also without a mode.
    Outside(&'static [Mode]),
}
use Refused::*;

struct Opt {
    group: &'static str,
    /// Unique in the table: options are told apart by it.
    name: &'static str,
    arg: Arg,
    /// `--<group>-<name>` works too.
    alias: bool,
    refused: Refused,
}

const fn opt(group: &'static str, name: &'static str, arg: Arg, refused: Refused) -> Opt {
    Opt { group, name, arg, alias: true, refused }
}

/// Without the alias.
const fn plain(group: &'static str, name: &'static str, arg: Arg, refused: Refused) -> Opt {
    Opt { group, name, arg, alias: false, refused }
}

const fn choice(name: &'static str, mode: Mode) -> Opt {
    opt(name, name, Arg::Mode(mode), Never)
}

/// In zenity's order, which decides the error if there are several: group by group, each with its
/// mode first, and at the end what several groups share.
const OPTIONS: &[Opt] = &[
    opt("general", "title", Arg::Str, Never),
    opt("general", "width", Arg::Int, Never),
    opt("general", "height", Arg::Int, Never),
    opt("general", "timeout", Arg::Int, Never),
    plain("general", "ok-label", Arg::Str, Never),
    opt("general", "extra-button", Arg::Str, Never),
    plain("general", "modal", Arg::Flag, Never),
    opt("general", "app-id", Arg::Str, Never),
    opt("general", "window-icon", Arg::Str, Never),
    opt("general", "icon-name", Arg::Str, Never),
    plain("general", "attach", Arg::Int, Never),
    choice("calendar", Calendar),
    opt("calendar", "day", Arg::Int, Outside(&[Calendar])),
    opt("calendar", "month", Arg::Int, Outside(&[Calendar])),
    opt("calendar", "year", Arg::Int, Outside(&[Calendar])),
    opt("calendar", "date-format", Arg::Str, Outside(&[Calendar])),
    choice("entry", Entry),
    opt("entry", "entry-text", Arg::Str, Outside(&[Entry])),
    opt("entry", "hide-text", Arg::Flag, Outside(&[Entry])),
    choice("error", Error),
    choice("info", Info),
    choice("file-selection", FileSelection),
    opt("file-selection", "directory", Arg::Flag, Outside(&[FileSelection])),
    opt("file-selection", "save", Arg::Flag, Outside(&[FileSelection])),
    opt("file-selection", "file-filter", Arg::Str, Outside(&[FileSelection])),
    opt("file-selection", "confirm-overwrite", Arg::Flag, Never),
    choice("list", List),
    opt("list", "column", Arg::Str, Outside(&[List])),
    opt("list", "checklist", Arg::Flag, Outside(&[List])),
    opt("list", "radiolist", Arg::Flag, Outside(&[List])),
    opt("list", "imagelist", Arg::Flag, Outside(&[List])),
    opt("list", "print-column", Arg::Str, Outside(&[List])),
    opt("list", "hide-column", Arg::Str, Outside(&[List])),
    plain("list", "hide-header", Arg::Flag, Outside(&[List])),
    plain("list", "mid-search", Arg::Flag, Outside(&[List])),
    choice("notification", Notification),
    opt("notification", "listen", Arg::Flag, Outside(&[Notification])),
    plain("notification", "hint", Arg::Str, Never),
    choice("progress", Progress),
    opt("progress", "pulsate", Arg::Flag, Outside(&[Progress])),
    opt("progress", "percentage", Arg::Int, Outside(&[Progress])),
    opt("progress", "auto-close", Arg::Flag, Outside(&[Progress])),
    opt("progress", "auto-kill", Arg::Flag, Outside(&[Progress])),
    opt("progress", "no-cancel", Arg::Flag, Outside(&[Progress])),
    opt("progress", "time-remaining", Arg::Flag, Outside(&[Progress])),
    choice("question", Question),
    plain("question", "default-cancel", Arg::Flag, Never),
    plain("question", "switch", Arg::Flag, Never),
    choice("warning", Warning),
    choice("scale", Scale),
    opt("scale", "value", Arg::Int, Never),
    opt("scale", "min-value", Arg::Int, Never),
    opt("scale", "max-value", Arg::Int, Never),
    opt("scale", "step", Arg::Int, Never),
    opt("scale", "print-partial", Arg::Flag, Never),
    opt("scale", "hide-value", Arg::Flag, Never),
    choice("text-info", TextInfo),
    opt("text-info", "font", Arg::Str, Outside(&[TextInfo])),
    plain("text-info", "checkbox", Arg::Str, Never),
    plain("text-info", "auto-scroll", Arg::Flag, Never),
    choice("color-selection", ColorSelection),
    opt("color-selection", "color", Arg::Str, Outside(&[ColorSelection])),
    opt("color-selection", "show-palette", Arg::Flag, Outside(&[ColorSelection])),
    choice("password", Password),
    opt("password", "username", Arg::Flag, Outside(&[Password])),
    choice("forms", Forms),
    // To zenity this is the alias of a second `--date-format`, which only the alias reaches.
    plain("forms", "forms-date-format", Arg::Str, Outside(&[Forms])),
    opt("forms", "list-values", Arg::Str, Outside(&[Forms])),
    opt("forms", "column-values", Arg::Str, Outside(&[Forms])),
    opt("forms", "combo-values", Arg::Str, Outside(&[Forms])),
    opt("forms", "show-header", Arg::Flag, Outside(&[Forms])),
    opt("forms", "add-entry", Arg::Str, Never),
    opt("forms", "add-password", Arg::Str, Never),
    opt("forms", "add-multiline-entry", Arg::Str, Never),
    opt("forms", "add-calendar", Arg::Str, Never),
    opt("forms", "add-list", Arg::Str, Never),
    opt("forms", "add-combo", Arg::Str, Never),
    opt("misc", "about", Arg::Mode(About), Never),
    opt("misc", "version", Arg::Mode(Version), Never),
    plain("misc", "text", Arg::Str, In(&[About, Version])),
    plain("list", "separator", Arg::Str, Outside(&[List, FileSelection, Forms])),
    plain("list", "multiple", Arg::Flag, Outside(&[FileSelection, List])),
    plain("list", "editable", Arg::Flag, Outside(&[TextInfo, List])),
    plain("text-info", "filename", Arg::Str, Outside(&[FileSelection, TextInfo])),
    plain("general", "cancel-label", Arg::Str, In(&[FileSelection, Error, Warning, Info])),
    // zenity names these two "(null)" in its message.
    plain("text-info", "no-wrap", Arg::Flag, Outside(&[Info, Error, Question, Warning, TextInfo])),
    plain("info", "ellipsize", Arg::Flag, Outside(&[Info, Error, Question, Warning])),
    plain("info", "icon", Arg::Str, Never),
    plain("info", "no-markup", Arg::Flag, Never),
];

/// What only qarma has.
const QARMA: &[Opt] = &[
    plain("general", "pos", Arg::Str, Never),
    plain("general", "popup", Arg::Flag, Never),
    plain("general", "class", Arg::Str, Never),
    plain("general", "name", Arg::Str, Never),
    plain("general", "selectable-labels", Arg::Flag, Never),
    plain("entry", "values", Arg::Str, Never),
    plain("entry", "int", Arg::Int, Never),
    plain("entry", "float", Arg::Str, Never),
    plain("password", "prompt", Arg::Str, Never),
    plain("color-selection", "custom-palette", Arg::Str, Never),
    plain("file-selection", "preview-images", Arg::Int, Never),
    plain("forms", "add-checkbox", Arg::Str, Never),
    plain("forms", "entry-value", Arg::Str, Never),
    plain("forms", "combo-default", Arg::Str, Never),
    plain("forms", "combo-free-entry", Arg::Flag, Never),
    plain("forms", "tooltip", Arg::Str, Never),
];

/// Whether the first mode on the line is one of those that only the real qarma has.
pub fn rarity(args: &[OsString]) -> bool {
    let names = args.iter().map(|arg| arg.to_string_lossy());
    names.filter_map(|arg| arg.strip_prefix("--").map(|long| long.split_once('=').map_or(long, |(name, _)| name).to_owned())).find_map(|name| match name.as_str() {
        "font-selection" | "dzen" => Some(true),
        name => find(Dialect::Qarma, name).filter(|o| matches!(o.arg, Arg::Mode(_))).map(|_| false),
    }).unwrap_or(false)
}

/// What strtol and atoi skip.
pub const SPACE: [char; 6] = [' ', '\t', '\n', '\x0b', '\x0c', '\r'];

fn fail(stderr: impl Into<String>) -> Fail {
    Fail { stderr: stderr.into(), code: 255 }
}

/// zenity's one message for whatever GOption does not accept.
pub fn unavailable() -> Fail {
    fail("This option is not available. Please see --help for all possible usages.\n")
}

/// The options as they were given, in their order.
#[derive(Default)]
pub struct Options {
    given: Vec<(&'static Opt, String)>,
    pub positionals: Vec<String>,
    /// `--filename`'s value, byte for byte.
    pub filename: Option<OsString>,
}

impl Options {
    /// The file with the text to show, unless that is stdin.
    pub fn text_file(&self) -> Option<&Path> {
        self.filename.as_deref().map(Path::new).filter(|file| *file != "/dev/stdin")
    }
    pub fn all(&self, name: &str) -> impl DoubleEndedIterator<Item = &str> {
        self.given.iter().filter(move |(opt, _)| opt.name == name).map(|(_, value)| value.as_str())
    }
    /// Every option's name and value.
    pub fn given(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.given.iter().map(|(opt, value)| (opt.name, value.as_str()))
    }
    pub fn last(&self, name: &str) -> Option<&str> {
        self.all(name).next_back()
    }
    pub fn has(&self, name: &str) -> bool {
        self.last(name).is_some()
    }
    pub fn int(&self, name: &str) -> Option<i32> {
        self.last(name).and_then(int)
    }
}

pub enum Read {
    Help,
    Options(Options),
}

pub fn read(dialect: Dialect, args: &[OsString]) -> Result<Read, Fail> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(given) = args.next() {
        let arg = given.to_string_lossy();
        if arg == "--" {
            options.positionals.extend(args.by_ref().map(|a| a.to_string_lossy().into_owned()));
        } else if let Some(long) = arg.strip_prefix("--") {
            if help(long) {
                return Ok(Read::Help);
            }
            let name = long.split_once('=').map_or(long, |(name, _)| name);
            let value = given.as_bytes().iter().position(|b| *b == b'=').map(|at| OsStr::from_bytes(&given.as_bytes()[at + 1..]));
            let opt = find(dialect, name).ok_or_else(unavailable)?;
            let value = match (opt.arg, value) {
                // `--info=x` is accepted.
                (Arg::Mode(_) | Arg::Flag, _) => OsStr::new(""),
                (_, Some(value)) => value,
                (_, None) => args.next().ok_or_else(unavailable)?,
            };
            if opt.name == "filename" {
                options.filename = Some(value.into());
            }
            let value = value.to_string_lossy().into_owned();
            if matches!(opt.arg, Arg::Int) && int(&value).is_none() {
                return Err(unavailable());
            }
            options.given.push((opt, value));
        } else if arg.starts_with("-h") || arg.starts_with("-?") {
            return Ok(Read::Help);
        } else if arg.len() > 1 && arg.starts_with('-') {
            return Err(unavailable());
        } else {
            options.positionals.push(arg.into_owned());
        }
    }
    Ok(Read::Options(options))
}

fn help(long: &str) -> bool {
    long == "help" || long.strip_prefix("help-").is_some_and(|group| group == "all" || OPTIONS.iter().any(|o| o.group == group))
}

fn find(dialect: Dialect, name: &str) -> Option<&'static Opt> {
    let alias = |o: &&Opt| o.alias && name.strip_prefix(o.group).and_then(|rest| rest.strip_prefix('-')) == Some(o.name);
    let extra = if dialect == Dialect::Qarma { QARMA } else { &[] };
    OPTIONS.iter().chain(extra).find(|o| o.name == name).or_else(|| OPTIONS.iter().find(alias))
}

/// strtol with base 0, and nothing may follow the number.
fn int(s: &str) -> Option<i32> {
    let s = s.trim_start_matches(SPACE);
    let (sign, digits) = s.strip_prefix('-').map_or_else(|| (1, s.strip_prefix('+').unwrap_or(s)), |digits| (-1, digits));
    let (base, digits) = match digits.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &digits[2..]),
        [b'0', _, ..] => (8, &digits[1..]),
        _ => (10, digits),
    };
    // `from_str_radix` would take a second sign.
    if !digits.chars().all(|c| c.is_digit(base)) {
        return None;
    }
    i32::try_from(sign * i64::from_str_radix(digits, base).ok()?).ok()
}

/// The dialog asked for, once every option given goes with it. Deprecated options warn.
pub fn mode(dialect: Dialect, options: &Options, warnings: &mut Vec<String>) -> Result<Mode, Fail> {
    let mut mode = None;
    for opt in OPTIONS {
        let Some(value) = options.last(opt.name) else { continue };
        // Mostly values that are the same to zenity as no option.
        let given = match opt.name {
            "day" | "month" | "year" => int(value) > Some(-1),
            "percentage" | "attach" => int(value) != Some(0),
            "separator" => value != "|",
            // zenity refuses it there too, but it can only mean `--forms-date-format`.
            "date-format" => !options.has("forms"),
            _ => true,
        };
        if !given {
            continue;
        }
        if let Arg::Mode(this) = opt.arg
            && mode.replace(this).is_some()
        {
            return Err(fail("Two or more dialog options specified\n"));
        }
        let refused = match opt.refused {
            Never => false,
            In(modes) => mode.is_some_and(|m| modes.contains(&m)),
            Outside(modes) => !mode.is_some_and(|m| modes.contains(&m)),
        };
        if refused {
            return Err(fail(format!("--{} is not supported for this dialog\n", opt.name)));
        }
        if opt.name == "switch" && !options.has("extra-button") {
            return Err(unavailable());
        }
        let does = match opt.name {
            "window-icon" | "icon-name" => "; Treating as --icon.",
            "attach" | "confirm-overwrite" | "hint" | "mid-search" => ". Ignoring.",
            _ => continue,
        };
        // They still mean something to qarma.
        if dialect == Dialect::Zenity {
            warnings.push(format!("Warning: --{} is deprecated and will be removed in a future version of zenity{does}\n", opt.name));
        }
    }
    mode.ok_or_else(|| fail("You must specify a dialog type. See 'zenity --help' for details\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique() {
        let all: Vec<&Opt> = OPTIONS.iter().chain(QARMA).collect();
        for (i, opt) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|o| o.name != opt.name), "{}", opt.name);
        }
    }
}
