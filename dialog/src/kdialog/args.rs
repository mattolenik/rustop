//! kdialog's options, read the way Qt's QCommandLineParser reads them.

use crate::request::Fail;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    YesNo,
    YesNoCancel,
    WarningYesNo,
    WarningContinueCancel,
    WarningYesNoCancel,
    Sorry,
    DetailedSorry,
    Error,
    DetailedError,
    #[default]
    MsgBox,
    InputBox,
    Password,
    NewPassword,
    PassivePopup,
    TextBox,
    ImgBox,
    ImgInputBox,
    TextInputBox,
    ComboBox,
    Menu,
    CheckList,
    RadioList,
    GetOpenUrl,
    GetOpenFilename,
    GetSaveUrl,
    GetSaveFilename,
    GetExistingDirectory,
    GetIcon,
    ProgressBar,
    GetColor,
    Slider,
    Calendar,
}

impl Mode {
    pub fn is_message(self) -> bool {
        use Mode::*;
        matches!(
            self,
            YesNo | YesNoCancel | WarningYesNo | WarningContinueCancel | WarningYesNoCancel | Sorry | DetailedSorry | Error | DetailedError | MsgBox
        )
    }
}

/// Each with whether it takes a value, which is mostly the dialog's text. Of several modes the
/// first one here wins.
const MODES: &[(&str, Mode, bool)] = &[
    ("yesno", Mode::YesNo, true),
    ("yesnocancel", Mode::YesNoCancel, true),
    ("warningyesno", Mode::WarningYesNo, true),
    ("warningcontinuecancel", Mode::WarningContinueCancel, true),
    ("warningyesnocancel", Mode::WarningYesNoCancel, true),
    ("sorry", Mode::Sorry, true),
    ("detailedsorry", Mode::DetailedSorry, true),
    ("error", Mode::Error, true),
    ("detailederror", Mode::DetailedError, true),
    ("msgbox", Mode::MsgBox, true),
    ("inputbox", Mode::InputBox, true),
    ("password", Mode::Password, true),
    ("newpassword", Mode::NewPassword, true),
    ("passivepopup", Mode::PassivePopup, true),
    ("textbox", Mode::TextBox, true),
    ("imgbox", Mode::ImgBox, true),
    ("imginputbox", Mode::ImgInputBox, true),
    ("textinputbox", Mode::TextInputBox, true),
    ("combobox", Mode::ComboBox, true),
    ("menu", Mode::Menu, true),
    ("checklist", Mode::CheckList, true),
    ("radiolist", Mode::RadioList, true),
    // With both, kdialog answers URLs.
    ("getopenurl", Mode::GetOpenUrl, false),
    ("getopenfilename", Mode::GetOpenFilename, false),
    ("getsaveurl", Mode::GetSaveUrl, false),
    ("getsavefilename", Mode::GetSaveFilename, false),
    ("getexistingdirectory", Mode::GetExistingDirectory, false),
    ("geticon", Mode::GetIcon, false),
    ("progressbar", Mode::ProgressBar, true),
    ("getcolor", Mode::GetColor, false),
    ("slider", Mode::Slider, false),
    ("calendar", Mode::Calendar, true),
];

const WITH_VALUE: &[&str] = &[
    "title", "ok-label", "yes-label", "no-label", "cancel-label", "continue-label", "default", "format", "dateformat", "dontagain", "icon", "attach",
    "embed", "geometry", "desktopfile",
];

/// What only prints something about the program.
const ABOUT: &[&str] = &["help", "help-all", "author", "license"];

const FLAGS: &[&str] = &["multiple", "separate-output", "print-winid", "version"];

/// The option's own name, and whether it takes a value.
fn find(name: &str) -> Option<(&'static str, bool)> {
    let name = match name {
        "v" => "version",
        "h" => "help",
        name => name,
    };
    let among = |names: &[&'static str], value| names.iter().find(|n| **n == name).map(|n| (*n, value));
    let mode = MODES.iter().find(|(n, ..)| *n == name).map(|(n, _, value)| (*n, *value));
    mode.or_else(|| among(WITH_VALUE, true)).or_else(|| among(FLAGS, false)).or_else(|| among(ABOUT, false))
}

#[derive(Debug, Default)]
pub struct Options {
    given: Vec<(&'static str, OsString)>,
    pub positionals: Vec<OsString>,
}

impl Options {
    /// The mode's name and what it is.
    pub fn mode(&self) -> Option<(&'static str, Mode)> {
        MODES.iter().find(|(name, ..)| self.has(name)).map(|(name, mode, _)| (*name, *mode))
    }
    pub fn has(&self, name: &str) -> bool {
        self.bytes(name).is_some()
    }
    pub fn about(&self) -> bool {
        ABOUT.iter().any(|name| self.has(name))
    }
    /// The last value given, byte for byte.
    pub fn bytes(&self, name: &str) -> Option<&OsStr> {
        self.given.iter().rfind(|(n, _)| *n == name).map(|(_, value)| value.as_os_str())
    }
    pub fn value(&self, name: &str) -> Option<String> {
        self.bytes(name).map(|value| value.to_string_lossy().into_owned())
    }
    /// The positional arguments as text.
    pub fn texts(&self) -> Vec<String> {
        self.positionals.iter().map(|p| p.to_string_lossy().into_owned()).collect()
    }
}

pub fn read(args: &[OsString]) -> Result<Options, Fail> {
    let mut options = Options::default();
    // Qt reads all arguments before it complains: a wrong value counts more than an unknown
    // option, and of several the last.
    let (mut unknown, mut wrong) = (Vec::new(), None);
    let mut args = args.iter();
    while let Some(given) = args.next() {
        let arg = given.to_string_lossy();
        let (before, value) = match given.as_bytes().iter().position(|b| *b == b'=') {
            Some(at) => (String::from_utf8_lossy(&given.as_bytes()[..at]), Some(OsStr::from_bytes(&given.as_bytes()[at + 1..]))),
            None => (arg.clone(), None),
        };
        let unexpected = || Some(format!("Unexpected value after '{before}'."));
        if arg == "--" {
            options.positionals.extend(args.by_ref().cloned());
        } else if let Some(name) = before.strip_prefix("--") {
            match (find(name), value) {
                (None, _) => unknown.push(name.to_owned()),
                (Some((_, false)), Some(_)) => wrong = unexpected(),
                (Some((name, false)), None) => options.given.push((name, OsString::new())),
                (Some((name, true)), value) => match value.or_else(|| args.next().map(OsString::as_os_str)) {
                    Some(value) => options.given.push((name, value.into())),
                    None => wrong = Some(format!("Missing value after '{arg}'.")),
                },
            }
        } else if arg.len() > 1 && arg.starts_with('-') {
            // Each letter is an option.
            let mut letters = arg[1..].chars().peekable();
            while let Some(letter) = letters.next() {
                match letter {
                    'v' | 'h' => {
                        options.given.extend(find(letter.encode_utf8(&mut [0; 4])).map(|(name, _)| (name, OsString::new())));
                        if letters.peek() == Some(&'=') {
                            wrong = unexpected();
                            break;
                        }
                    }
                    letter => unknown.push(letter.to_string()),
                }
            }
        } else {
            options.positionals.push(given.clone());
        }
    }
    let unknown = match &unknown[..] {
        [] => None,
        [one] => Some(format!("Unknown option '{one}'.")),
        several => Some(format!("Unknown options: {}.", several.join(", "))),
    };
    match wrong.or(unknown) {
        Some(message) => Err(Fail { stderr: format!("kdialog: {message}\n"), code: 1 }),
        None => Ok(options),
    }
}
