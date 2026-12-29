//! What a dialog reads from stdin.

use super::args::SPACE;
use super::{Dialect, build};
use crate::app::Feeder;
use crate::process::complain;
use crate::request::{Text, Update};
use crate::text::{MOST, compress};
use std::io::{BufRead, ErrorKind};

#[derive(Clone, Debug, PartialEq)]
pub enum Stdin {
    None,
    Progress,
    ListCells { columns: usize },
    Text { editable: bool },
}

/// The bytes kept of a line.
const LONGEST: usize = 1 << 20;
/// U+2029, the paragraph separator.
const SEPARATOR: [u8; 3] = [0xe2, 0x80, 0xa9];

/// Reads `input` until its end and feeds the dialog. A line is lossy UTF-8.
pub fn run(stdin: Stdin, dialect: Dialect, input: impl BufRead, feeder: Feeder) {
    match stdin {
        Stdin::None => {}
        Stdin::Progress => lines(dialect, input).flat_map(|line| progress_line(dialect, &line)).for_each(|u| feeder.send(u)),
        Stdin::ListCells { columns } => {
            let mut row = Vec::new();
            for cell in lines(dialect, input) {
                row.push(if dialect == Dialect::Zenity { cell.trim_end_matches(SPACE).to_owned() } else { cell });
                if row.len() >= columns {
                    feeder.send(Update::Row(std::mem::take(&mut row)));
                }
            }
            if !row.is_empty() {
                feeder.send(Update::Row(row));
            }
        }
        Stdin::Text { editable } => text(input, editable, &feeder),
    }
    feeder.send(Update::Done);
}

/// One progress line → the updates it causes.
pub fn progress_line(dialect: Dialect, line: &str) -> Vec<Update> {
    let zenity = dialect == Dialect::Zenity;
    if let Some(label) = line.strip_prefix('#') {
        let label = label.trim_matches(SPACE);
        return vec![Update::Label(Text { s: if zenity { compress(label) } else { label.into() }, markup: true, lenient: !zenity })];
    }
    if zenity && line.starts_with("pulsate") {
        let on = |(_, value): (&str, &str)| !value.trim_start_matches(SPACE).eq_ignore_ascii_case("false");
        return line.split_once(':').map(|value| Update::Pulsate(on(value))).into_iter().collect();
    }
    let percent = if !line.starts_with(|c: char| c.is_ascii_digit()) {
        None
    } else if zenity {
        number(line)
    } else {
        line.split(|c: char| !c.is_ascii_digit()).next().and_then(|digits| digits.parse::<i32>().ok()).map(|n| n as f32)
    };
    percent.map(|p| Update::Percent(p.min(100.0))).into_iter().collect()
}

/// zenity's reading of a number: whatever is no digit is skipped, `5/10` is 510.
fn number(line: &str) -> Option<f32> {
    let mut point = false;
    let digits = line.chars().filter_map(|c| match c {
        '.' | ',' => (!std::mem::replace(&mut point, true)).then_some('.'),
        _ => c.is_ascii_digit().then_some(c),
    });
    digits.collect::<String>().parse().ok()
}

/// The lines of `input`. zenity's end as GLib ends them: with `\n`, `\r`, `\r\n`, a NUL or
/// U+2029; qarma's with `\n`.
fn lines<R: BufRead>(dialect: Dialect, input: R) -> Lines<R> {
    Lines { input, glib: dialect == Dialect::Zenity, after_return: false }
}

struct Lines<R> {
    input: R,
    glib: bool,
    /// The last line ended with `\r`: a `\n` that follows belongs to it.
    after_return: bool,
}

impl<R: BufRead> Iterator for Lines<R> {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        let mut line = Vec::new();
        let mut begun = false;
        while let Some(chunk) = chunk(&mut self.input) {
            if std::mem::take(&mut self.after_return) && chunk[0] == b'\n' {
                self.input.consume(1);
                continue;
            }
            begun = true;
            // U+2029's last byte, which other letters have too.
            let last = SEPARATOR[2];
            let end = chunk.iter().position(|&b| b == b'\n' || self.glib && (b == b'\r' || b == 0 || b == last));
            let part = &chunk[..end.unwrap_or(chunk.len())];
            let by = end.map(|i| chunk[i]);
            line.extend_from_slice(&part[..part.len().min(LONGEST - line.len())]);
            self.after_return = by == Some(b'\r');
            let used = part.len() + usize::from(end.is_some());
            self.input.consume(used);
            match by {
                None => {}
                Some(b) if b == last => {
                    if line.ends_with(&SEPARATOR[..2]) {
                        line.truncate(line.len() - 2);
                        break;
                    }
                    if line.len() < LONGEST {
                        line.push(b);
                    }
                }
                Some(_) => break,
            }
        }
        begun.then(|| String::from_utf8_lossy(&line).into_owned())
    }
}

