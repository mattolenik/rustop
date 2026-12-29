//! The options as a dialog.

use super::args::{Mode, Options, unavailable};
use super::{Action, Dialect, Env, feed, print};
use crate::request::{Button, Dialog, Fail, Field, Files, FilesMode, Filter, How, Icon, Kind, List, Number, Select, Text};
use crate::text::{MOST, compress, cut_off, read_file, without_mnemonic};
use rustop_common::dialog::files::{absolute, places};
use rustop_common::dialog::{calendar, colour};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub fn dialog(dialect: Dialect, mode: Mode, options: &Options, env: &Env, warnings: &mut Vec<String>) -> Result<Dialog, Fail> {
    let zenity = dialect == Dialect::Zenity;
    let escaped = |s: &str| if zenity { compress(s) } else { s.to_owned() };
    let given = |default: &str| options.last("text").unwrap_or(default).to_owned();
    let marked_up = |default: &str| Text { s: escaped(&given(default)), markup: true, lenient: !zenity };
    let int = |name: &str, default: i32| options.int(name).unwrap_or(default);

    let message = |icon: Icon, default: &str| {
        let markup = !options.has("no-markup");
        Kind::Message {
            icon: named_icon(dialect, options).map_or(icon, |name| Icon::Named(name.into())),
            text: if markup { marked_up(default) } else { Text { s: given(default), markup, ..Default::default() } },
            details: None,
            wrap: !options.has("no-wrap"),
            dont_again: false,
        }
    };
    let (title, kind) = match mode {
        Mode::Info => ("Information", message(Icon::Info, "All updates are complete.")),
        Mode::Warning => ("Warning", message(Icon::Warning, "Are you sure you want to proceed?")),
        Mode::Error => ("Error", message(Icon::Error, "An error has occurred.")),
        Mode::Question => ("Question", message(Icon::Question, "Are you sure you want to proceed?")),
        Mode::Entry => {
            let value = options.last("entry-text");
            let mut choices: Vec<String> = value.into_iter().map(str::to_owned).chain(options.positionals.iter().cloned()).collect();
            if choices.len() < 2 {
                choices.clear();
            }
            // qarma's `--values`, `--int` and `--float`; zenity has none of them.
            if let Some(values) = options.last("values") {
                choices = split(values);
            }
            let mut number = None;
            for (option, given) in options.given() {
                match option {
                    "int" => number = options.int(option).map(|n| Number::Int(n.into())),
                    "float" => number = Some(Number::Float(given.trim().parse().ok().filter(|x: &f64| x.is_finite()).ok_or_else(unavailable)?)),
                    _ => {}
                }
            }
            let s = escaped(&given("Enter new text:"));
            let kind = Kind::Entry {
                text: Text { s: if zenity { without_mnemonic(&s) } else { s }, ..Default::default() },
                value: value.or(options.last("values").and(choices.first().map(String::as_str))).unwrap_or_default().into(),
                hide: choices.is_empty() && options.has("hide-text"),
                choices,
                free: true,
                number,
            };
            ("Add a new entry", kind)
        }
        Mode::Password => {
            let username = options.has("username");
            let default = if username { "Type your username and password" } else { "Type your password" };
            let s = options.last("prompt").map_or_else(|| given(default), str::to_owned);
            ("", Kind::Password { text: Text { s, ..Default::default() }, username, verify: false })
        }
        Mode::Scale => {
            let (value, min, max) = (int("value", 0), int("min-value", 0), int("max-value", 100));
            if min >= max {
                return Err(error(env, "Maximum value must be greater than minimum value.\n"));
            }
            if !(min..=max).contains(&value) {
                return Err(error(env, "Value out of range.\n"));
            }
            let heading = "Adjust the scale value";
            let kind = Kind::Scale {
                text: marked_up(heading),
                value: value.into(),
                min: min.into(),
                max: max.into(),
                step: int("step", 1).into(),
                hide_value: options.has("hide-value"),
            };
            (heading, kind)
        }
        Mode::Calendar => {
            let part = |name: &str, today: u32| options.int(name).and_then(|n| u32::try_from(n).ok()).unwrap_or(today);
            let (year, month, day) = env.today;
            let year = options.int("year").filter(|y| *y >= 0).unwrap_or(year);
            let mut date = (year, part("month", month), part("day", day));
            if !(1..=9999).contains(&date.0) || !calendar::valid(date.0, date.1, date.2) {
                warnings.push("Invalid date provided. Falling back to today's date.\n".into());
                date = env.today;
            }
            ("Calendar selection", Kind::Calendar { text: marked_up("Select a date from below."), year: date.0, month: date.1, day: date.2 })
        }
        Mode::ColorSelection => {
            let rgba = options.last("color").and_then(colour::parse).unwrap_or([1.0; 4]);
            let kind = Kind::Color { rgba: rgba.map(colour::byte), palette: options.has("show-palette"), alpha: rgba[3] <= 0.999 };
            ("Select a Color", kind)
        }
        Mode::List => ("Select items from the list", Kind::List(list(dialect, marked_up("Select items from the list below."), options, env)?)),
        Mode::Progress => {
            let (percent, auto_close) = (int("percentage", 0), options.has("auto-close"));
            if auto_close && percent == 100 {
                return Err(error(env, "Combining the options --auto-close and --percentage=100 is not supported.\n"));
            }
            let kind = Kind::Progress {
                text: marked_up("Running..."),
                percent: percent as f32,
                pulsate: options.has("pulsate"),
                auto_close,
                time_remaining: options.has("time-remaining"),
            };
            ("Progress", kind)
        }
        Mode::TextInfo => {
            let file = options.text_file().map(|file| match read_file(file, MOST) {
                Ok((bytes, cut)) => {
                    if cut {
                        warnings.push(cut_off(file));
                    }
                    feed::decode_all(&bytes)
                }
                Err(e) => {
                    warnings.push(format!("Cannot open file '{}': {e}\n", file.display()));
                    String::new()
                }
            });
            // Of a font only the size: the text is always in the desktop's monospace one.
            let size = options.last("font").and_then(|font| font.split_whitespace().last()?.parse::<f32>().ok());
            let kind = Kind::TextView {
                prompt: Text::default(),
                text: file.unwrap_or_default(),
                editable: options.has("editable"),
                checkbox: options.last("checkbox").map(str::to_owned),
                auto_scroll: options.has("auto-scroll"),
                wrap: !options.has("no-wrap"),
                font_size: size.filter(|size| size.is_finite() && *size > 0.0),
                entry: false,
            };
            ("Text View", kind)
        }
        Mode::Forms => {
            let mut text = marked_up("Forms dialog");
            // Bold, unless it is shown as it stands because it is no markup.
            if text.parsed().is_some() {
                text.s = format!("<b>{}</b>", text.s);
            }
            ("", Kind::Form { text, fields: if zenity { fields(options) } else { qarma_fields(options) } })
        }
        Mode::FileSelection => {
            if zenity && options.has("extra-button") {
                warnings.push("Warning: the --extra-button option for --file-selection is deprecated and will be removed in a future version of zenity. Ignoring.\n".into());
            }
            let files = files(dialect, options);
            let title = match files.mode {
                FilesMode::Open => "Open File",
                FilesMode::OpenMany => "Open Files",
                FilesMode::Save => "Save File",
                FilesMode::Folder => "Select Folder",
                FilesMode::Folders => "Select Folders",
            };
            (title, Kind::Files(files))
        }
        Mode::Notification | Mode::About | Mode::Version => return Err(unavailable()),
    };

    let buttons = if let Kind::Files(files) = &kind { files.buttons() } else { buttons(dialect, mode, options) };
    let default = if mode == Mode::Question && options.has("default-cancel") { How::Cancel } else { How::Ok };
    // zenity opens these at their own size, whatever was asked.
    let sized = !matches!(mode, Mode::Password | Mode::ColorSelection | Mode::FileSelection);
    let positive = |name: &str| options.int(name).filter(|n| *n > 0);
    let size = |name: &str| positive(name).filter(|_| sized).map(|n| n as f32);
    Ok(Dialog {
        title: options.last("title").unwrap_or(title).into(),
        width: size("width"),
        height: size("height"),
        timeout: positive("timeout").map(i32::unsigned_abs),
        default: buttons.iter().position(|b| b.how == default),
        buttons,
        closable: mode != Mode::Progress || !options.has("no-cancel"),
        kind,
    })
}

