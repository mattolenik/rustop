//! The options as a dialog, or as what is done without one.

use super::args::{Mode, Options};
use super::{Action, Env, dontagain};
use crate::request::{Button, Dialog, Fail, Files, FilesMode, Filter, How, Icon, Kind, List, Select, Text};
use crate::text::qt_parse;
use crate::zenity::colour;
use rustop_common::dialog::files::{absolute, places};
use rustop_common::dialog::markup;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub const DATE_FORMAT: &str = "ddd MMM d yyyy";

/// `name` is the mode's option. `stored` is the answer kept for `--dontagain`.
pub fn action(name: &str, mode: Mode, options: &Options, env: &Env, stored: Option<bool>) -> Result<Action, Fail> {
    let args = options.texts();
    let int = |i: usize| args.get(i).map_or(0, |s| to_int(s));
    let title = options.value("title").filter(|t| !t.is_empty()).unwrap_or_else(|| "KDialog".into());
    let given = options.value(name).unwrap_or_default();
    let text = || text(&given);
    // kdialog only opens it: reading would take a pipe's first bytes.
    let picture = |name: &str| {
        let path = env.cwd.join(options.bytes(name).unwrap_or_default());
        ((env.open)(&path).is_ok() && !(env.is_dir)(&path)).then_some(path)
    };
    let mut size = None;
    let kind = match mode {
        mode if mode.is_message() => {
            // A stored "true" means nothing where there is only Continue to remember.
            match (stored, mode) {
                (Some(false), Mode::WarningContinueCancel) => return Ok(Action::Nothing(0)),
                (Some(yes), mode) if mode != Mode::WarningContinueCancel => return Ok(Action::Nothing(if yes { 0 } else { 1 })),
                _ => {}
            }
            Kind::Message {
                icon: match mode {
                    Mode::YesNo | Mode::YesNoCancel => Icon::Question,
                    Mode::Error | Mode::DetailedError => Icon::Error,
                    Mode::MsgBox => Icon::Info,
                    _ => Icon::Warning,
                },
                text: text(),
                details: if let [details] = &args[..] { Some(unescape(details)) } else { None },
                wrap: true,
                dont_again: dontagain::asked(options).is_some(),
            }
        }
        Mode::InputBox => entry(text(), args.first().cloned().unwrap_or_default(), Vec::new()),
        Mode::Password | Mode::NewPassword => Kind::Password { text: text(), username: false, verify: mode == Mode::NewPassword },
        Mode::PassivePopup => {
            let timeout_ms = match int(0).saturating_mul(1000) {
                0 => 10_000,
                ms => ms.max(-1),
            };
            let icon = options.value("icon").unwrap_or_else(|| "dialog-information".into());
            return Ok(Action::Notify { title, body: unescape(&given), icon, timeout_ms });
        }
        Mode::TextBox => {
            let file = options.bytes(name).unwrap_or_default();
            // Not joined it is stdin.
            let path = if file == "-" { PathBuf::from("-") } else { env.cwd.join(file) };
            let Some(text) = contents(env, &path) else { return Ok(Action::Nothing(0)) };
            if args.len() == 2 {
                size = Some((int(0), int(1)));
            }
            let text = text.replace("\r\n", "\n");
            text_view(Text::default(), text.strip_suffix('\n').unwrap_or(&text).into(), false)
        }
        Mode::ImgBox => {
            let Some(path) = picture(name) else { return Ok(Action::Nothing(0)) };
            Kind::Picture { path, text: None, entry: false }
        }
        Mode::ImgInputBox => {
            let Some(path) = picture(name) else { return Ok(Action::Print("\n".into())) };
            Kind::Picture { path, text: args.first().filter(|t| !t.is_empty()).map(|t| self::text(t)), entry: true }
        }
        Mode::TextInputBox => {
            size = Some(if args.len() >= 3 { (int(1), int(2)) } else { (400, 200) });
            text_view(text(), args.first().map(|init| unescape(init)).unwrap_or_default(), true)
        }
        Mode::ComboBox if args.is_empty() => return Err(syntax("--combobox <text> item [item] ...")),
        Mode::ComboBox => entry(text(), options.value("default").unwrap_or_default(), args),
        Mode::Menu if args.len() < 2 => return Err(syntax("--menu text tag item [tag item] ...")),
        Mode::CheckList if args.len() < 3 => return Err(syntax("--checklist text tag item on/off [tag item on/off] ...")),
        Mode::RadioList if args.len() < 3 => return Err(syntax("--radiolist text tag item on/off [tag item on/off] ...")),
        Mode::Menu => {
            let rows: Vec<Vec<String>> = args.as_chunks::<2>().0.iter().map(|row| row.to_vec()).collect();
            let default = options.value("default");
            let preselect = rows.iter().position(|row| Some(&row[1]) == default.as_ref()).unwrap_or(0);
            // The tags are not shown.
            Kind::List(List { text: text(), columns: vec![String::new(); 2], rows, hidden: vec![0], preselect: Some(preselect), ..Default::default() })
        }
        Mode::CheckList | Mode::RadioList => {
            let mut on: Vec<bool> = args.as_chunks::<3>().0.iter().map(|[.., state]| state == "on").collect();
            if mode == Mode::RadioList {
                // The last one; without one kdialog has the first row chosen.
                let last = on.iter().rposition(|on| *on).unwrap_or(0);
                on.iter_mut().enumerate().for_each(|(i, on)| *on = i == last);
            }
            Kind::List(List {
                text: text(),
                columns: vec![String::new(); 3],
                rows: args.as_chunks::<3>().0.iter().zip(on).map(|([tag, item, _], on)| vec![on.to_string(), tag.clone(), item.clone()]).collect(),
                select: if mode == Mode::RadioList { Select::Radio } else { Select::Check },
                state_column: true,
                hidden: vec![1],
                ..Default::default()
            })
        }
        Mode::GetOpenFilename | Mode::GetOpenUrl | Mode::GetSaveFilename | Mode::GetSaveUrl | Mode::GetExistingDirectory => {
            let (folder, name) = options.positionals.first().map(|start| place(start, env)).unwrap_or_default();
            let mode = match mode {
                Mode::GetSaveFilename | Mode::GetSaveUrl => FilesMode::Save,
                Mode::GetExistingDirectory => FilesMode::Folder,
                _ if options.has("multiple") => FilesMode::OpenMany,
                _ => FilesMode::Open,
            };
            let filters = args.get(1).filter(|_| mode != FilesMode::Folder).map(|given| filters(&unescape(given), env)).unwrap_or_default();
            Kind::Files(Files { mode, folder, name, filters, ..Default::default() })
        }
        Mode::GetIcon => return Ok(Action::HandOver),
        Mode::ProgressBar => {
            let total = if args.len() == 1 { int(0) } else { 100 };
            return Ok(Action::Progress { text: unescape(&given), title, total });
        }
        Mode::GetColor => {
            // shortcut: without `--default` it starts white, kdialog takes a colour from the clipboard if one is there.
            let [r, g, b] = options.value("default").map_or([255; 3], |c| color(&c));
            Kind::Color { rgba: [r, g, b, 255], palette: false, alpha: false }
        }
        Mode::Slider => {
            let [given, ..] = &args[..] else { return Err(syntax("--slider <text> <min> <max> <step>")) };
            if args.len() != 4 {
                return Err(syntax("--slider <text> <min> <max> <step>"));
            }
            // Qt's slider starts at 0, or as near to it as it can go.
            let max = int(2);
            let min = int(1).min(max);
            Kind::Scale { text: self::text(given), value: 0.clamp(min, max).into(), min: min.into(), max: max.into(), step: int(3).into(), hide_value: false }
        }
        Mode::Calendar => {
            let format = options.value("dateformat").unwrap_or_else(|| DATE_FORMAT.into());
            let (year, month, day) = options.value("default").and_then(|date| qt_parse(&format, &date)).unwrap_or(env.today);
            Kind::Calendar { text: text(), year, month, day }
        }
        _ => unreachable!("the message boxes are matched above"),
    };
    let size = options.value("geometry").and_then(|g| geometry(&g)).or(size).filter(|(w, h)| *w > 0 && *h > 0);
    let buttons = if let Kind::Files(files) = &kind { files.buttons() } else { buttons(mode, options) };
    Ok(Action::Show(Box::new(Dialog {
        title,
        width: size.map(|(w, _)| w as f32),
        height: size.map(|(_, h)| h as f32),
        default: buttons.iter().position(|b| b.how == How::Ok),
        buttons,
        kind,
        ..Default::default()
    })))
}