/// The bytes there are, once there are some; None at the end.
fn chunk(input: &mut impl BufRead) -> Option<&[u8]> {
    loop {
        match input.fill_buf() {
            Ok(_) => break,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    // What was read is still there: this reads no more.
    input.fill_buf().ok().filter(|chunk| !chunk.is_empty())
}

fn text(mut input: impl BufRead, editable: bool, feeder: &Feeder) {
    let mut held = Vec::new();
    // An editable view keeps all it gets.
    let mut room = if editable { MOST } else { usize::MAX };
    let mut full = false;
    while let Some(chunk) = chunk(&mut input) {
        let length = chunk.len();
        let kept = length.min(room);
        held.extend_from_slice(&chunk[..kept]);
        input.consume(length);
        if editable {
            room -= kept;
        }
        // The rest is read all the same, or whoever writes it would wait for ever.
        if kept < length && !std::mem::replace(&mut full, true) {
            complain("rustop-dialog: more than 64 MiB of text to edit, the rest is left out\n");
        }
        let (text, cut) = decode(&held);
        held = cut.to_vec();
        if !text.is_empty() {
            feeder.send(Update::Append(text));
        }
    }
    if !held.is_empty() && !full {
        feeder.send(Update::Append(latin(&held)));
    }
}

/// UTF-8, and each byte that is none as ISO-8859-1. Also the start of a letter cut off at the end.
fn decode(bytes: &[u8]) -> (String, &[u8]) {
    let mut text = String::new();
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => return (text + valid, &[]),
            Err(e) => {
                let (valid, bad) = rest.split_at(e.valid_up_to());
                text += &String::from_utf8_lossy(valid);
                let Some(length) = e.error_len() else { return (text, bad) };
                text += &latin(&bad[..length]);
                rest = &bad[length..];
            }
        }
    }
}