fn error(env: &Env, stderr: &str) -> Fail {
    Fail { stderr: stderr.into(), code: print::code(&env.vars, "ERROR", 255) }
}

fn named_icon(dialect: Dialect, options: &Options) -> Option<&str> {
    // To qarma `--window-icon` is really the window's, which sway does not show.
    let window = || options.last("window-icon").filter(|_| dialect == Dialect::Zenity);
    options.last("icon-name").or_else(window).or_else(|| options.last("icon"))
}

fn list(dialect: Dialect, text: Text, options: &Options, env: &Env) -> Result<List, Fail> {
    let columns: Vec<String> = options.all("column").map(str::to_owned).collect();
    let (check, radio, image) = (options.has("checklist"), options.has("radiolist"), options.has("imagelist"));
    let count = columns.len();
    if count == 0 {
        return Err(error(env, "No column titles specified for List dialog.\n"));
    }
    if (check || radio) && count < 2 {
        return Err(error(env, "Insufficient columns specified for List dialog (at least 2 are required for --checklist or --radiolist).\n"));
    }
    if [check, radio, image].into_iter().filter(|on| *on).count() > 1 {
        return Err(error(env, "You should use only one List dialog type.\n"));
    }
    let select = match (check, radio, options.has("multiple")) {
        (true, ..) => Select::Check,
        (_, true, _) => Select::Radio,
        (.., true) => Select::Many,
        _ => Select::One,
    };
    let hidden = |given: &str| given.split(',').filter_map(|n| usize::try_from(print::atoi(n)).ok()?.checked_sub(1)).filter(|c| *c < count).collect();
    Ok(List {
        text,
        rows: options.positionals.chunks_exact(count).map(<[String]>::to_vec).collect(),
        preselect: (select == Select::One).then_some(0),
        select,
        state_column: check || radio,
        image_column: image,
        hidden: match dialect {
            Dialect::Zenity => options.last("hide-column").map(hidden).unwrap_or_default(),
            Dialect::Qarma => options.all("hide-column").flat_map(hidden).collect(),
        },
        show_header: !options.has("hide-header"),
        editable: options.has("editable"),
        columns,
    })
}