fn syntax(usage: &str) -> Fail {
    Fail { stderr: format!("Syntax: {usage}\n"), code: 255 }
}

/// QString's toInt: 0 for what is no number.
fn to_int(s: &str) -> i32 {
    s.trim().parse().unwrap_or(0)
}

/// `\n` and `\\`; every other backslash stays.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (c, if c == '\\' { chars.next() } else { None }) {
            ('\\', Some('n')) => out.push('\n'),
            ('\\', Some('\\')) => out.push('\\'),
            (c, after) => {
                out.push(c);
                out.extend(after);
            }
        }
    }
    out
}

/// A label's text, which is rich text if it has tags. There a line end is only a space.
fn text(given: &str) -> Text {
    let s = unescape(given);
    let markup = s.contains('<') && markup::parse(&s).is_some();
    Text { s: if markup { s.replace('\n', " ") } else { s }, markup }
}

fn entry(text: Text, value: String, choices: Vec<String>) -> Kind {
    Kind::Entry { text, value, hide: false, choices, free: false, number: None }
}

fn text_view(prompt: Text, text: String, editable: bool) -> Kind {
    Kind::TextView { prompt, text, editable, checkbox: None, auto_scroll: false, wrap: true, font_size: None, entry: editable }
}

/// None if it can't be read.
pub fn contents(env: &Env, path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    (env.open)(path).and_then(|mut file| file.read_to_end(&mut bytes)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn buttons(mode: Mode, options: &Options) -> Vec<Button> {
    let button = |option: &str, default: &str, how| {
        let label = options.value(option).unwrap_or_else(|| default.into());
        // Without the marks of its shortcut: `&` goes, `&&` is one `&`.
        Button { label: label.split("&&").map(|part| part.replace('&', "")).collect::<Vec<_>>().join("&"), how }
    };
    let (yes, no) = (|| button("yes-label", "Yes", How::Ok), || button("no-label", "No", How::No));
    match mode {
        Mode::YesNo | Mode::WarningYesNo => vec![yes(), no()],
        Mode::YesNoCancel | Mode::WarningYesNoCancel => vec![yes(), no(), button("cancel-label", "Cancel", How::Cancel)],
        // To kdialog its Cancel is a No.
        Mode::WarningContinueCancel => vec![button("continue-label", "Continue", How::Ok), button("cancel-label", "Cancel", How::No)],
        mode if mode.is_message() => vec![button("ok-label", "OK", How::Ok)],
        // The other dialogs have no labels to choose.
        Mode::TextBox | Mode::ImgBox | Mode::ImgInputBox | Mode::TextInputBox => vec![Button { label: "OK".into(), how: How::Ok }],
        _ => vec![Button { label: "Cancel".into(), how: How::Cancel }, Button { label: "OK".into(), how: How::Ok }],
    }
}

/// X11's `[=][WxH][{+-}X{+-}Y]`, of which only the size counts.
fn geometry(given: &str) -> Option<(i32, i32)> {
    let size = given.strip_prefix('=').unwrap_or(given).split(['+', '-']).next()?;
    let (width, height) = size.split_once(['x', 'X'])?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

/// The folder and the name a file dialog starts with.
fn place(given: &OsStr, env: &Env) -> (Option<PathBuf>, Option<OsString>) {
    // `:label` was KDE 3's folder last used for the label, which kdialog no longer knows.
    if given.is_empty() || given.as_bytes().starts_with(b":") {
        return Default::default();
    }
    let path = if let Some(path) = given.to_str().and_then(places::from_uri) {
        path
    } else if given.to_string_lossy().split_once("://").is_some_and(|(scheme, _)| !scheme.contains('/')) {
        return Default::default(); // not on this computer
    } else if let Ok(rest) = Path::new(given).strip_prefix("~") {
        env.home.join(rest)
    } else {
        env.cwd.join(given)
    };
    let is_folder = given.as_bytes().ends_with(b"/");
    let path = absolute(&path);
    if is_folder || (env.is_dir)(&path) {
        return (Some(path), None);
    }
    (path.parent().map(Path::to_owned), path.file_name().map(OsStr::to_owned))
}

/// Name filters if there is a `*`, else MIME types.
fn filters(given: &str, env: &Env) -> Vec<Filter> {
    let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    if !given.contains('*') {
        let globs2 = contents(env, Path::new("/usr/share/mime/globs2")).unwrap_or_default();
        let filter = |mime: String| {
            let mut patterns = places::mime_globs(&globs2, &mime);
            if patterns.is_empty() {
                patterns.push("*".into()); // no file would be left
            }
            Filter { name: mime, patterns }
        };
        return words(given).into_iter().map(filter).collect();
    }
    let mut filters: Vec<Filter> = Vec::new();
    // The last filter has only patterns: what follows can be its name.
    let mut nameless = false;
    let parts = given.split(['|', '\n']).flat_map(|part| part.split(";;"));
    for part in parts.map(str::trim).filter(|part| !part.is_empty()) {
        // Qt's `Name (*.a *.b)`.
        let (name, patterns) = part.strip_suffix(')').and_then(|p| p.rsplit_once('(')).unwrap_or(("", part));
        let (name, patterns) = (name.trim(), words(patterns));
        match filters.last_mut().filter(|_| nameless) {
            Some(last) if !part.contains('*') => last.name = part.into(),
            // `*.txt|Text files (*.txt)`
            Some(last) if !name.is_empty() && last.patterns == patterns => last.name = name.into(),
            _ if !part.contains('*') => continue,
            _ => {
                nameless = name.is_empty();
                filters.push(Filter { name: name.into(), patterns });
                continue;
            }
        }
        nameless = false;
    }
    filters
}

/// A colour as Qt reads it, in which what is none is black.
fn color(given: &str) -> [u8; 3] {
    let given = match given.strip_prefix('#') {
        // To Qt the alpha is in front.
        Some(hex) if hex.len() == 8 && hex.is_ascii() => format!("#{}", &hex[2..]),
        Some(hex) if hex.len() == 4 => return [0; 3],
        None if given.starts_with("rgb") => return [0; 3],
        _ => given.into(),
    };
    let [r, g, b, _] = colour::parse(&given).unwrap_or_default();
    [r, g, b].map(colour::byte)
}
