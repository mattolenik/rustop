//! An answer as zenity's or qarma's output and exit code.

use super::args::Options;
use super::{Dialect, Env, How, Value, colour};
use crate::request::{Answer, Dialog, Kind};
use crate::text;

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
    /// Every change of the value is printed too.
    pub partial: bool,
}

impl Out {
    pub fn new(dialect: Dialect, options: &Options, env: &Env) -> Out {
        Out {
            dialect,
            date_format: options.last("date-format").map(str::to_owned),
            extra: options.all("extra-button").map(str::to_owned).collect(),
            alpha: options.last("color").and_then(colour::parse).map_or(1.0, |[.., a]| a),
            vars: env.vars.clone(),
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
fn atoi(s: &str) -> i32 {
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
        How::Closed => ("ESC", 1),
        How::Timeout => ("TIMEOUT", 5),
        How::Extra(_) => ("EXTRA", 1),
    };
    let text = match answer.how {
        How::Extra(i) => out.extra.get(i).map(|label| format!("{label}\n")).unwrap_or_default(),
        How::Timeout if matches!(dialog.kind, Kind::Password { .. } | Kind::Color { .. }) => String::new(),
        How::Ok | How::Timeout => value(out, &answer.value),
        How::No | How::Cancel | How::Closed => String::new(),
    };
    (text.into_bytes(), code(&out.vars, what, default))
}

fn value(out: &Out, value: &Value) -> String {
    match value {
        Value::Text(text) => format!("{text}\n"),
        Value::UserPass { user, pass } => format!("{user}|{pass}\n"),
        Value::Number(_) => number(value),
        Value::Date { year, month, day } => date(out, *year, *month, *day) + "\n",
        Value::Color(rgba) => color(out, *rgba) + "\n",
        Value::None | Value::Rows(_) | Value::Fields(_) | Value::Files { .. } => String::new(),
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