fn latin(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

/// A whole file's text.
pub fn decode_all(bytes: &[u8]) -> String {
    let (text, cut) = decode(bytes);
    text + &latin(cut)
}

/// `--notification --listen`: gives each notification's icon, title and body to `send`.
pub fn listen(dialect: Dialect, input: impl BufRead, icon: &str, mut send: impl FnMut(&str, &str, &str)) {
    let zenity = dialect == Dialect::Zenity;
    let mut icon = icon.to_owned();
    for line in lines(dialect, input) {
        let Some((command, value)) = line.split_once(':') else {
            complain("Could not parse command from stdin\n");
            continue;
        };
        let (command, value) =
            if zenity { (command.trim_matches(SPACE).to_ascii_lowercase(), value.trim_start_matches(SPACE)) } else { (command.to_owned(), value) };
        match command.as_str() {
            "message" | "tooltip" => match build::message(dialect, value) {
                Some((title, body)) => send(&icon, &title, &body),
                None => complain("Could not parse message\n"),
            },
            "icon" if zenity => icon = value.into(),
            "visible" if zenity => {}
            // shortcut: what the notifications look like is not passed on, give `send` hints once somebody needs them.
            "hints" if !zenity => {}
            _ => complain(&format!("Unknown command '{command}'\n")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// What a reader sends for `input`.
    fn sent(stdin: Stdin, dialect: Dialect, input: impl Into<Vec<u8>>) -> Vec<Update> {
        let (feeder, rx) = Feeder::for_test();
        run(stdin, dialect, Cursor::new(input.into()), feeder);
        rx.try_iter().collect()
    }

    #[test]
    fn zenity_progress_lines() {
        use Update::*;
        let z = |l: &str| progress_line(Dialect::Zenity, l);
        assert_eq!(z("42"), [Percent(42.0)]);
        assert_eq!(z("50%"), [Percent(50.0)]);
        assert_eq!(z("5/10"), [Percent(100.0)]);
        assert_eq!(z("12.5"), [Percent(12.5)]);
        assert_eq!(z("# Unpacking <b>x</b>"), [Label(Text { s: "Unpacking <b>x</b>".into(), markup: true, ..Default::default() })]);
        assert_eq!(z("pulsate:false"), [Pulsate(false)]);
        assert_eq!(z("pulsate:FALSE"), [Pulsate(false)]);
        assert_eq!(z("pulsate:yes"), [Pulsate(true)]);
        for ignored in ["pulsate", " 5", "-5", "abc", ""] { assert!(z(ignored).is_empty(), "{ignored:?}"); }

        assert_eq!(z("pulsate:  false"), [Pulsate(false)]);
        assert_eq!(z("12,5"), [Percent(12.5)]);
        assert_eq!(z("1.2.5"), [Percent(1.25)]);
        assert_eq!(z("7."), [Percent(7.0)]);
        assert_eq!(z(&"9".repeat(500)), [Percent(100.0)]);
        assert_eq!(z(&format!("7.{}", "0".repeat(500))), [Percent(7.0)]);
        assert_eq!(z(r"#  a\nb "), [Label(Text { s: "a\nb".into(), markup: true, ..Default::default() })]);
        assert_eq!(z("#"), [Label(Text { s: String::new(), markup: true, ..Default::default() })]);
    }
    #[test]
    fn qarma_progress_lines() {
        let q = |l: &str| progress_line(Dialect::Qarma, l);
        assert_eq!(q("50.7"), [Update::Percent(50.0)]);
        assert!(q("pulsate:true").is_empty());

        assert_eq!(q("5/10"), [Update::Percent(5.0)]);
        assert_eq!(q("101"), [Update::Percent(100.0)]);
        for ignored in ["", "-5", "abc", " 5", "99999999999"] { assert!(q(ignored).is_empty(), "{ignored:?}"); }
        assert_eq!(q(r"#a\nb"), [Update::Label(Text { s: r"a\nb".into(), markup: true, lenient: true })]);
    }
    #[test]
    fn bad_stdin_does_not_stop_the_reader() {
        let (f, rx) = Feeder::for_test();
        let mut input = Vec::from(&b"10\n\xff\xfe\n"[..]);
        input.extend(std::iter::repeat_n(b'x', 3 << 20)); input.extend(b"\n90\n");
        run(Stdin::Progress, Dialect::Zenity, Cursor::new(input), f);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Update::Percent(10.0), Update::Percent(90.0), Update::Done]);
    }
    #[test]
    fn list_cells_become_rows() {
        let (f, rx) = Feeder::for_test();
        run(Stdin::ListCells { columns: 2 }, Dialect::Zenity, Cursor::new("a\nb  \nc\n"), f);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Update::Row(vec!["a".into(), "b".into()]), Update::Row(vec!["c".into()]), Update::Done]);
    }

    #[test]
    fn lines_end_as_glib_ends_them() {
        let cells = |dialect, input: &str| -> Vec<String> {
            sent(Stdin::ListCells { columns: 1 }, dialect, input).into_iter().filter_map(|u| if let Update::Row(row) = u { row.into_iter().next() } else { None }).collect()
        };
        assert_eq!(cells(Dialect::Zenity, "a\r\nb\rc\n\n  d \t"), ["a", "b", "c", "", "  d"]);
        assert_eq!(cells(Dialect::Zenity, "a b\0c\0"), ["a b", "c"]); // find -print0
        assert_eq!(cells(Dialect::Zenity, "a\u{2029}b\u{a9}\u{2028}c"), ["a", "b\u{a9}\u{2028}c"]);
        assert_eq!(cells(Dialect::Qarma, "a \n\nb"), ["a ", "", "b"]);
        assert_eq!(cells(Dialect::Qarma, "a\r\nb\rc\0d\u{2029}"), ["a\r", "b\rc\0d\u{2029}"]);
        assert!(cells(Dialect::Zenity, "").is_empty());
        // The bytes of a line's end can come apart.
        let apart = std::io::BufReader::with_capacity(1, Cursor::new("ab\r\ncd\u{2029}ef"));
        assert_eq!(lines(Dialect::Zenity, apart).collect::<Vec<_>>(), ["ab", "cd", "ef"]);
        let long = lines(Dialect::Zenity, Cursor::new("x".repeat(LONGEST + 9))).next();
        assert_eq!(long.map(|l| l.len()), Some(LONGEST));
    }

    #[test]
    fn text_arrives_whole() {
        let (feeder, rx) = Feeder::for_test();
        // Letters cut apart, an ISO-8859-1 one, and one that never ends.
        let input = std::io::BufReader::with_capacity(1, Cursor::new(b"a\r\n\xf0\x9f\x8e\x89\xc3\xa9 \xe9 \xe2\x82".to_vec()));
        run(Stdin::Text { editable: false }, Dialect::Zenity, input, feeder);
        let text: String = rx.try_iter().filter_map(|u| if let Update::Append(text) = u { Some(text) } else { None }).collect();
        assert_eq!(text, "a\r\n\u{1f389}é é \u{e2}\u{82}");
    }

    #[test]
    fn a_text_to_edit_has_a_limit() {
        for editable in [true, false] {
            let (feeder, rx) = Feeder::for_test();
            let input = std::io::BufReader::with_capacity(1 << 16, std::io::Read::take(std::io::repeat(b'x'), MOST as u64 + 100_000));
            let reader = std::thread::spawn(move || run(Stdin::Text { editable }, Dialect::Zenity, input, feeder));
            let got: usize = rx.iter().map(|u| if let Update::Append(text) = u { text.len() } else { 0 }).sum();
            reader.join().unwrap();
            assert_eq!(got, if editable { MOST } else { MOST + 100_000 });
        }
    }

    #[test]
    fn listening() {
        let heard = |dialect, input: &str| {
            let mut all = Vec::new();
            listen(dialect, Cursor::new(input), "", |icon, title, body| all.push([icon, title, body].map(str::to_owned)));
            all
        };
        let input = "tooltip: early\nICON: mail\n Message :  T\\nB\nvisible: false\nbogus: x\nno colon\nmessage:\nmessage: a:b";
        assert_eq!(heard(Dialect::Zenity, input), [["", "early", ""], ["mail", "T", "B"], ["mail", "a:b", ""]]);
        assert_eq!(heard(Dialect::Qarma, "icon:x\nMessage:no\nmessage: a\\nb"), [["", " a\\nb", " a\\nb"]]);
    }
}
