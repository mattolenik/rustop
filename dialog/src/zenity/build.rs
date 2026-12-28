//! The options as a dialog.

use super::args::{Mode, Options, unavailable};
use super::{Dialect, Env, colour, print};
use crate::request::{Button, Dialog, Fail, How, Icon, Kind, Text};
use crate::text::compress;
use rustop_common::dialog::calendar;

pub fn dialog(dialect: Dialect, mode: Mode, options: &Options, env: &Env, warnings: &mut Vec<String>) -> Result<Dialog, Fail> {
    let zenity = dialect == Dialect::Zenity;
    let escaped = |s: &str| if zenity { compress(s) } else { s.to_owned() };
    let given = |default: &str| options.last("text").unwrap_or(default).to_owned();
    let marked_up = |default: &str| Text { s: escaped(&given(default)), markup: true };
    let int = |name: &str, default: i32| options.int(name).unwrap_or(default);

    let message = |icon: Icon, default: &str| {
        let markup = !options.has("no-markup");
        // To qarma `--window-icon` is really the window's, which sway does not show.
        let named = options.last("icon-name").or_else(|| options.last("window-icon").filter(|_| zenity)).or_else(|| options.last("icon"));
        Kind::Message {
            icon: named.map_or(icon, |name| Icon::Named(name.into())),
            text: if markup { marked_up(default) } else { Text { s: given(default), markup } },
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
            let s = escaped(&given("Enter new text:"));
            let kind = Kind::Entry {
                text: Text { s: if zenity { without_mnemonic(&s) } else { s }, markup: false },
                value: value.unwrap_or_default().into(),
                hide: choices.is_empty() && options.has("hide-text"),
                choices,
                free: true,
                number: None,
            };
            ("Add a new entry", kind)
        }
        Mode::Password => {
            let username = options.has("username");
            let s = given(if username { "Type your username and password" } else { "Type your password" });
            ("", Kind::Password { text: Text { s, markup: false }, username, verify: false })
        }
        Mode::Scale => {
            let (value, min, max) = (int("value", 0), int("min-value", 0), int("max-value", 100));
            let fail = |stderr: &str| Err(Fail { stderr: stderr.into(), code: print::code(&env.vars, "ERROR", 255) });
            if min >= max {
                return fail("Maximum value must be greater than minimum value.\n");
            }
            if !(min..=max).contains(&value) {
                return fail("Value out of range.\n");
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
        Mode::FileSelection | Mode::List | Mode::Notification | Mode::Progress | Mode::TextInfo | Mode::Forms | Mode::About | Mode::Version => {
            return Err(unavailable());
        }
    };

    let buttons = buttons(dialect, mode, options);
    let default = if mode == Mode::Question && options.has("default-cancel") { How::Cancel } else { How::Ok };
    // zenity opens these two at their own size, whatever was asked.
    let sized = !matches!(mode, Mode::Password | Mode::ColorSelection);
    let positive = |name: &str| options.int(name).filter(|n| *n > 0);
    let size = |name: &str| positive(name).filter(|_| sized).map(|n| n as f32);
    Ok(Dialog {
        title: options.last("title").unwrap_or(title).into(),
        width: size("width"),
        height: size("height"),
        timeout: positive("timeout").map(i32::unsigned_abs),
        default: buttons.iter().position(|b| b.how == default),
        buttons,
        closable: true,
        kind,
    })
}

fn buttons(dialect: Dialect, mode: Mode, options: &Options) -> Vec<Button> {
    let cancel = |label| ("cancel-label", label, How::Cancel);
    let ok = |label| ("ok-label", label, How::Ok);
    let standard = match mode {
        Mode::Question if options.has("switch") => vec![],
        Mode::Question => vec![cancel("No"), ok("Yes")],
        Mode::Info | Mode::Warning | Mode::Error => vec![ok("OK")],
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

/// GTK's label without the marks of its shortcut: `_` goes, `__` is one `_`.
fn without_mnemonic(label: &str) -> String {
    label.split("__").map(|part| part.replace('_', "")).collect::<Vec<_>>().join("_")
}