fn files(dialect: Dialect, options: &Options) -> Files {
    let mode = if dialect == Dialect::Qarma {
        // The last one counts.
        let mode = |(option, _)| match option {
            "multiple" => Some(FilesMode::OpenMany),
            "directory" => Some(FilesMode::Folder),
            "save" => Some(FilesMode::Save),
            _ => None,
        };
        options.given().filter_map(mode).last().unwrap_or_default()
    } else {
        match (options.has("multiple"), options.has("save"), options.has("directory")) {
            (true, _, true) => FilesMode::Folders,
            (true, ..) => FilesMode::OpenMany,
            (_, true, _) => FilesMode::Save,
            (.., true) => FilesMode::Folder,
            _ => FilesMode::Open,
        }
    };
    let filter = |given: &str| {
        let (name, patterns) = given.split_once('|').unwrap_or((given, given));
        Filter { name: name.trim().into(), patterns: patterns.split_whitespace().map(str::to_owned).collect() }
    };
    let (folder, name) = options.filename.as_deref().map(place).unwrap_or_default();
    Files {
        mode,
        folder,
        name,
        filters: options.all("file-filter").map(filter).collect(),
        filter: 0,
        accept: options.last("ok-label").map(without_mnemonic),
    }
}

/// `--filename`'s folder and name: a path or a URI, of which either can be missing.
fn place(given: &OsStr) -> (Option<PathBuf>, Option<OsString>) {
    let uri = given.to_str().and_then(places::from_uri);
    let bytes = uri.as_deref().map_or(given, Path::as_os_str).as_bytes();
    let (folder, name) = bytes.split_at(bytes.iter().rposition(|b| *b == b'/').map_or(0, |slash| slash + 1));
    let (folder, name) = if matches!(name, b"." | b"..") { (bytes, &b""[..]) } else { (folder, name) };
    let folder = (!folder.is_empty()).then(|| absolute(Path::new(OsStr::from_bytes(folder))));
    (folder, (!name.is_empty()).then(|| OsStr::from_bytes(name).into()))
}

