//! The zenity and qarma front-ends: arguments in, a dialog out; an answer in, stdout and an exit
//! code out. The contract is `docs/superpowers/research/2026-12-28-cli-contracts.md`.

mod args;
mod build;
mod colour;
mod feed;
mod print;

use crate::app;
use crate::request::{Dialog, Fail, How, Value};
use args::{Mode, Read};
use chrono::Datelike;
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Zenity,
    Qarma,
}

pub struct Env {
    /// The `ZENITY_*` and `DIALOG_*` ones are read.
    pub vars: Vec<(String, String)>,
    pub today: (i32, u32, u32),
}

#[derive(Debug, PartialEq)]
#[allow(dead_code, reason = "Tasks 7 and 8 make the last two")]
pub enum Action {
    Show(Box<Dialog>),
    /// To stdout.
    Print(String),
    Notify { title: String, body: String, icon: String, listen: bool },
    /// To the real program.
    HandOver,
}

#[derive(Debug)]
#[allow(dead_code, reason = "Task 7 reads the last two and the dialect")]
pub struct Invocation {
    pub dialect: Dialect,
    pub action: Action,
    pub out: print::Out,
    /// For stderr, each with its line end.
    pub warnings: Vec<String>,
    pub stdin: feed::Stdin,
    pub auto_kill: bool,
}

/// After the line with the program's name.
const USAGE: &str = "
Modes:
  --info, --warning, --error, --question   show a message
  --entry                                  ask for a line of text
  --password                               ask for a password
  --scale                                  ask for a number
  --calendar                               ask for a date
  --color-selection                        ask for a colour
  --version                                print the version

Every mode takes --title, --width, --height, --timeout, --ok-label, --cancel-label and
--extra-button. The dialogs are drawn by rustop-dialog; the options are zenity's.
";

pub fn parse(dialect: Dialect, args: &[String], env: &Env) -> Result<Invocation, Fail> {
    let out = |options: &args::Options| print::Out::new(dialect, options, env);
    let invocation = |action, out, warnings| Invocation { dialect, action, out, warnings, stdin: feed::Stdin::None, auto_kill: false };
    let options = match args::read(args)? {
        Read::Help => {
            let name = if dialect == Dialect::Zenity { "zenity" } else { "qarma" };
            let usage = format!("Usage: {name} MODE [OPTION...]\n{USAGE}");
            return Ok(invocation(Action::Print(usage), out(&Default::default()), Vec::new()));
        }
        Read::Options(options) => options,
    };
    let mut warnings = Vec::new();
    let action = args::mode(dialect, &options, &mut warnings).and_then(|mode| {
        Ok(match mode {
            Mode::Version => Action::Print(if dialect == Dialect::Zenity { "4.2.2\n" } else { "1.1.0\n" }.into()),
            mode => Action::Show(Box::new(build::dialog(dialect, mode, &options, env, &mut warnings)?)),
        })
    });
    match action {
        Ok(action) => Ok(invocation(action, out(&options), warnings)),
        Err(fail) => Err(Fail { stderr: warnings.concat() + &fail.stderr, ..fail }),
    }
}

