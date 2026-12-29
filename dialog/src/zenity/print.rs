//! An answer as zenity's or qarma's output and exit code.

use super::args::Options;
use super::{Dialect, Env, How, Value};
use crate::request::{Answer, Dialog, Field, Kind, List, Number};
use crate::text;
use rustop_common::dialog::colour;
use std::os::unix::ffi::OsStrExt;

/// What the options say about the output.
#[derive(Debug)]
pub struct Out {
    dialect: Dialect,
    date_format: Option<String>,
    /// The extra buttons' labels as they were given.
    extra: Vec<String>,
    /// The colour's alpha at the start: a `Dialog` holds it only as a byte.
    alpha: f64,
    vars: Vec<(String, String)>,
    /// As they were given.
    separator: String,
    print_column: Option<String>,
    /// Every change of the value is printed too.
    pub partial: bool,
}

impl Out {
    pub fn new(dialect: Dialect, options: &Options, env: &Env) -> Out {
        Out {
            dialect,
            date_format: options.last("forms-date-format").or_else(|| options.last("date-format")).map(str::to_owned),
            extra: options.all("extra-button").map(str::to_owned).collect(),
            alpha: options.last("color").and_then(colour::parse).map_or(1.0, |[.., a]| a),
            vars: env.vars.clone(),
            separator: options.last("separator").unwrap_or("|").into(),
            print_column: options.last("print-column").map(str::to_owned),
            partial: options.has("print-partial"),
        }
    }
}

/// The exit code for `what`, which `ZENITY_<what>` and `DIALOG_<what>` can replace.
pub fn code(vars: &[(String, String)], what: &str, default: i32) -> i32 {
    let var = |prefix: &str| vars.iter().find(|(name, _)| name.strip_prefix(prefix) == Some(what)).map(|(_, value)| value);
    var("ZENITY_").or_else(|| var("DIALOG_")).map_or(default, |value| atoi(value))
}

/// C's: the number at the start, else 0.
pub fn atoi(s: &str) -> i32 {
    let s = s.trim_start_matches(super::args::SPACE);
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    let digits = &digits[..digits.bytes().take_while(u8::is_ascii_digit).count()];
    let n = digits.bytes().fold(0_i32, |n, b| n.wrapping_mul(10).wrapping_add((b - b'0').into()));
    if s.starts_with('-') { n.wrapping_neg() } else { n }
}

pub fn output(out: &Out, answer: &Answer, dialog: &Dialog) -> (Vec<u8>, i32) {
    let (what, default) = match answer.how {
        How::Ok => ("OK", 0),
        How::No | How::Cancel => ("CANCEL", 1),
        // zenity's text view and file chooser know no Escape of their own.
        How::Closed if matches!(dialog.kind, Kind::TextView { .. } | Kind::Files(_)) => ("CANCEL", 1),
        How::Closed => ("ESC", 1),
        How::Timeout => ("TIMEOUT", 5),
        How::Extra(_) => ("EXTRA", 1),
    };
    let code = code(&out.vars, what, default);
    if let (How::Ok, Value::Files { paths, .. }) = (&answer.how, &answer.value) {
        // Names are bytes, and here the separator is not unescaped.
        let paths: Vec<&[u8]> = paths.iter().map(|p| p.as_os_str().as_bytes()).collect();
        return ([&paths.join(out.separator.as_bytes())[..], b"\n"].concat(), code);
    }
    let text = match answer.how {
        How::Extra(i) => out.extra.get(i).map(|label| format!("{label}\n")).unwrap_or_default(),
        How::Timeout if matches!(dialog.kind, Kind::Password { .. } | Kind::Color { .. } | Kind::Files(_)) => String::new(),
        How::Ok | How::Timeout => value(out, &answer.value, &dialog.kind),
        How::No | How::Cancel | How::Closed => String::new(),
    };
    (text.into_bytes(), code)
}