/// The parts between the bars; an empty text has none.
fn split(values: &str) -> Vec<String> {
    if values.is_empty() { Vec::new() } else { values.split('|').map(str::to_owned).collect() }
}

fn field(option: &str, label: &str) -> Option<Field> {
    let label = label.to_owned();
    Some(match option {
        "add-entry" => Field::Entry { label, value: String::new() },
        "add-password" => Field::Password { label },
        "add-multiline-entry" => Field::Multiline { label },
        "add-calendar" => Field::Calendar { label },
        "add-combo" => Field::Combo { label, values: Vec::new(), value: None, free: false },
        "add-list" => Field::List { label, columns: vec!["column".into()], rows: Vec::new(), show_header: false, preselect: None },
        "add-checkbox" => Field::Checkbox { label },
        _ => return None,
    })
}

fn fill_combo(combo: &mut Field, given: &str) {
    if let Field::Combo { values, value, .. } = combo {
        *values = split(given);
        *value = values.first().cloned();
    }
}

fn fill_list(list: &mut Field, names: &str, cells: &str, header: bool) {
    if let Field::List { columns, rows, show_header, .. } = list {
        if !names.is_empty() {
            *columns = split(names);
        }
        *rows = split(cells).chunks(columns.len()).map(<[String]>::to_vec).collect();
        *show_header = header;
    }
}

/// zenity's: the Nth values are the Nth combo's or list's.
fn fields(options: &Options) -> Vec<Field> {
    let mut fields: Vec<Field> = options.given().filter_map(|(option, label)| field(option, label)).collect();
    let combos = fields.iter_mut().filter(|f| matches!(f, Field::Combo { .. }));
    combos.zip(options.all("combo-values")).for_each(|(combo, values)| fill_combo(combo, values));
    let header = options.has("show-header");
    for (n, list) in fields.iter_mut().filter(|f| matches!(f, Field::List { .. })).enumerate() {
        let names = options.all("column-values").nth(n).or_else(|| options.all("column-values").next());
        fill_list(list, names.unwrap_or_default(), options.all("list-values").nth(n).unwrap_or_default(), header);
        if let Field::List { preselect, .. } = list {
            *preselect = Some(0);
        }
    }
    fields
}