/// The process: parse, warnings to stderr, show, print, exit code.
pub fn main(dialect: Dialect, args: Vec<String>) -> i32 {
    // Whoever reads the output may be gone.
    let print = |bytes: &[u8]| {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(bytes).and_then(|()| stdout.flush());
    };
    let complain = |text: &str| {
        let _ = std::io::stderr().write_all(text.as_bytes());
    };
    let now = chrono::Local::now();
    let vars = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.to_string_lossy().into_owned())));
    let env = Env { vars: vars.collect(), today: (now.year(), now.month(), now.day()) };
    let invocation = match parse(dialect, &args, &env) {
        Ok(invocation) => invocation,
        Err(fail) => {
            complain(&fail.stderr);
            return fail.code;
        }
    };
    complain(&invocation.warnings.concat());
    let dialog = match invocation.action {
        Action::Show(dialog) => dialog,
        Action::Print(text) => {
            print(text.as_bytes());
            return 0;
        }
        // `parse` makes neither yet.
        Action::Notify { .. } | Action::HandOver => return 1,
    };
    let mut hooks = app::Hooks::default();
    if invocation.out.partial {
        hooks.changed = Some(Box::new(move |value: &Value| print(print::number(value).as_bytes())));
    }
    match app::run((*dialog).clone(), hooks) {
        Ok(answer) => {
            let (bytes, code) = print::output(&invocation.out, &answer, &dialog);
            print(&bytes);
            code
        }
        Err(e) => {
            complain(&format!("rustop-dialog: {e}\n"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::print::output;
    use super::*;
    use crate::request::{Answer, How, Icon, Kind, Value};

    const UNAVAILABLE: &str = "This option is not available. Please see --help for all possible usages.\n";
    const TWO: &str = "Two or more dialog options specified\n";

    fn env() -> Env {
        Env { vars: Vec::new(), today: (2026, 12, 28) }
    }
    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }
    fn p(args: &[&str]) -> Result<Invocation, Fail> {
        parse(Dialect::Zenity, &strings(args), &env())
    }
    fn q(args: &[&str]) -> Invocation {
        parse(Dialect::Qarma, &strings(args), &env()).unwrap()
    }
    fn dialog(inv: &Invocation) -> &Dialog {
        let Action::Show(d) = &inv.action else { panic!("{:?}", inv.action) };
        d
    }
    fn show(args: &[&str]) -> Dialog {
        dialog(&p(args).unwrap()).clone()
    }
    fn out(args: &[&str], answer: Answer) -> (Vec<u8>, i32) {
        let inv = p(args).unwrap();
        output(&inv.out, &answer, dialog(&inv))
    }
    fn ok(value: Value) -> Answer {
        Answer { how: How::Ok, value, dont_again: false }
    }
    fn stderr(args: &[&str]) -> String {
        let fail = p(args).unwrap_err();
        assert_eq!(fail.code, 255, "{args:?}");
        fail.stderr
    }

    #[test]
    fn errors_are_the_originals() {
        assert_eq!(p(&[]).unwrap_err(), Fail { stderr: "You must specify a dialog type. See 'zenity --help' for details\n".into(), code: 255 });
        for bad in [
            &["--bogus"][..],
            &["--info", "--width=08"],
            &["--info", "--width=abc"],
            &["--vers"],
            &["--question", "--switch"],
            &["--info", "--switch"],
            &["--info", "--width=1.5"],
            &["--info", "--width="],
            &["--info", "--width=0x"],
            &["--info", "--width=0x-5"],
            &["--info", "--width=+-5"],
            &["--info", "--width=2147483648"],
            &["--info", "--width"],
            &["--info", "--text"],
            &["--info", "-x"],
            &["--info", "--help-bogus"],
            &["--calendar", "--calendar-text=x"],
            &["--info", "--image=x"],
            &["--info", "--display=x"],
            &["--info", "--name=x"],
            &["--info", "--class=x"],
            &["--info", "--gtk-version"],
            &["--text-info", "--html"],
        ] {
            assert_eq!(p(bad).unwrap_err(), Fail { stderr: UNAVAILABLE.into(), code: 255 }, "{bad:?}");
        }
        assert_eq!(p(&["--info", "--entry"]).unwrap_err().stderr, TWO);
        assert_eq!(stderr(&["--version", "--info"]), TWO);
        assert_eq!(p(&["--info", "--day=3"]).unwrap_err().stderr, "--day is not supported for this dialog\n");
        assert_eq!(p(&["--info", "--cancel-label=x"]).unwrap_err().code, 255);
        assert_eq!(p(&["--scale", "--min-value=5", "--max-value=5"]).unwrap_err().code, 255);
        assert_eq!(stderr(&["--scale", "--min-value=5", "--max-value=5"]), "Maximum value must be greater than minimum value.\n");
        assert_eq!(stderr(&["--scale", "--value=101"]), "Value out of range.\n");
        assert_eq!(stderr(&["--scale", "--value=-1"]), "Value out of range.\n");
    }

    #[test]
    fn options_of_another_mode_are_refused() {
        for (mode, option) in [
            ("--info", "--day=0"),
            ("--info", "--month=1"),
            ("--info", "--year=2000"),
            ("--info", "--date-format=%F"),
            ("--forms", "--date-format=%F"),
            ("--info", "--entry-text="),
            ("--password", "--hide-text"),
            ("--info", "--directory"),
            ("--info", "--save"),
            ("--info", "--file-filter=*"),
            ("--info", "--column=A"),
            ("--info", "--checklist"),
            ("--info", "--radiolist"),
            ("--info", "--imagelist"),
            ("--info", "--print-column=1"),
            ("--info", "--hide-column=1"),
            ("--info", "--hide-header"),
            ("--info", "--mid-search"),
            ("--info", "--listen"),
            ("--info", "--pulsate"),
            ("--info", "--percentage=5"),
            ("--info", "--auto-close"),
            ("--info", "--auto-kill"),
            ("--info", "--no-cancel"),
            ("--info", "--time-remaining"),
            ("--info", "--font=Mono"),
            ("--info", "--color=red"),
            ("--info", "--show-palette"),
            ("--entry", "--username"),
            ("--info", "--list-values=a"),
            ("--info", "--column-values=a"),
            ("--info", "--combo-values=a"),
            ("--info", "--show-header"),
            ("--info", "--separator=,"),
            ("--info", "--multiple"),
            ("--info", "--editable"),
            ("--info", "--filename=x"),
            ("--version", "--text=x"),
            ("--about", "--text=x"),
            ("--entry", "--no-wrap"),
            ("--entry", "--ellipsize"),
            ("--text-info", "--ellipsize"),
            ("--info", "--cancel-label=x"),
            ("--warning", "--cancel-label=x"),
            ("--error", "--cancel-label=x"),
            ("--file-selection", "--cancel-label=x"),
        ] {
            let name = option.split('=').next().unwrap();
            for args in [[mode, option], [option, mode]] {
                assert_eq!(stderr(&args), format!("{name} is not supported for this dialog\n"), "{args:?}");
            }
        }
        // Under its group's name too.
        assert_eq!(stderr(&["--info", "--calendar-day=3"]), "--day is not supported for this dialog\n");
        // Before the missing mode is noticed.
        assert_eq!(stderr(&["--day=3"]), "--day is not supported for this dialog\n");
        // zenity checks group by group: the calendar's options come before the second mode.
        assert_eq!(stderr(&["--entry", "--info", "--day=3"]), "--day is not supported for this dialog\n");
        assert_eq!(stderr(&["--calendar", "--entry", "--day=3"]), TWO);
    }

    #[test]
    fn options_of_another_mode_are_ignored() {
        for option in [
            "--icon=x",
            "--no-markup",
            "--default-cancel",
            "--checkbox=x",
            "--auto-scroll",
            "--value=500",
            "--min-value=9",
            "--max-value=1",
            "--step=3",
            "--print-partial",
            "--hide-value",
            "--add-entry=x",
            "--add-password=x",
            "--add-multiline-entry=x",
            "--add-calendar=x",
            "--add-list=x",
            "--add-combo=x",
            // As if they were not given.
            "--day=-1",
            "--percentage=0",
            "--separator=|",
        ] {
            assert_eq!(show(&["--entry", option]), show(&["--entry"]), "{option}");
        }
        assert_eq!(show(&["--color-selection", "--text=x"]), show(&["--color-selection"]));
    }

    #[test]
    fn later_modes_are_known_but_not_available() {
        for args in [
            &["--file-selection", "--save", "--filename=x", "--separator=,", "--file-filter=*.a", "--multiple"][..],
            &["--list", "--column=A", "--separator=,", "--multiple", "--editable", "a", "b"],
            &["--progress", "--percentage=5", "--auto-close"],
            &["--text-info", "--filename=x", "--font=Mono", "--no-wrap", "--editable"],
            &["--notification", "--listen", "--text=x"],
            &["--forms", "--add-entry=x", "--forms-date-format=%F", "--separator=,"],
            &["--about"],
        ] {
            assert_eq!(stderr(args), UNAVAILABLE, "{args:?}");
        }
    }

    #[test]
    fn arguments_are_read_as_glib_reads_them() {
        let text = |args: &[&str]| match show(args).kind {
            Kind::Message { text, .. } => text.s,
            kind => panic!("{kind:?}"),
        };
        assert_eq!(text(&["--info", "--text", "a", "--text=b=c"]), "b=c");
        assert_eq!(text(&["--info=foo", "--text", "--help"]), "--help");
        assert_eq!(text(&["--info", "ignored", "--text=", "-"]), "");
        for (arg, width) in [("0x10", Some(16.0)), ("010", Some(8.0)), (" +12", Some(12.0)), ("0", None), ("-1", None), ("-0x10", None)] {
            assert_eq!(show(&["--info", "--width", arg]).width, width, "{arg:?}");
        }
        // `--` ends the options and is no cell; after `--text` it is the text.
        let choices = |args: &[&str]| match show(args).kind {
            Kind::Entry { choices, .. } => choices,
            kind => panic!("{kind:?}"),
        };
        assert_eq!(choices(&["--entry", "one", "--", "--info", "-x"]), ["one", "--info", "-x"]);
        assert_eq!(text(&["--info", "--text", "--"]), "--");
        // Any option can carry its group's name, except those zenity marks.
        assert_eq!(show(&["--entry", "--entry-entry-text=x"]), show(&["--entry", "--entry-text=x"]));
        assert_eq!(show(&["--entry", "--general-title=x"]).title, "x");
        for name in ["icon-name", "window-icon"] {
            assert_eq!(show(&["--info", &format!("--general-{name}=x")]), show(&["--info", "--icon=x"]), "{name}");
        }
    }

    #[test]
    fn deprecated_options_warn() {
        let warnings = |args: &[&str]| p(args).unwrap().warnings;
        for name in ["window-icon", "icon-name"] {
            let args = ["--info", &format!("--{name}=face-smile")];
            assert_eq!(warnings(&args), [format!("Warning: --{name} is deprecated and will be removed in a future version of zenity; Treating as --icon.\n")]);
            assert!(matches!(show(&args).kind, Kind::Message { icon: Icon::Named(icon), .. } if icon == "face-smile"));
        }
        for (name, arg) in [("attach", "--attach=5"), ("confirm-overwrite", "--confirm-overwrite"), ("hint", "--hint=x")] {
            assert_eq!(warnings(&["--info", arg]), [format!("Warning: --{name} is deprecated and will be removed in a future version of zenity. Ignoring.\n")]);
        }
        for silent in ["--attach=0", "--modal", "--app-id=a.b"] {
            assert!(warnings(&["--info", silent]).is_empty(), "{silent}");
        }
        assert!(stderr(&["--info", "--attach=5", "--day=1"]).starts_with("Warning: --attach"));
        assert!(q(&["--info", "--icon-name=x"]).warnings.is_empty());
    }

    #[test]
    fn question_defaults_and_buttons() {
        let inv = p(&["--question", "--extra-button=Maybe", "--ok-label=_Sure"]).unwrap();
        let Action::Show(d) = &inv.action else { panic!() };
        assert_eq!(d.title, "Question");
        assert_eq!(d.buttons.iter().map(|b| (b.label.as_str(), b.how.clone())).collect::<Vec<_>>(),
                   [("Maybe", How::Extra(0)), ("No", How::Cancel), ("Sure", How::Ok)]);
        assert_eq!(d.default, Some(2));
        assert!(matches!(&d.kind, Kind::Message { text, icon: Icon::Question, .. } if text.s == "Are you sure you want to proceed?" && text.markup));

        assert_eq!(show(&["--question", "--default-cancel"]).default, Some(0));
        let d = show(&["--question", "--switch", "--extra-button=a", "--extra-button=b__c", "--ok-label=x"]);
        assert_eq!(d.buttons.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["a", "b_c"]);
        assert_eq!(d.default, None);
    }

    #[test]
    fn every_mode_has_its_defaults() {
        for (mode, title, text, buttons) in [
            ("--info", "Information", "All updates are complete.", &["OK"][..]),
            ("--warning", "Warning", "Are you sure you want to proceed?", &["OK"]),
            ("--error", "Error", "An error has occurred.", &["OK"]),
            ("--question", "Question", "Are you sure you want to proceed?", &["No", "Yes"]),
            ("--entry", "Add a new entry", "Enter new text:", &["Cancel", "OK"]),
            ("--password", "", "Type your password", &["Cancel", "OK"]),
            ("--scale", "Adjust the scale value", "Adjust the scale value", &["Cancel", "OK"]),
            ("--calendar", "Calendar selection", "Select a date from below.", &["Cancel", "OK"]),
        ] {
            let d = show(&[mode]);
            let (Kind::Message { text: t, .. } | Kind::Entry { text: t, .. } | Kind::Password { text: t, .. } | Kind::Scale { text: t, .. } | Kind::Calendar { text: t, .. }) = &d.kind
            else {
                panic!("{d:?}")
            };
            assert_eq!((d.title.as_str(), t.s.as_str()), (title, text));
            assert_eq!(t.markup, !["--entry", "--password"].contains(&mode), "{mode}");
            assert_eq!(d.buttons.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), buttons);
            assert_eq!(d.default, Some(buttons.len() - 1));
            assert!(d.closable && d.timeout.is_none() && d.width.is_none() && d.height.is_none());
            assert_eq!(show(&[mode, "--title=T"]).title, "T");
        }
        assert!(matches!(show(&["--password", "--username"]).kind, Kind::Password { text, username: true, .. } if text.s == "Type your username and password"));
        assert!(matches!(show(&["--warning"]).kind, Kind::Message { icon: Icon::Warning, wrap: true, .. }));
        assert!(matches!(show(&["--error", "--no-wrap", "--ellipsize"]).kind, Kind::Message { icon: Icon::Error, wrap: false, .. }));
        assert!(matches!(show(&["--info", "--icon=x"]).kind, Kind::Message { icon: Icon::Named(name), .. } if name == "x"));
        let d = show(&["--entry", "--cancel-label=_Back", "--ok-label=Go", "--width=400", "--height=300", "--timeout=3"]);
        assert_eq!((d.buttons[0].label.as_str(), d.buttons[1].label.as_str()), ("Back", "Go"));
        assert_eq!((d.width, d.height, d.timeout), (Some(400.0), Some(300.0), Some(3)));
        for mode in ["--password", "--color-selection"] {
            assert_eq!(show(&[mode, "--width=400", "--height=300", "--timeout=0"]), show(&[mode]));
        }
    }

    #[test]
    fn text_escapes_and_markup() {
        let Action::Show(d) = p(&["--info", r"--text=a\nb"]).unwrap().action else { panic!() };
        assert!(matches!(&d.kind, Kind::Message { text, .. } if text.s == "a\nb"));
        let Action::Show(d) = p(&["--info", "--no-markup", r"--text=a\nb"]).unwrap().action else { panic!() };
        assert!(matches!(&d.kind, Kind::Message { text, .. } if text.s == r"a\nb" && !text.markup));
        assert!(matches!(show(&["--scale", r"--text=a\nb"]).kind, Kind::Scale { text, .. } if text.s == "a\nb" && text.markup));
        assert!(matches!(show(&["--calendar", r"--text=a\nb"]).kind, Kind::Calendar { text, .. } if text.s == "a\nb" && text.markup));
        assert!(matches!(show(&["--entry", r"--text=_a\nb", r"--entry-text=_c\n"]).kind, Kind::Entry { text, value, .. } if text.s == "a\nb" && !text.markup && value == r"_c\n"));
        assert!(matches!(show(&["--password", r"--text=_a\nb"]).kind, Kind::Password { text, .. } if text.s == r"_a\nb" && !text.markup));
        assert_eq!(show(&["--info", r"--title=_a\nb"]).title, r"_a\nb");
    }

    #[test]
    fn entry_is_a_combo_from_two_choices() {
        let k = |a: &[&str]| { let Action::Show(d) = p(a).unwrap().action else { panic!() }; d.kind };
        assert!(matches!(k(&["--entry", "one"]), Kind::Entry { choices, value, .. } if choices.is_empty() && value.is_empty()));
        assert!(matches!(k(&["--entry", "--entry-text=a", "b"]), Kind::Entry { choices, value, free: true, .. } if choices == ["a", "b"] && value == "a"));
        assert!(matches!(k(&["--entry", "a", "b"]), Kind::Entry { choices, value, .. } if choices == ["a", "b"] && value.is_empty()));
        assert!(matches!(k(&["--entry", "--entry-text=a", "--hide-text"]), Kind::Entry { choices, value, hide: true, .. } if choices.is_empty() && value == "a"));
        assert!(matches!(k(&["--entry", "a", "b", "--hide-text"]), Kind::Entry { hide: false, .. }));
    }

    #[test]
    fn scale_options() {
        let kind = show(&["--scale", "--value=5", "--min-value=-10", "--max-value=20", "--step=5", "--hide-value"]).kind;
        assert!(matches!(kind, Kind::Scale { value: 5, min: -10, max: 20, step: 5, hide_value: true, .. }), "{kind:?}");
        assert!(matches!(show(&["--scale"]).kind, Kind::Scale { value: 0, min: 0, max: 100, step: 1, hide_value: false, .. }));
        assert!(p(&["--scale", "--print-partial"]).unwrap().out.partial && !p(&["--scale"]).unwrap().out.partial);
    }

    #[test]
    fn calendar_dates() {
        let date = |args: &[&str]| {
            let inv = p(&[&["--calendar"], args].concat()).unwrap();
            let Kind::Calendar { year, month, day, .. } = dialog(&inv).kind else { panic!() };
            ((year, month, day), inv.warnings.concat())
        };
        let invalid = "Invalid date provided. Falling back to today's date.\n";
        assert_eq!(date(&[]), ((2026, 12, 28), String::new()));
        assert_eq!(date(&["--day=3", "--month=-1"]), ((2026, 12, 3), String::new()));
        assert_eq!(date(&["--day=29", "--month=2", "--year=2024"]), ((2024, 2, 29), String::new()));
        for bad in [&["--day=31", "--month=2"][..], &["--month=13"], &["--day=0"], &["--year=0"], &["--year=10000"]] {
            assert_eq!(date(bad), ((2026, 12, 28), invalid.into()), "{bad:?}");
        }
    }

    #[test]
    fn output_and_exit_codes() {
        assert_eq!(out(&["--entry"], ok(Value::Text("hi".into()))), (b"hi\n".to_vec(), 0));
        assert_eq!(out(&["--entry"], ok(Value::Text(String::new()))), (b"\n".to_vec(), 0));
        assert_eq!(out(&["--password"], ok(Value::Text("p".into()))), (b"p\n".to_vec(), 0));
        assert_eq!(out(&["--password", "--username"], ok(Value::UserPass { user: "u".into(), pass: "p".into() })), (b"u|p\n".to_vec(), 0));
        assert_eq!(out(&["--scale"], ok(Value::Number(42.0))), (b"42\n".to_vec(), 0));
        assert_eq!(out(&["--calendar"], ok(Value::Date { year: 2024, month: 2, day: 3 })), (b"02/03/2024\n".to_vec(), 0));
        assert_eq!(out(&["--calendar", "--date-format=%Y-%m-%d"], ok(Value::Date { year: 2024, month: 2, day: 3 })), (b"2024-02-03\n".to_vec(), 0));
        assert_eq!(out(&["--color-selection"], ok(Value::Color([255, 128, 0, 255]))), (b"rgb(255,128,0)\n".to_vec(), 0));
        for mode in ["--info", "--warning", "--error", "--question"] {
            assert_eq!(out(&[mode], ok(Value::None)), (vec![], 0));
        }
        let how = |h| Answer { how: h, value: Value::Text("cur".into()), dont_again: false };
        assert_eq!(out(&["--entry"], how(How::Cancel)), (vec![], 1));
        assert_eq!(out(&["--entry"], how(How::Closed)), (vec![], 1));
        assert_eq!(out(&["--entry"], how(How::Timeout)), (b"cur\n".to_vec(), 5));
        assert_eq!(out(&["--password"], how(How::Timeout)), (vec![], 5));
        assert_eq!(out(&["--question", "--extra-button=Maybe"], how(How::Extra(0))), (b"Maybe\n".to_vec(), 1));

        let timeout = |value| Answer { how: How::Timeout, value, dont_again: false };
        assert_eq!(out(&["--info"], timeout(Value::None)), (vec![], 5));
        assert_eq!(out(&["--scale"], timeout(Value::Number(-3.0))), (b"-3\n".to_vec(), 5));
        assert_eq!(out(&["--calendar"], timeout(Value::Date { year: 2024, month: 2, day: 3 })), (b"02/03/2024\n".to_vec(), 5));
        assert_eq!(out(&["--color-selection"], timeout(Value::Color([1, 2, 3, 255]))), (vec![], 5));
        // The label as it was given, and never the value.
        assert_eq!(out(&["--entry", "--extra-button=a", "--extra-button=_b__c"], how(How::Extra(1))), (b"_b__c\n".to_vec(), 1));
    }

    #[test]
    fn colours() {
        // What GTK 4.24 answers to each, or white for what it does not accept.
        for (color, printed) in [
            ("red", "rgb(255,0,0)"),
            ("Dark Sea Green", "rgb(143,188,143)"),
            ("rebeccapurple", "rgb(102,51,153)"),
            ("#f80", "rgb(255,136,0)"),
            ("#ff8000", "rgb(255,128,0)"),
            ("#fff888000", "rgb(255,136,0)"),
            ("#ffff88880000", "rgb(255,136,0)"),
            ("#f808", "rgba(255,136,0,0.533333)"),
            ("#ff800080", "rgba(255,128,0,0.501961)"),
            ("rgb(255,128,0)", "rgb(255,128,0)"),
            ("rgb( 100% , 50%, 0 ) ", "rgb(255,128,0)"),
            ("rgb(300,-4,1.6)", "rgb(255,0,2)"),
            ("rgba(255,128,0,0.5)", "rgba(255,128,0,0.5)"),
            ("rgba(1,2,3,.25)", "rgba(1,2,3,0.25)"),
            ("rgba(1,2,3,0)", "rgba(1,2,3,0)"),
            ("rgba(1,2,3,0.9995)", "rgb(1,2,3)"),
            ("rgba(1,2,3,7)", "rgb(1,2,3)"),
            ("rgba(1,2,3)", "rgb(255,255,255)"),
            ("rgb(1,2,3,4)", "rgb(255,255,255)"),
            ("rgb(1 2 3)", "rgb(255,255,255)"),
            ("rgb(nan,inf,3)", "rgb(255,255,255)"),
            ("#ff800", "rgb(255,255,255)"),
            ("#é1", "rgb(255,255,255)"),
            ("#+12", "rgb(255,255,255)"),
            ("ff8000", "rgb(255,255,255)"),
            ("nonsense", "rgb(255,255,255)"),
            ("", "rgb(255,255,255)"),
        ] {
            let args = ["--color-selection", &format!("--color={color}")];
            let Kind::Color { rgba, alpha, .. } = show(&args).kind else { panic!() };
            assert_eq!(alpha, printed.starts_with("rgba"), "{color:?}");
            assert_eq!(String::from_utf8(out(&args, ok(Value::Color(rgba))).0).unwrap(), format!("{printed}\n"), "{color:?}");
        }
        // Another alpha was picked than the one it started with.
        assert_eq!(out(&["--color-selection", "--color=rgba(1,2,3,0.5)"], ok(Value::Color([1, 2, 3, 51]))).0, b"rgba(1,2,3,0.2)\n");
        assert!(matches!(show(&["--color-selection", "--show-palette"]).kind, Kind::Color { palette: true, .. }));
    }

    #[test]
    fn exit_codes_from_the_environment() {
        let env = Env { vars: vec![("ZENITY_CANCEL".into(), "7".into()), ("DIALOG_ESC".into(), "9x".into()), ("ZENITY_TIMEOUT".into(), "junk".into())], today: (2026, 12, 28) };
        let inv = parse(Dialect::Zenity, &["--entry".to_string()], &env).unwrap();
        let Action::Show(d) = &inv.action else { panic!() };
        let code = |h| output(&inv.out, &Answer { how: h, value: Value::None, dont_again: false }, d).1;
        assert_eq!((code(How::Cancel), code(How::Closed), code(How::Timeout)), (7, 9, 0));

        let vars = [("DIALOG_OK", "3"), ("ZENITY_OK", " -4"), ("DIALOG_EXTRA", "+8"), ("ZENITY_ERROR", "6")];
        let env = Env { vars: vars.map(|(k, v)| (k.into(), v.into())).into(), ..env };
        let inv = parse(Dialect::Qarma, &strings(&["--entry"]), &env).unwrap();
        let code = |how| output(&inv.out, &Answer { how, ..Default::default() }, dialog(&inv)).1;
        assert_eq!((code(How::Ok), code(How::Extra(0)), code(How::Cancel)), (-4, 8, 1));
        // Only an error in what the dialog is to show has a variable, not one in the options.
        assert_eq!(parse(Dialect::Zenity, &strings(&["--scale", "--value=-1"]), &env).unwrap_err().code, 6);
        assert_eq!(parse(Dialect::Zenity, &strings(&["--bogus"]), &env).unwrap_err().code, 255);
    }

    #[test]
    fn version_and_help() {
        assert_eq!(p(&["--version"]).unwrap().action, Action::Print("4.2.2\n".into()));
        for args in [&["--help"][..], &["-h"], &["-?"], &["--help-all"], &["--help-general"], &["--help-text-info"], &["--help-misc"], &["--info", "--help", "--bogus"]] {
            assert!(matches!(p(args).unwrap().action, Action::Print(text) if text.contains("--question")), "{args:?}");
        }
        assert_eq!(stderr(&["--bogus", "--help"]), UNAVAILABLE);
        let usage = |inv: Invocation| match inv.action {
            Action::Print(text) => text.lines().next().unwrap().to_owned(),
            action => panic!("{action:?}"),
        };
        assert_eq!(usage(p(&["--help"]).unwrap()), "Usage: zenity MODE [OPTION...]");
        assert_eq!(usage(q(&["--help"])), "Usage: qarma MODE [OPTION...]");
    }

    #[test]
    fn qarma_differs() {
        let inv = q(&["--color-selection"]);
        let Action::Show(d) = &inv.action else { panic!() };
        assert_eq!(output(&inv.out, &Answer { how: How::Ok, value: Value::Color([255, 128, 0, 255]), dont_again: false }, d).0, b"#ff8000\n");
        let inv = q(&["--calendar", "--date-format=yyyy/MM/dd"]);
        let Action::Show(d) = &inv.action else { panic!() };
        assert_eq!(output(&inv.out, &Answer { how: How::Ok, value: Value::Date { year: 2026, month: 1, day: 2 }, dont_again: false }, d).0, b"2026/01/02\n");
        let Action::Show(d) = q(&["--info", r"--text=a\nb"]).action else { panic!() };
        assert!(matches!(&d.kind, Kind::Message { text, .. } if text.s == r"a\nb"));
        assert!(matches!(q(&["--version"]).action, Action::Print(v) if v == "1.1.0\n"));

        for (args, printed) in [(&["--calendar"][..], "2026-01-02\n"), (&["--calendar", "--date-format=%d.%m.%Y"], "02.01.2026\n")] {
            let inv = q(args);
            assert_eq!(output(&inv.out, &ok(Value::Date { year: 2026, month: 1, day: 2 }), dialog(&inv)).0, printed.as_bytes());
        }
        assert!(matches!(&dialog(&q(&["--entry", r"--text=a_b\n"])).kind, Kind::Entry { text, .. } if text.s == r"a_b\n"));
        // An empty label hides the button; the window's icon is not the message's.
        let inv = q(&["--entry", "--cancel-label="]);
        assert_eq!((dialog(&inv).buttons.len(), dialog(&inv).default), (1, Some(0)));
        assert!(matches!(dialog(&q(&["--info", "--window-icon=x"])).kind, Kind::Message { icon: Icon::Info, .. }));
        assert_eq!(parse(Dialect::Qarma, &strings(&["--bogus"]), &env()).unwrap_err().code, 255);
    }
}