fn value(out: &Out, value: &Value, kind: &Kind) -> String {
    match value {
        Value::Text(text) if out.dialect == Dialect::Zenity && matches!(kind, Kind::TextView { .. }) => text.clone(),
        Value::Text(text) => format!("{text}\n"),
        Value::UserPass { user, pass } => format!("{user}|{pass}\n"),
        Value::Number(n) if matches!(kind, Kind::Entry { number: Some(Number::Float(_)), .. }) => format!("{n:.2}\n"),
        Value::Number(_) => number(value),
        Value::Date { year, month, day } => date(out, *year, *month, *day) + "\n",
        Value::Color(rgba) => color(out, *rgba) + "\n",
        Value::Rows(chosen) => match kind {
            Kind::List(list) => rows(out, chosen, list),
            _ => String::new(),
        },
        Value::Fields(values) => match kind {
            Kind::Form { fields, .. } => values.iter().zip(fields).map(|(v, f)| field(out, v, f)).collect::<Vec<_>>().join(&out.separator) + "\n",
            _ => String::new(),
        },
        Value::None | Value::Files { .. } => String::new(),
    }
}

/// The columns to print of a list that has `count`, from 0. `first` is the first after the state.
fn columns(out: &Out, first: usize, count: usize) -> Vec<usize> {
    let all = || (first..count).collect();
    let Some(asked) = out.print_column.as_deref() else { return vec![first] };
    let column = |n: i32| usize::try_from(n).ok().filter(|n| (1..=count).contains(n)).map(|n| n - 1);
    if out.dialect == Dialect::Qarma {
        // One column: what is no number is the first, and what is no column is all of them.
        return match asked.trim().parse().unwrap_or(0) {
            0 if asked != "ALL" => vec![0],
            n => column(n).map_or_else(all, |c| vec![c]),
        };
    }
    if asked.eq_ignore_ascii_case("all") { all() } else { asked.split(',').filter_map(|n| column(atoi(n))).collect() }
}

fn rows(out: &Out, chosen: &[Vec<String>], list: &List) -> String {
    let columns = columns(out, list.state_column.into(), list.columns.len());
    if out.dialect == Dialect::Qarma {
        // To qarma a cell the row does not have is an empty one, zenity skips it.
        let cells = |row: &Vec<String>| columns.iter().map(|c| row.get(*c).cloned().unwrap_or_default()).collect::<Vec<_>>();
        return chosen.iter().map(|row| cells(row).join("\t")).collect::<Vec<_>>().join(&out.separator) + "\n";
    }
    let cells: Vec<String> = chosen.iter().flat_map(|row| columns.iter().filter_map(|c| row.get(*c)).cloned()).collect();
    if cells.is_empty() { String::new() } else { cells.join(&text::compress(&out.separator)) + "\n" }
}

fn field(out: &Out, value: &Value, field: &Field) -> String {
    match (value, field) {
        // The view's answer when nothing is chosen, or a choice without a text. zenity prints a
        // space only if there was nothing to choose from, qarma never.
        (Value::Text(text), Field::Combo { values, free: false, .. }) if text == " " && !values.contains(text) => {
            if out.dialect == Dialect::Zenity && values.is_empty() { text.clone() } else { String::new() }
        }
        (Value::Text(text), _) => text.clone(),
        (Value::Date { year, month, day }, _) => date(out, *year, *month, *day),
        (Value::Rows(chosen), _) => chosen.iter().map(|row| row.join(if out.dialect == Dialect::Zenity { "," } else { "" })).collect(),
        _ => String::new(),
    }
}

/// A scale's value and a line end.
pub fn number(value: &Value) -> String {
    if let Value::Number(n) = value { format!("{n:.0}\n") } else { String::new() }
}

fn date(out: &Out, year: i32, month: u32, day: u32) -> String {
    match (out.dialect, out.date_format.as_deref()) {
        (Dialect::Qarma, None) => text::qt_date("yyyy-MM-dd", year, month, day),
        (Dialect::Qarma, Some(pattern)) if !pattern.contains('%') => text::qt_date(pattern, year, month, day),
        (_, pattern) => text::strftime(pattern.unwrap_or("%m/%d/%Y"), year, month, day),
    }
}

fn color(out: &Out, [r, g, b, a]: [u8; 4]) -> String {
    if out.dialect == Dialect::Qarma {
        return format!("#{r:02x}{g:02x}{b:02x}");
    }
    let alpha = if colour::byte(out.alpha) == a { out.alpha } else { f64::from(a) / 255.0 };
    if alpha > 0.999 {
        return format!("rgb({r},{g},{b})");
    }
    // Six digits, like C's %g.
    let alpha: f64 = format!("{alpha:.5e}").parse().unwrap_or(alpha);
    format!("rgba({r},{g},{b},{alpha})")
}