/// qarma's: values are the field's before them if it has none yet, else the next one's. A list has
/// what is given up to the next list.
fn qarma_fields(options: &Options) -> Vec<Field> {
    let mut fields: Vec<Field> = Vec::new();
    // The entry and the combo without values, and values without one.
    let (mut entry, mut combo): (Option<usize>, Option<usize>) = (None, None);
    let (mut entry_value, mut combo_values) = (None, None);
    let mut list = None;
    let (mut names, mut cells, mut header) = ("", "", false);
    for (option, value) in options.given() {
        if option == "add-list"
            && let Some(list) = list.replace(fields.len())
        {
            fill_list(&mut fields[list], std::mem::take(&mut names), std::mem::take(&mut cells), std::mem::take(&mut header));
        }
        if let Some(field) = field(option, value) {
            match option {
                "add-entry" | "add-multiline-entry" => entry = Some(fields.len()),
                "add-combo" => combo = Some(fields.len()),
                _ => {}
            }
            fields.push(field);
        }
        match option {
            "entry-value" => entry_value = Some(value),
            "combo-values" => combo_values = Some(value),
            "list-values" => cells = value,
            "column-values" => names = value,
            "show-header" => header = true,
            _ => {}
        }
        if let (Some(n), Some(given)) = (entry, entry_value) {
            // shortcut: a multiline entry starts empty, give `Field::Multiline` a value once a script needs it.
            if let Field::Entry { value, .. } = &mut fields[n] {
                *value = given.into();
            }
            (entry, entry_value) = (None, None);
        }
        if let (Some(n), Some(given)) = (combo, combo_values) {
            fill_combo(&mut fields[n], given);
            (combo, combo_values) = (None, None);
        }
        if let Some(Field::Combo { values, value: chosen, free, .. }) = fields.iter_mut().rfind(|f| matches!(f, Field::Combo { .. })) {
            match option {
                "combo-free-entry" => *free = true,
                "combo-default" if *free || values.iter().any(|v| v == value) => *chosen = Some(value.into()),
                _ => {}
            }
        }
    }
    if let Some(list) = list {
        fill_list(&mut fields[list], names, cells, header);
    }
    fields
}

pub fn notification(dialect: Dialect, options: &Options) -> Result<Action, Fail> {
    let (zenity, listen) = (dialect == Dialect::Zenity, options.has("listen"));
    // zenity takes them only without `--listen`.
    let text = options.last("text").filter(|text| !listen || !zenity && !text.is_empty());
    let icon = named_icon(dialect, options).filter(|_| !listen).unwrap_or_default();
    let fail = |stderr: &str| Fail { stderr: stderr.into(), code: 1 };
    let (title, body) = match text {
        Some(text) => message(dialect, text).ok_or_else(|| fail("Could not parse message\n"))?,
        None if listen => Default::default(),
        None => return Err(fail("")),
    };
    Ok(Action::Notify {
        title,
        body,
        icon: if zenity { icon } else { "dialog-information" }.into(),
        listen,
        // qarma waits for nothing.
        timeout: options.int("timeout").and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0 && (zenity || listen)),
    })
}

/// A notification's title and body; None without a text.
pub fn message(dialect: Dialect, text: &str) -> Option<(String, String)> {
    if dialect == Dialect::Qarma {
        let short = text.chars().count() < 32;
        let title = if short { text.into() } else { text.chars().take(25).collect::<String>() + "..." };
        return (!text.is_empty()).then(|| (title, text.into()));
    }
    let text = compress(text);
    let (title, body) = text.split_once('\n').unwrap_or((&text, ""));
    (!text.is_empty()).then(|| (title.into(), body.into()))
}

fn buttons(dialect: Dialect, mode: Mode, options: &Options) -> Vec<Button> {
    let cancel = |label| ("cancel-label", label, How::Cancel);
    let ok = |label| ("ok-label", label, How::Ok);
    let standard = match mode {
        Mode::Question if options.has("switch") => vec![],
        Mode::Question => vec![cancel("No"), ok("Yes")],
        Mode::Info | Mode::Warning | Mode::Error => vec![ok("OK")],
        Mode::Progress => {
            let cancel = (!options.has("no-cancel")).then(|| cancel("Cancel"));
            cancel.into_iter().chain((!options.has("auto-close")).then(|| ok("OK"))).collect()
        }
        _ => vec![cancel("Cancel"), ok("OK")],
    };
    let standard = standard.into_iter().filter_map(|(option, default, how)| {
        let label = options.last(option).unwrap_or(default);
        // qarma hides a button without a label.
        (dialect == Dialect::Zenity || !label.is_empty()).then(|| Button { label: without_mnemonic(label), how })
    });
    let extra = options.all("extra-button").enumerate().map(|(i, label)| Button { label: without_mnemonic(label), how: How::Extra(i) });
    extra.chain(standard).collect()
}
