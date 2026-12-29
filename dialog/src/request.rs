//! What a dialog shows and what the user answered: every front-end speaks these types.

use rustop_common::dialog::markup;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    pub s: String,
    pub markup: bool,
    /// Qt's reading of markup, not Pango's, which is strict.
    pub lenient: bool,
}

impl Text {
    /// None if it is no markup, or not well-formed: then it is shown as it is.
    pub fn parsed(&self) -> Option<Vec<markup::Span>> {
        let parse = if self.lenient { markup::parse_lenient } else { markup::parse };
        self.markup.then(|| parse(&self.s)).flatten()
    }
}

/// How a dialog ended; for a button, what pressing it means.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum How {
    Ok,
    No,
    Cancel,
    #[default]
    Closed,
    Timeout,
    Extra(usize),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Button {
    pub label: String,
    pub how: How,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dialog {
    pub title: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// Seconds.
    pub timeout: Option<u32>,
    /// Left to right.
    pub buttons: Vec<Button>,
    /// Enter presses it.
    pub default: Option<usize>,
    /// Has a close button, and Escape closes it.
    pub closable: bool,
    pub kind: Kind,
}

impl Default for Dialog {
    fn default() -> Dialog {
        let kind = Kind::Message { icon: Icon::None, text: Text::default(), details: None, wrap: true, dont_again: false };
        Dialog { title: String::new(), width: None, height: None, timeout: None, buttons: Vec::new(), default: None, closable: true, kind }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Icon {
    #[default]
    None,
    Info,
    Warning,
    Error,
    Question,
    Password,
    /// A file path or an icon name.
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Message { icon: Icon, text: Text, details: Option<String>, wrap: bool, dont_again: bool },
    Entry { text: Text, value: String, hide: bool, choices: Vec<String>, free: bool, number: Option<Number> },
    Password { text: Text, username: bool, verify: bool },
    List(List),
    Progress { text: Text, percent: f32, pulsate: bool, auto_close: bool, time_remaining: bool },
    Scale { text: Text, value: i64, min: i64, max: i64, step: i64, hide_value: bool },
    Calendar { text: Text, year: i32, month: u32, day: u32 },
    Color { rgba: [u8; 4], palette: bool, alpha: bool },
    TextView {
        /// Above the text.
        #[serde(default)]
        prompt: Text,
        text: String,
        editable: bool,
        checkbox: Option<String>,
        auto_scroll: bool,
        wrap: bool,
        font_size: Option<f32>,
        entry: bool,
    },
    Picture {
        #[serde(with = "paths")]
        path: PathBuf,
        text: Option<Text>,
        entry: bool,
    },
    Form { text: Text, fields: Vec<Field> },
    Files(Files),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Number {
    Int(i64),
    Float(f64),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Select {
    #[default]
    One,
    Many,
    Check,
    Radio,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub text: Text,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub select: Select,
    /// Column 0 is the check state ("true", any case), drawn as a box.
    pub state_column: bool,
    /// Column 0 (after the state column) is a picture's path.
    pub image_column: bool,
    pub hidden: Vec<usize>,
    pub show_header: bool,
    pub editable: bool,
    pub preselect: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Field {
    Entry { label: String, value: String },
    Password { label: String },
    Multiline { label: String },
    Calendar { label: String },
    Combo { label: String, values: Vec<String>, value: Option<String>, free: bool },
    List { label: String, columns: Vec<String>, rows: Vec<Vec<String>>, show_header: bool, preselect: Option<usize> },
    Checkbox { label: String },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum FilesMode {
    #[default]
    Open,
    OpenMany,
    Save,
    Folder,
    Folders,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Files {
    pub mode: FilesMode,
    #[serde(with = "paths")]
    pub folder: Option<PathBuf>,
    /// Not a `String`: a name can be any bytes.
    pub name: Option<OsString>,
    pub filters: Vec<Filter>,
    pub filter: usize,
    /// The label of the button that accepts, if it is not Open or Save.
    pub accept: Option<String>,
}

impl Files {
    /// Cancel, and the one that accepts.
    pub fn buttons(&self) -> Vec<Button> {
        let accept = self.accept.as_deref().filter(|label| !label.is_empty());
        let accept = accept.unwrap_or(if self.mode == FilesMode::Save { "Save" } else { "Open" });
        vec![Button { label: "Cancel".into(), how: How::Cancel }, Button { label: accept.into(), how: How::Ok }]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Value {
    #[default]
    None,
    Text(String),
    Number(f64),
    Date { year: i32, month: u32, day: u32 },
    Color([u8; 4]),
    /// The chosen rows with the cells they were given, as they are now: a row can be short.
    Rows(Vec<Vec<String>>),
    UserPass { user: String, pass: String },
    Fields(Vec<Value>),
    Files {
        #[serde(with = "paths")]
        paths: Vec<PathBuf>,
        filter: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub how: How,
    pub value: Value,
    pub dont_again: bool,
}

/// Why a front-end shows no dialog.
#[derive(Debug, PartialEq)]
pub struct Fail {
    pub stderr: String,
    pub code: i32,
}

/// What a feeder thread sends to an open dialog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Update {
    Row(Vec<String>),
    Percent(f32),
    Label(Text),
    Pulsate(bool),
    Append(String),
    Buttons(Vec<Button>),
    Done,
    Close(How),
}

/// Paths as `OsString`s: serde refuses a `PathBuf` that is not UTF-8.
mod paths {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
    use std::{ffi::OsString, path::PathBuf};

    pub trait Paths {
        type Os: Serialize + DeserializeOwned;
        fn to_os(&self) -> Self::Os;
        fn from_os(os: Self::Os) -> Self;
    }
    impl Paths for PathBuf {
        type Os = OsString;
        fn to_os(&self) -> OsString {
            self.into()
        }
        fn from_os(os: OsString) -> PathBuf {
            os.into()
        }
    }
    impl Paths for Option<PathBuf> {
        type Os = Option<OsString>;
        fn to_os(&self) -> Self::Os {
            self.as_ref().map(OsString::from)
        }
        fn from_os(os: Self::Os) -> Self {
            os.map(PathBuf::from)
        }
    }
    impl Paths for Vec<PathBuf> {
        type Os = Vec<OsString>;
        fn to_os(&self) -> Self::Os {
            self.iter().map(OsString::from).collect()
        }
        fn from_os(os: Self::Os) -> Self {
            os.into_iter().map(PathBuf::from).collect()
        }
    }

    pub fn serialize<P: Paths, S: Serializer>(p: &P, s: S) -> Result<S::Ok, S::Error> {
        p.to_os().serialize(s)
    }
    pub fn deserialize<'de, P: Paths, D: Deserializer<'de>>(d: D) -> Result<P, D::Error> {
        P::Os::deserialize(d).map(P::from_os)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dialog_survives_json() {
        let d = Dialog { title: "T".into(), timeout: Some(3), default: Some(1),
            buttons: vec![Button { label: "No".into(), how: How::Cancel }, Button { label: "Yes".into(), how: How::Ok }],
            kind: Kind::Message { icon: Icon::Question, text: Text { s: "Sure?".into(), markup: true, ..Default::default() }, details: None, wrap: true, dont_again: false },
            ..Default::default() };
        let json = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Dialog>(&json).unwrap(), d);
    }
    #[test]
    fn a_text_is_read_as_it_asks() {
        let shown = |markup, lenient| {
            let text = Text { s: "<b>AT&T</b>".into(), markup, lenient };
            text.parsed().map(|spans| spans.into_iter().map(|s| (s.text, s.bold)).collect::<Vec<_>>())
        };
        assert_eq!(shown(true, true), Some(vec![("AT&T".into(), true)]));
        assert_eq!((shown(true, false), shown(false, true)), (None, None));
    }
    #[test]
    fn missing_fields_take_defaults() {
        let d: Dialog = serde_json::from_str(r#"{"title":"x","kind":{"Scale":{"text":{"s":"v","markup":false},"value":3,"min":0,"max":10,"step":1,"hide_value":false}}}"#).unwrap();
        assert!(matches!(&d.kind, Kind::Scale { text, .. } if !text.lenient));
        assert!(d.closable && d.buttons.is_empty() && d.timeout.is_none());
    }
    #[test]
    fn paths_that_are_not_utf8_survive_json() {
        use std::os::unix::ffi::OsStringExt;
        let p = std::path::PathBuf::from(std::ffi::OsString::from_vec(vec![b'/', 0xff, b'a']));
        let a = Answer { how: How::Ok, value: Value::Files { paths: vec![p.clone()], filter: 0 }, dont_again: false };
        assert_eq!(serde_json::from_str::<Answer>(&serde_json::to_string(&a).unwrap()).unwrap(), a);
        for kind in [
            Kind::Picture { path: p.clone(), text: None, entry: false },
            Kind::Files(Files { name: Some(p.clone().into()), folder: Some(p), ..Default::default() }),
            Kind::Files(Files::default()),
        ] {
            assert_eq!(serde_json::from_str::<Kind>(&serde_json::to_string(&kind).unwrap()).unwrap(), kind);
        }
    }
}
