//! An answer as kdialog's output and exit code.

use super::args::{Mode, Options};
use super::build::DATE_FORMAT;
use crate::request::{Answer, How, Value};
use crate::text::qt_date;
use std::ffi::CString;
use std::fmt::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// What the options say about the output.
#[derive(Debug, Default)]
pub struct Out {
    pub mode: Mode,
    multiple: bool,
    separate: bool,
    format: Option<String>,
    date_format: Option<String>,
}

impl Out {
    pub fn new(mode: Mode, options: &Options) -> Out {
        Out {
            mode,
            multiple: options.has("multiple"),
            separate: options.has("separate-output"),
            format: options.value("format"),
            date_format: options.value("dateformat"),
        }
    }
}

pub fn output(out: &Out, answer: &Answer) -> (Vec<u8>, i32) {
    if out.mode.is_message() {
        let code = match answer.how {
            How::Ok => 0,
            How::No => 1,
            _ => 2,
        };
        return (Vec::new(), code);
    }
    let accepted = (answer.how == How::Ok).then(|| value(out, &answer.value)).flatten();
    let code = if accepted.is_some() { 0 } else { 1 };
    let bytes = accepted.unwrap_or_else(|| match (out.mode, &answer.value) {
        // The text as it is, even then.
        (Mode::TextInputBox, Value::Text(text)) => line(text),
        (Mode::InputBox | Mode::Password | Mode::NewPassword | Mode::ImgInputBox | Mode::TextInputBox | Mode::ComboBox | Mode::RadioList, _) => line(""),
        _ => Vec::new(),
    });
    (bytes, code)
}

fn line(text: &str) -> Vec<u8> {
    format!("{text}\n").into_bytes()
}

/// What is printed on OK; None if there is nothing chosen that has to be.
fn value(out: &Out, value: &Value) -> Option<Vec<u8>> {
    Some(match value {
        Value::Rows(rows) if out.mode == Mode::CheckList => {
            // After the state.
            let tags = rows.iter().filter_map(|row| row.get(1));
            if out.separate {
                tags.filter(|tag| !tag.is_empty()).flat_map(|tag| line(tag)).collect()
            } else if rows.is_empty() {
                Vec::new()
            } else {
                line(&tags.map(|tag| format!("\"{tag}\" ")).collect::<String>())
            }
        }
        Value::Rows(rows) => line(rows.first()?.get(usize::from(out.mode == Mode::RadioList))?),
        Value::Text(text) => line(text),
        Value::Number(n) => line(&format!("{n:.0}")),
        Value::Date { year, month, day } => line(&qt_date(out.date_format.as_deref().unwrap_or(DATE_FORMAT), *year, *month, *day)),
        Value::Color([r, g, b, _]) => line(&match &out.format {
            None => format!("#{r:02x}{g:02x}{b:02x}"),
            Some(format) => formatted(&format.replace('*', ""), [*r, *g, *b]).unwrap_or_else(|| "Invalid format pattern".into()),
        }),
        Value::Files { paths, .. } => {
            let paths = paths.iter().map(|path| if matches!(out.mode, Mode::GetOpenUrl | Mode::GetSaveUrl) { url(path) } else { path.as_os_str().as_bytes().to_vec() });
            if out.multiple && !out.separate && matches!(out.mode, Mode::GetOpenUrl | Mode::GetOpenFilename) {
                let mut all: Vec<u8> = paths.flat_map(|path| [&path[..], b" "].concat()).collect();
                all.push(b'\n');
                all
            } else {
                paths.flat_map(|path| [&path[..], b"\n"].concat()).collect()
            }
        }
        // The text and the pictures have nothing to answer.
        _ => Vec::new(),
    })
}

/// A `file://` URL as QUrl shows it: more is left as it is than in `places::to_uri`.
fn url(path: &Path) -> Vec<u8> {
    let mut url = String::from("file://");
    for chunk in path.as_os_str().as_bytes().utf8_chunks() {
        for c in chunk.valid().chars() {
            if c.is_ascii_control() || "\"#%<>?[\\]^`{|}".contains(c) {
                let _ = write!(url, "%{:02X}", u32::from(c));
            } else {
                url.push(c);
            }
        }
        for b in chunk.invalid() {
            let _ = write!(url, "%{b:02X}");
        }
    }
    url.into_bytes()
}

const INTEGERS: &str = "diouxX";
const FLOATS: &str = "efgEFG";

/// `--format`: the pattern with the three numbers in it, None unless it has exactly three places
/// for whole numbers or else for fractions.
fn formatted(format: &str, rgb: [u8; 3]) -> Option<String> {
    let kind = [INTEGERS, FLOATS].into_iter().find(|kind| {
        let (mut count, mut rest) = (0, format);
        while let Some(at) = rest.find('%') {
            rest = &rest[at..];
            let length = conversion(rest, kind);
            count += usize::from(length.is_some());
            rest = &rest[length.unwrap_or(1)..];
        }
        count == 3
    })?;
    let mut out = String::new();
    let mut numbers = rgb.into_iter();
    let mut rest = format;
    while let Some(c) = rest.chars().next() {
        let length = if rest.starts_with("%%") {
            out.push('%');
            2
        } else if let Some((length, number)) = conversion(rest, kind).and_then(|length| Some((length, numbers.next()?))) {
            out.push_str(&printf(&rest[..length], kind, number));
            length
        } else {
            out.push(c);
            c.len_utf8()
        };
        rest = &rest[length..];
    }
    Some(out)
}

/// The length of the printf conversion `s` starts with, by kdialog's rule for one.
fn conversion(s: &str, kind: &str) -> Option<usize> {
    let digits = |s: &str| s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let after = s.strip_prefix('%')?;
    let after = after.strip_prefix('#').unwrap_or(after);
    let after = after.strip_prefix(['+', '-']).unwrap_or(after);
    let after = &after[after.len() - digits(after)..];
    let after = after.strip_prefix('.').unwrap_or(after);
    let after = &after[after.len() - digits(after)..];
    let sizes: &[&str] = if kind == INTEGERS { &["ll", "hh", "l", "h"] } else { &["l"] };
    let after = sizes.iter().find_map(|size| after.strip_prefix(size)).unwrap_or(after);
    let after = after.strip_prefix(|c| kind.contains(c))?;
    Some(s.len() - after.len())
}

/// `conversion` is one that `conversion()` found, of `kind`.
fn printf(conversion: &str, kind: &str, number: u8) -> String {
    // The number is passed as an int, or as a double.
    let Ok(format) = CString::new(conversion.replace('l', "")) else { return String::new() };
    let print = |buffer: *mut libc::c_char, size: usize| {
        // SAFETY: the format has one conversion, for the type passed; `buffer` holds `size` bytes.
        unsafe {
            if kind == INTEGERS {
                libc::snprintf(buffer, size, format.as_ptr(), libc::c_int::from(number))
            } else {
                // Qt holds a colour's parts as floats.
                libc::snprintf(buffer, size, format.as_ptr(), f64::from(f32::from(number) / 255.0))
            }
        }
    };
    let Ok(length) = usize::try_from(print(std::ptr::null_mut(), 0)) else { return String::new() };
    let mut buffer = vec![0_u8; length + 1];
    print(buffer.as_mut_ptr().cast(), buffer.len());
    buffer.truncate(length);
    String::from_utf8_lossy(&buffer).into_owned()
}
