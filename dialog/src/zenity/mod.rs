//! The zenity and qarma front-ends: arguments in, a dialog out; an answer in, stdout and an exit
//! code out. The contract is `docs/superpowers/research/2026-12-28-cli-contracts.md`.

mod args;
mod build;
mod feed;
mod print;

use crate::process::{complain, print, today};
use crate::{app, handover, notify};
use crate::request::{Dialog, Fail, How, Value};
use args::{Mode, Read};
use feed::Stdin;
use std::ffi::OsString;
use std::io::BufReader;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Zenity,
    Qarma,
}

impl Dialect {
    /// The program's.
    fn name(self) -> &'static str {
        if self == Dialect::Zenity { "zenity" } else { "qarma" }
    }
}

pub struct Env {
    /// The `ZENITY_*` and `DIALOG_*` ones are read.
    pub vars: Vec<(String, String)>,
    pub today: (i32, u32, u32),
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Show(Box<Dialog>),
    /// To stdout.
    Print(String),
    /// With `listen`, more of them from stdin; then `title` and `body` can be empty. `timeout` is
    /// how many seconds to stay.
    Notify { title: String, body: String, icon: String, listen: bool, timeout: Option<u32> },
    /// To the real program.
    HandOver,
}

#[derive(Debug)]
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
  --list                                   choose from a list
  --file-selection                         choose files or folders
  --forms                                  fill in several fields
  --text-info                              show or edit a text
  --progress                               show how far something is
  --notification                           send a notification
  --version                                print the version

Every mode takes --title, --width, --height, --timeout, --ok-label, --cancel-label and
--extra-button. The dialogs are drawn by rustop-dialog; the options are zenity's.
";

pub fn parse(dialect: Dialect, args: &[OsString], env: &Env) -> Result<Invocation, Fail> {
    let out = |options: &args::Options| print::Out::new(dialect, options, env);
    let invocation = |action, out, warnings| Invocation { dialect, action, out, warnings, stdin: Stdin::None, auto_kill: false };
    // Before the options are read: what comes with these is not in the table.
    if dialect == Dialect::Qarma && args::rarity(args) {
        return Ok(invocation(Action::HandOver, out(&Default::default()), Vec::new()));
    }
    let options = match args::read(dialect, args)? {
        Read::Help => {
            let usage = format!("Usage: {} MODE [OPTION...]\n{USAGE}", dialect.name());
            return Ok(invocation(Action::Print(usage), out(&Default::default()), Vec::new()));
        }
        Read::Options(options) => options,
    };
    let mut warnings = Vec::new();
    let mut stdin = Stdin::None;
    let action = args::mode(dialect, &options, &mut warnings).and_then(|mode| {
        Ok(match mode {
            Mode::Version => Action::Print(if dialect == Dialect::Zenity { "4.2.2\n" } else { "1.1.0\n" }.into()),
            Mode::Notification => build::notification(dialect, &options)?,
            mode => {
                stdin = match mode {
                    Mode::Progress => Stdin::Progress,
                    Mode::List if options.positionals.is_empty() => Stdin::ListCells { columns: options.all("column").count() },
                    Mode::TextInfo if options.text_file().is_none() => Stdin::Text { editable: options.has("editable") },
                    _ => Stdin::None,
                };
                Action::Show(Box::new(build::dialog(dialect, mode, &options, env, &mut warnings)?))
            }
        })
    });
    match action {
        Ok(action) => {
            let auto_kill = stdin == Stdin::Progress && options.has("auto-kill");
            Ok(Invocation { stdin, auto_kill, ..invocation(action, out(&options), warnings) })
        }
        Err(fail) => Err(Fail { stderr: warnings.concat() + &fail.stderr, ..fail }),
    }
}

fn stdin() -> impl std::io::BufRead {
    BufReader::with_capacity(1 << 16, std::io::stdin().lock())
}

/// What `--auto-kill` sends to the caller.
fn signal(dialect: Dialect, how: &How) -> Option<libc::c_int> {
    match dialect {
        Dialect::Zenity => (*how == How::Cancel).then_some(libc::SIGHUP),
        Dialect::Qarma => (*how != How::Ok).then_some(libc::SIGTERM),
    }
}

fn parent() -> libc::pid_t {
    // SAFETY: it only answers a number.
    unsafe { libc::getppid() }
}

/// Sends the notifications; the exit code.
fn notify(dialect: Dialect, (title, body, icon): (String, String, String), listen: bool, timeout: Option<u32>, env: &Env) -> i32 {
    let (app, expire) = if dialect == Dialect::Zenity { ("zenity", -1) } else { ("Qarma", 0) };
    if !listen && let Some(seconds) = timeout {
        return match notify::clicked(app, &icon, &title, &body, Duration::from_secs(seconds.into())) {
            Ok(true) => print::code(&env.vars, "OK", 0),
            Ok(false) => print::code(&env.vars, "TIMEOUT", 5),
            Err(e) => {
                complain(&format!("rustop-dialog: {e}\n"));
                1
            }
        };
    }
    let mut last = 0;
    let mut send = move |icon: &str, title: &str, body: &str| match notify::send(app, last, icon, title, body, expire) {
        Ok(id) => {
            last = id;
            true
        }
        Err(e) => {
            complain(&format!("rustop-dialog: {e}\n"));
            false
        }
    };
    let given = !title.is_empty() || !body.is_empty() || !listen;
    if given && !send(&icon, &title, &body) && !listen {
        return 1;
    }
    if !listen {
        return 0;
    }
    std::thread::spawn(move || {
        feed::listen(dialect, stdin(), &icon, |icon, title, body| {
            send(icon, title, body);
        });
    });
    match timeout {
        Some(seconds) => std::thread::sleep(Duration::from_secs(seconds.into())),
        // The end of stdin is not the end: until it is killed.
        None => loop {
            std::thread::park();
        },
    }
    print::code(&env.vars, "TIMEOUT", 5)
}

/// The process: parse, warnings to stderr, show, print, exit code.
pub fn main(dialect: Dialect, args: &[OsString]) -> i32 {
    let caller = parent();
    let vars = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.to_string_lossy().into_owned())));
    let env = Env { vars: vars.collect(), today: today() };
    let invocation = match parse(dialect, args, &env) {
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
        Action::Notify { title, body, icon, listen, timeout } => return notify(dialect, (title, body, icon), listen, timeout, &env),
        Action::HandOver => {
            let e = handover::exec(dialect.name(), args);
            if e.kind() != std::io::ErrorKind::NotFound {
                complain(&format!("rustop-dialog: qarma: {e}\n"));
            }
            // As the original fails on an option it doesn't have.
            let fail = args::unavailable();
            complain(&fail.stderr);
            return fail.code;
        }
    };
    let mut hooks = app::Hooks::default();
    if invocation.out.partial {
        hooks.changed = Some(Box::new(move |value: &Value| print(print::number(value).as_bytes())));
    }
    if invocation.stdin != Stdin::None {
        hooks.feed = Some(Box::new(move |feeder| feed::run(invocation.stdin, invocation.dialect, stdin(), feeder)));
    }
    match app::run((*dialog).clone(), hooks) {
        Ok(answer) => {
            let (bytes, code) = print::output(&invocation.out, &answer, &dialog);
            print(&bytes);
            // Another parent than at the start: the caller is gone, and this one is no part of it.
            if let Some(signal) = signal(invocation.dialect, &answer.how).filter(|_| invocation.auto_kill && caller > 1 && caller == parent()) {
                // SAFETY: it only sends a signal.
                unsafe { libc::kill(caller, signal) };
            }
            code
        }
        // No window: the real program, if there is one. Nothing has been read from stdin, as the
        // feeder starts with the window.
        Err(e) => {
            handover::exec(dialect.name(), args);
            complain(&format!("rustop-dialog: {e}\n"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::print::output;
    use super::*;
    use crate::request::{Answer, Button, Field, FilesMode, Filter, How, Icon, Kind, List, Number, Select, Text, Value};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    const UNAVAILABLE: &str = "This option is not available. Please see --help for all possible usages.\n";
    const TWO: &str = "Two or more dialog options specified\n";

    fn env() -> Env {
        Env { vars: Vec::new(), today: (2026, 12, 28) }
    }
    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }
    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }
    fn p(args: &[&str]) -> Result<Invocation, Fail> {
        parse(Dialect::Zenity, &os(args), &env())
    }
    fn q(args: &[&str]) -> Invocation {
        parse(Dialect::Qarma, &os(args), &env()).unwrap()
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
    fn qout(args: &[&str], answer: Answer) -> (Vec<u8>, i32) {
        let inv = q(args);
        output(&inv.out, &answer, dialog(&inv))
    }
    fn rows(rows: &[&[&str]]) -> Answer {
        ok(Value::Rows(rows.iter().map(|row| strings(row)).collect()))
    }
    fn list(args: &[&str]) -> List {
        let Kind::List(list) = show(args).kind else { panic!() };
        list
    }
    fn fields(dialog: &Dialog) -> Vec<Field> {
        let Kind::Form { fields, .. } = &dialog.kind else { panic!() };
        fields.clone()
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
            &["--text-info", "--url=x"],
            &["--text-info", "--no-interaction"],
            &["--forms", "--add-checkbox=x"],
            &["--forms", "--entry-value=x"],
            &["--forms", "--combo-default=x"],
            &["--forms", "--combo-free-entry"],
            &["--forms", "--tooltip=x"],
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
    fn about_is_known_but_not_available() {
        assert_eq!(stderr(&["--about"]), UNAVAILABLE);
    }

    #[test]
    fn file_selection_modes_and_filters() {
        let f = |a: &[&str]| { let Action::Show(d) = p(a).unwrap().action else { panic!() }; let Kind::Files(f) = d.kind else { panic!() }; f };
        assert_eq!(f(&["--file-selection"]).mode, FilesMode::Open);
        assert_eq!(f(&["--file-selection", "--multiple", "--directory"]).mode, FilesMode::Folders);
        assert_eq!(f(&["--file-selection", "--multiple", "--save"]).mode, FilesMode::OpenMany);
        assert_eq!(f(&["--file-selection", "--save", "--directory"]).mode, FilesMode::Save);
        let x = f(&["--file-selection", "--file-filter=Pictures | *.png *.jpg", "--file-filter=*.txt", "--filename=/tmp/dir/name.txt"]);
        assert_eq!(x.filters, [Filter { name: "Pictures".into(), patterns: vec!["*.png".into(), "*.jpg".into()] }, Filter { name: "*.txt".into(), patterns: vec!["*.txt".into()] }]);
        assert_eq!((x.folder, x.name), (Some("/tmp/dir".into()), Some("name.txt".into())));
        let y = f(&["--file-selection", "--filename=/tmp/dir/"]);
        assert_eq!((y.folder, y.name), (Some("/tmp/dir".into()), None));
        assert_eq!(p(&["--file-selection", "--cancel-label=x"]).unwrap_err().code, 255);
    }

    #[test]
    fn file_selection_output() {
        let a = Answer { how: How::Ok, dont_again: false, value: Value::Files { paths: vec!["/a b".into(), "/c".into()], filter: 0 } };
        assert_eq!(out(&["--file-selection", "--multiple"], a.clone()).0, b"/a b|/c\n");
        assert_eq!(out(&["--file-selection", "--multiple", "--separator=\\n"], a.clone()).0, b"/a b\\n/c\n");
        assert_eq!(out(&["--file-selection"], Answer { how: How::Timeout, ..a.clone() }), (vec![], 5));
        // Closing it counts as Cancel.
        let env = Env { vars: vec![("ZENITY_CANCEL".into(), "7".into()), ("ZENITY_ESC".into(), "9".into())], ..env() };
        let inv = parse(Dialect::Zenity, &os(&["--file-selection"]), &env).unwrap();
        for how in [How::Cancel, How::Closed] {
            assert_eq!(output(&inv.out, &Answer { how, ..a.clone() }, dialog(&inv)), (vec![], 7));
        }
        let odd = |bytes: &[u8]| std::path::PathBuf::from(OsStr::from_bytes(bytes));
        let a = ok(Value::Files { paths: vec![odd(b"/\xff\xfe.png"), odd(b"/b\n")], filter: 0 });
        assert_eq!(out(&["--file-selection", "--multiple"], a).0, b"/\xff\xfe.png|/b\n\n");
    }

    #[test]
    fn file_selection_names_and_buttons() {
        let files = |d: &Dialog| { let Kind::Files(f) = &d.kind else { panic!() }; f.clone() };
        let f = |name: &str| { let f = files(&show(&["--file-selection", "--filename", name])); (f.folder, f.name) };
        let here = std::env::current_dir().unwrap();
        assert_eq!(f("name.txt"), (None, Some("name.txt".into())));
        assert_eq!(f("sub/name.txt"), (Some(here.join("sub")), Some("name.txt".into())));
        assert_eq!(f("./"), (Some(here.clone()), None));
        assert_eq!(f("/tmp/."), (Some("/tmp".into()), None));
        assert_eq!(f("/name"), (Some("/".into()), Some("name".into())));
        assert_eq!(f("file:///a%20b/c%23"), (Some("/a b".into()), Some("c#".into())));
        assert_eq!(f(""), (None, None));
        // The folder's bytes stay as they are.
        for args in [vec![OsStr::from_bytes(b"--filename=/\xff/=/")], vec![OsStr::new("--filename"), OsStr::from_bytes(b"/\xff/=/")]] {
            let args: Vec<OsString> = std::iter::once("--file-selection".into()).chain(args.into_iter().map(OsString::from)).collect();
            let inv = parse(Dialect::Zenity, &args, &env()).unwrap();
            assert_eq!(files(dialog(&inv)).folder.unwrap().as_os_str().as_bytes(), b"/\xff/=");
        }
        let args = ["--file-selection".into(), OsStr::from_bytes(b"--filename=/x/\xff").to_os_string()];
        assert_eq!(files(dialog(&parse(Dialect::Zenity, &args, &env()).unwrap())).name.unwrap().as_bytes(), b"\xff");

        let d = show(&["--file-selection", "--save", "--title=T", "--ok-label=_Keep", "--width=300"]);
        let button = |label: &str, how| Button { label: label.into(), how };
        assert_eq!((d.title.as_str(), d.default, d.width), ("T", Some(1), None));
        assert_eq!(d.buttons, [button("Cancel", How::Cancel), button("Keep", How::Ok)]);
        assert_eq!(show(&["--file-selection", "--save"]).buttons[1].label, "Save");
        assert_eq!(show(&["--file-selection", "--directory"]).buttons[1].label, "Open");
        let inv = p(&["--file-selection", "--extra-button=x", "--confirm-overwrite"]).unwrap();
        assert_eq!(dialog(&inv).buttons.len(), 2);
        assert_eq!(inv.warnings, [
            "Warning: --confirm-overwrite is deprecated and will be removed in a future version of zenity. Ignoring.\n",
            "Warning: the --extra-button option for --file-selection is deprecated and will be removed in a future version of zenity. Ignoring.\n",
        ]);

        let mode = |args: &[&str]| files(dialog(&q(&[&["--file-selection"], args].concat()))).mode;
        assert_eq!(mode(&["--multiple", "--directory"]), FilesMode::Folder);
        assert_eq!(mode(&["--directory", "--multiple", "--confirm-overwrite", "--preview-images=9"]), FilesMode::OpenMany);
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
        let inv = parse(Dialect::Zenity, &os(&["--entry"]), &env).unwrap();
        let Action::Show(d) = &inv.action else { panic!() };
        let code = |h| output(&inv.out, &Answer { how: h, value: Value::None, dont_again: false }, d).1;
        assert_eq!((code(How::Cancel), code(How::Closed), code(How::Timeout)), (7, 9, 0));

        let vars = [("DIALOG_OK", "3"), ("ZENITY_OK", " -4"), ("DIALOG_EXTRA", "+8"), ("ZENITY_ERROR", "6")];
        let env = Env { vars: vars.map(|(k, v)| (k.into(), v.into())).into(), ..env };
        let inv = parse(Dialect::Qarma, &os(&["--entry"]), &env).unwrap();
        let code = |how| output(&inv.out, &Answer { how, ..Default::default() }, dialog(&inv)).1;
        assert_eq!((code(How::Ok), code(How::Extra(0)), code(How::Cancel)), (-4, 8, 1));
        // Only an error in what the dialog is to show has a variable, not one in the options.
        assert_eq!(parse(Dialect::Zenity, &os(&["--scale", "--value=-1"]), &env).unwrap_err().code, 6);
        assert_eq!(parse(Dialect::Zenity, &os(&["--bogus"]), &env).unwrap_err().code, 255);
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
        // Its markup is Qt's, zenity's is Pango's.
        assert!(matches!(&d.kind, Kind::Message { text, .. } if text.markup && text.lenient));
        assert!(matches!(show(&["--info"]).kind, Kind::Message { text, .. } if text.markup && !text.lenient));
        let form = |dialog: &Dialog| if let Kind::Form { text, .. } = &dialog.kind { text.s.clone() } else { panic!() };
        assert_eq!(form(dialog(&q(&["--forms", "--text=AT&T<br>x"]))), "<b>AT&T<br>x</b>");
        assert_eq!(form(&show(&["--forms", "--text=AT&T<br>x"])), "AT&T<br>x");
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
        assert_eq!(parse(Dialect::Qarma, &os(&["--bogus"]), &env()).unwrap_err().code, 255);
    }

    #[test]
    fn list_printing() {
        assert_eq!(out(&["--list", "--column=A", "--column=B", "a", "b"], rows(&[&["a", "b"]])).0, b"a\n");
        assert_eq!(out(&["--list", "--column=A", "--column=B", "--print-column=2,1", "a", "b"], rows(&[&["a", "b"]])).0, b"b|a\n");
        assert_eq!(out(&["--list", "--column=A", "--column=B", "--print-column=all", "--separator=\\n", "--multiple", "a", "b", "c", "d"], rows(&[&["a", "b"], &["c", "d"]])).0, b"a\nb\nc\nd\n");
        assert_eq!(out(&["--list", "--checklist", "--column=x", "--column=N", "TRUE", "one", "FALSE", "two"], rows(&[&["TRUE", "one"]])).0, b"one\n");
        assert_eq!(out(&["--list", "--checklist", "--column=x", "--column=N", "--print-column=ALL", "TRUE", "one"], rows(&[&["TRUE", "one"]])).0, b"one\n");
        assert_eq!(out(&["--list", "--column=A", "a"], rows(&[])), (vec![], 0));

        let two = |option| out(&["--list", "--column=A", "--column=B", option, "a", "b"], rows(&[&["a", "b"]])).0;
        // Repeats count, what is no column is dropped, and with none left nothing is printed.
        assert_eq!(two("--print-column=2,2, 1x"), b"b|b|a\n");
        assert_eq!(two("--print-column=0,3,2,x"), b"b\n");
        assert_eq!(two("--print-column=3"), b"");
        // A hidden column can be printed.
        assert_eq!(out(&["--list", "--column=A", "--column=B", "--hide-column=2", "--print-column=2", "a", "b"], rows(&[&["a", "b"]])).0, b"b\n");
        // The state as it was given; the picture is a cell like the others.
        assert_eq!(out(&["--list", "--checklist", "--column=x", "--column=N", "--print-column=1", "TRUE", "one"], rows(&[&["TRUE", "one"]])).0, b"TRUE\n");
        assert_eq!(out(&["--list", "--imagelist", "--column=x", "--column=N", "--print-column=ALL", "p.png", "one"], rows(&[&["p.png", "one"]])).0, b"p.png|one\n");
        assert_eq!(out(&["--list", "--column=A", "a"], Answer { how: How::Timeout, ..rows(&[&["a"]]) }), (b"a\n".to_vec(), 5));
        assert_eq!(out(&["--list", "--column=A", "a"], Answer { how: How::Cancel, ..rows(&[&["a"]]) }), (vec![], 1));
    }

    #[test]
    fn cells_a_row_does_not_have() {
        let two = ["--list", "--multiple", "--column=A", "--column=B"];
        let printed = |option| out(&[&two[..], &[option]].concat(), rows(&[&["a", "b"], &["c"]])).0;
        assert_eq!(printed("--print-column=ALL"), b"a|b|c\n");
        assert_eq!(printed("--print-column=2"), b"b\n");
        assert_eq!(out(&[&two[..], &["--print-column=2"]].concat(), rows(&[&["c"]])).0, b"");
        // A cell that is there and empty is printed.
        assert_eq!(out(&[&two[..], &["--print-column=ALL"]].concat(), rows(&[&["c", ""]])).0, b"c|\n");
        let check = ["--list", "--checklist", "--column=x", "--column=N"];
        assert_eq!(out(&check, rows(&[&["TRUE"]])).0, b"");
        // To qarma every row is full.
        assert_eq!(qout(&[&two[..], &["--print-column=ALL"]].concat(), rows(&[&["a", "b"], &["c"]])).0, b"a\tb|c\t\n");
        assert_eq!(qout(&[&two[..], &["--print-column=2"]].concat(), rows(&[&["a", "b"], &["c"]])).0, b"b|\n");
        assert_eq!(qout(&check, rows(&[&["TRUE"]])).0, b"\n");
    }

    #[test]
    fn qarma_list_printing() {
        let two = |option| qout(&["--list", "--multiple", "--column=A", "--column=B", option, "a", "b"], rows(&[&["a", "b"], &["c", "d"]])).0;
        assert_eq!(two("--print-column=ALL"), b"a\tb|c\td\n");
        assert_eq!(two("--print-column=2"), b"b|d\n");
        assert_eq!(two("--separator=\\n"), b"a\\nc\n");
        // Not a number is column 1, a column there is not is all of them.
        assert_eq!(two("--print-column=all"), b"a|c\n");
        assert_eq!(two("--print-column=3"), b"a\tb|c\td\n");
        assert_eq!(qout(&["--list", "--checklist", "--column=x", "--column=N", "--print-column=ALL", "TRUE", "one"], rows(&[&["TRUE", "one"]])).0, b"one\n");
        assert_eq!(qout(&["--list", "--column=A", "a"], rows(&[])), (b"\n".to_vec(), 0));
        assert!(q(&["--list", "--column=A", "--mid-search", "a"]).warnings.is_empty());
        assert_eq!(p(&["--list", "--column=A", "--mid-search", "a"]).unwrap().warnings.len(), 1);
        let Kind::List(l) = &dialog(&q(&["--list", "--column=A", "--column=B", "--column=C", "--hide-column=1", "--hide-column=3"])).kind.clone() else { panic!() };
        assert_eq!(l.hidden, [0, 2]);
    }

    #[test]
    fn list_cells_and_state() {
        let Action::Show(d) = p(&["--list", "--radiolist", "--column=x", "--column=N", "TRUE", "one", "true", "two", "dangling"]).unwrap().action else { panic!() };
        let Kind::List(l) = &d.kind else { panic!() };
        assert_eq!((l.rows.len(), l.state_column, l.select.clone()), (2, true, Select::Radio));
        assert_eq!(p(&["--list", "a"]).unwrap_err(), Fail { stderr: "No column titles specified for List dialog.\n".into(), code: 255 });
        assert_eq!(p(&["--list", "--column=A"]).unwrap().stdin, Stdin::ListCells { columns: 1 });

        for kind in ["--checklist", "--radiolist"] {
            assert_eq!(stderr(&["--list", kind, "--column=A"]), "Insufficient columns specified for List dialog (at least 2 are required for --checklist or --radiolist).\n");
        }
        for (a, b) in [("--checklist", "--radiolist"), ("--checklist", "--imagelist"), ("--radiolist", "--imagelist")] {
            assert_eq!(stderr(&["--list", a, b, "--column=A", "--column=B"]), "You should use only one List dialog type.\n");
        }
        // Cells that fill no row are cells all the same: stdin is not read.
        let inv = p(&["--list", "--column=A", "--column=B", "a"]).unwrap();
        assert_eq!(inv.stdin, Stdin::None);
        assert!(matches!(&dialog(&inv).kind, Kind::List(l) if l.rows.is_empty()));
    }

    #[test]
    fn list_options() {
        let plain = list(&["--list", "--column=A", "--column=B", r"a\n", "<b>"]);
        assert_eq!((plain.columns, plain.rows), (strings(&["A", "B"]), vec![strings(&[r"a\n", "<b>"])]));
        assert_eq!((plain.select, plain.preselect, plain.show_header, plain.editable, plain.image_column), (Select::One, Some(0), true, false, false));
        assert_eq!(plain.text, Text { s: "Select items from the list below.".into(), markup: true, ..Default::default() });
        let many = list(&["--list", "--multiple", "--column=A", "--hide-header", "--editable", "--hide-column=1,2,x"]);
        assert_eq!((many.select, many.preselect, many.show_header, many.editable, many.hidden), (Select::Many, None, false, true, vec![0]));
        let check = list(&["--list", "--checklist", "--multiple", "--column=A", "--column=B"]);
        assert_eq!((check.select, check.preselect, check.state_column), (Select::Check, None, true));
        let image = list(&["--list", "--imagelist", "--column=A"]);
        assert_eq!((image.select, image.preselect, image.state_column, image.image_column), (Select::One, Some(0), false, true));
        assert_eq!(show(&["--list", "--column=A"]).title, "Select items from the list");
    }

    #[test]
    fn forms_output() {
        let a = Answer { how: How::Ok, dont_again: false, value: Value::Fields(vec![Value::Text("x".into()), Value::Text(" ".into()),
            Value::Rows(vec![vec!["1".into(), "2".into()]]), Value::Date { year: 2026, month: 12, day: 28 }]) };
        let args = ["--forms", "--add-entry=E", "--add-combo=C", "--add-list=L", "--list-values=1|2", "--column-values=A|B", "--add-calendar=D", "--forms-date-format=%Y-%m-%d"];
        assert_eq!(out(&args, a.clone()).0, b"x| |1,2|2026-12-28\n");
        assert_eq!(out(&args, Answer { how: How::Timeout, ..a.clone() }), (b"x| |1,2|2026-12-28\n".to_vec(), 5));
        assert_eq!(out(&args, Answer { how: How::Closed, ..a.clone() }), (vec![], 1));
        // qarma: no separator in a list's row, and nothing for an empty combo.
        assert_eq!(qout(&args, a.clone()).0, b"x||12|2026-12-28\n");
        // The separator is not unescaped.
        assert_eq!(out(&[&args[..], &[r"--separator=\n"]].concat(), a).0, br"x\n \n1,2\n2026-12-28".iter().copied().chain(*b"\n").collect::<Vec<_>>());

        let date = || ok(Value::Fields(vec![Value::Date { year: 2026, month: 12, day: 8 }]));
        assert_eq!(out(&["--forms", "--add-calendar=D"], date()).0, b"12/08/2026\n");
        for args in [["--forms", "--add-calendar=D", "--date-format=%F"], ["--date-format=%F", "--forms", "--add-calendar=D"]] {
            assert_eq!(out(&args, date()).0, b"2026-12-08\n");
        }
        assert_eq!(qout(&["--forms", "--add-calendar=D"], date()).0, b"2026-12-08\n");
        assert_eq!(qout(&["--forms", "--add-calendar=D", "--forms-date-format=d.M.yy"], date()).0, b"8.12.26\n");

        let text = |s: &str| ok(Value::Fields(vec![Value::Text(s.into())]));
        assert_eq!(out(&["--forms", "--add-multiline-entry=M"], text("a\nb")).0, b"a\nb\n");
        assert_eq!(qout(&["--forms", "--add-checkbox=B"], text("true")).0, b"true\n");
        // The view's answer for an empty choice is a space too.
        assert_eq!(out(&["--forms", "--add-combo=C", "--combo-values=|a"], text(" ")).0, b"\n");
        assert_eq!(out(&["--forms", "--add-combo=C", "--combo-values= |a"], text(" ")).0, b" \n");
        // Nothing chosen, a last row that is not full, and a full one with an empty cell.
        let list = ["--forms", "--add-list=L", "--column-values=A|B", "--list-values=1|2|3"];
        let row = |rows| ok(Value::Fields(vec![Value::Rows(rows)]));
        assert_eq!(out(&list, row(vec![])).0, b"\n");
        assert_eq!(out(&list, row(vec![strings(&["3"])])).0, b"3\n");
        assert_eq!(out(&list, row(vec![strings(&["3", ""])])).0, b"3,\n");
        assert_eq!(out(&list, row(vec![strings(&["1", "2"])])).0, b"1,2\n");
        // One that nobody touched.
        let list = ["--forms", "--add-list=L", "--list-values=x|y"];
        assert_eq!(out(&list, ok(app::untouched(&show(&list).kind))).0, b"x\n");
    }

    #[test]
    fn form_fields() {
        let label = String::from;
        let combo = |l: &str, values: &[&str], value: Option<&str>, free| Field::Combo { label: l.into(), values: strings(values), value: value.map(String::from), free };
        let list = |l: &str, columns: &[&str], rows: &[&[&str]], show_header| Field::List {
            label: l.into(),
            columns: strings(columns),
            rows: rows.iter().map(|r| strings(r)).collect(),
            show_header,
            preselect: Some(0),
        };
        let entry = |l: &str, value: &str| Field::Entry { label: l.into(), value: value.into() };

        let d = show(&["--forms", "--add-password=_P", "--add-multiline-entry=M", "--add-calendar=D", "--add-entry=E"]);
        let expected = [Field::Password { label: label("_P") }, Field::Multiline { label: label("M") }, Field::Calendar { label: label("D") }, entry("E", "")];
        assert_eq!(fields(&d), expected);
        assert_eq!(d.title, "");
        assert!(matches!(&d.kind, Kind::Form { text, .. } if text.s == "<b>Forms dialog</b>" && text.markup));
        assert!(matches!(show(&["--forms", r"--text=a\nb"]).kind, Kind::Form { text, .. } if text.s == "<b>a\nb</b>"));

        // The Nth values are the Nth field's, wherever they are; columns fall back to the first set.
        let args = ["--forms", "--combo-values=a|b", "--list-values=1|2|3|4|5", "--column-values=A|B", "--add-combo=C1", "--add-list=L1", "--add-combo=C2", "--list-values=6", "--add-list=L2", "--add-list=L3", "--show-header"];
        assert_eq!(fields(&show(&args)), [
            combo("C1", &["a", "b"], Some("a"), false),
            list("L1", &["A", "B"], &[&["1", "2"], &["3", "4"], &["5"]], true),
            combo("C2", &[], None, false),
            list("L2", &["A", "B"], &[&["6"]], true),
            list("L3", &["A", "B"], &[], true),
        ]);
        assert_eq!(fields(&show(&["--forms", "--add-list=L", "--list-values=1|2"])), [list("L", &["column"], &[&["1"], &["2"]], false)]);
        assert_eq!(fields(&show(&["--forms", "--add-list=L", "--list-values=", "--column-values="])), [list("L", &["column"], &[], false)]);

        // qarma: to the field before if it has none yet, else to the next.
        let args = ["--forms", "--entry-value=x", "--combo-values=1", "--add-entry=E1", "--add-combo=C1", "--add-entry=E2", "--entry-value=y", "--add-combo=C2", "--combo-values=a|b", "--combo-default=b", "--entry-value=z", "--add-entry=E3", "--tooltip=t"];
        assert_eq!(fields(dialog(&q(&args))), [
            entry("E1", "x"),
            combo("C1", &["1"], Some("1"), false),
            entry("E2", "y"),
            combo("C2", &["a", "b"], Some("b"), false),
            entry("E3", "z"),
        ]);
        // A default that is no choice counts only where anything can be typed.
        let args = ["--forms", "--add-combo=C1", "--combo-values=a", "--combo-default=x", "--add-combo=C2", "--combo-values=a", "--combo-free-entry", "--combo-default=x"];
        assert_eq!(fields(dialog(&q(&args))), [combo("C1", &["a"], Some("a"), false), combo("C2", &["a"], Some("x"), true)]);
        let args = ["--forms", "--column-values=A|B", "--add-list=L1", "--show-header", "--list-values=1|2", "--add-list=L2", "--list-values=3", "--add-checkbox=B"];
        // None of a list's rows is selected.
        let list = |l: &str, columns: &[&str], rows: &[&[&str]], show_header| match list(l, columns, rows, show_header) {
            Field::List { label, columns, rows, show_header, .. } => Field::List { label, columns, rows, show_header, preselect: None },
            field => field,
        };
        let expected = [list("L1", &["A", "B"], &[&["1", "2"]], true), list("L2", &["column"], &[&["3"]], false), Field::Checkbox { label: label("B") }];
        assert_eq!(fields(dialog(&q(&args))), expected);
    }

    #[test]
    fn text_info() {
        let view = |args: &[&str]| show(&[&["--text-info"], args].concat()).kind;
        let inv = p(&["--text-info"]).unwrap();
        assert_eq!((inv.stdin, dialog(&p(&["--text-info"]).unwrap()).title.as_str()), (Stdin::Text { editable: false }, "Text View"));
        assert_eq!(p(&["--text-info", "--editable"]).unwrap().stdin, Stdin::Text { editable: true });
        assert!(matches!(view(&[]), Kind::TextView { text, editable: false, checkbox: None, auto_scroll: false, wrap: true, font_size: None, entry: false, .. } if text.is_empty()));
        let kind = view(&["--editable", "--checkbox=_I agree", "--auto-scroll", "--no-wrap"]);
        assert!(matches!(kind, Kind::TextView { editable: true, checkbox: Some(label), auto_scroll: true, wrap: false, .. } if label == "_I agree"));
        for (font, size) in [("Monospace Bold 12", Some(12.0)), ("12.5", Some(12.5)), ("Sans", None), ("", None), ("Sans inf", None), ("Sans -3", None)] {
            assert!(matches!(view(&[&format!("--font={font}")]), Kind::TextView { font_size, .. } if font_size == size), "{font}");
        }

        let path = std::env::temp_dir().join(format!("rustop-dialog-text-{}", std::process::id()));
        std::fs::write(&path, b"a\nb\xe9 \xc3").unwrap();
        let inv = p(&["--text-info", &format!("--filename={}", path.display())]).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(inv.stdin, Stdin::None);
        assert!(matches!(&dialog(&inv).kind, Kind::TextView { text, .. } if text == "a\nb\u{e9} \u{c3}"));
        let inv = p(&["--text-info", "--filename=/nonexistent/x"]).unwrap();
        assert!(inv.stdin == Stdin::None && inv.warnings.concat().starts_with("Cannot open file '/nonexistent/x': "), "{:?}", inv.warnings);

        // Not a file to read, but what stdin has to say.
        let inv = p(&["--text-info", "--editable", "--filename=/dev/stdin"]).unwrap();
        assert!(inv.stdin == Stdin::Text { editable: true } && inv.warnings.is_empty());
        let inv = p(&["--text-info", "--filename=/dev/null"]).unwrap();
        assert!(inv.stdin == Stdin::None && inv.warnings.is_empty());
        assert!(p(&["--text-info", "--filename=/"]).unwrap().warnings.concat().starts_with("Cannot open file '/': "));

        let text = || ok(Value::Text("a\nb".into()));
        assert_eq!(out(&["--text-info", "--editable"], text()), (b"a\nb".to_vec(), 0));
        assert_eq!(out(&["--text-info", "--editable"], Answer { how: How::Timeout, ..text() }), (b"a\nb".to_vec(), 5));
        assert_eq!(qout(&["--text-info", "--editable"], text()), (b"a\nb\n".to_vec(), 0));
        assert_eq!(out(&["--text-info"], ok(Value::None)), (vec![], 0));
        // Closing it counts as Cancel.
        let env = Env { vars: vec![("ZENITY_CANCEL".into(), "7".into()), ("ZENITY_ESC".into(), "9".into())], ..env() };
        let inv = parse(Dialect::Zenity, &os(&["--text-info"]), &env).unwrap();
        assert_eq!(output(&inv.out, &Answer::default(), dialog(&inv)).1, 7);
    }

    #[test]
    fn progress_buttons() {
        let b = |a: &[&str]| { let Action::Show(d) = p(a).unwrap().action else { panic!() }; (d.buttons.iter().map(|b| b.label.clone()).collect::<Vec<_>>(), d.closable) };
        assert_eq!(b(&["--progress"]), (vec!["Cancel".to_string(), "OK".to_string()], true));
        assert_eq!(b(&["--progress", "--auto-close", "--no-cancel"]), (vec![], false));
        assert_eq!(p(&["--progress", "--auto-close", "--percentage=100"]).unwrap_err().stderr, "Combining the options --auto-close and --percentage=100 is not supported.\n");
        assert_eq!(b(&["--progress", "--auto-close"]), (vec!["Cancel".into()], true));
        assert_eq!(b(&["--progress", "--no-cancel"]), (vec!["OK".into()], false));
        assert_eq!(stderr(&["--progress", "--auto-close", "--percentage=100"]).lines().count(), 1);
    }

    #[test]
    fn progress_options() {
        let inv = p(&["--progress"]).unwrap();
        assert!(inv.stdin == Stdin::Progress && !inv.auto_kill && dialog(&inv).title == "Progress");
        assert!(matches!(&dialog(&inv).kind, Kind::Progress { text, percent: 0.0, pulsate: false, auto_close: false, time_remaining: false } if text.s == "Running..." && text.markup));
        let kind = show(&["--progress", "--percentage=30", "--pulsate", "--auto-close", "--time-remaining", r"--text=a\nb"]).kind;
        assert!(matches!(kind, Kind::Progress { text, percent: 30.0, pulsate: true, auto_close: true, time_remaining: true } if text.s == "a\nb"));
        assert!(p(&["--progress", "--auto-kill"]).unwrap().auto_kill);
        assert_eq!(out(&["--progress"], ok(Value::None)), (vec![], 0));
        assert_eq!(out(&["--progress"], Answer { how: How::Timeout, ..ok(Value::None) }), (vec![], 5));

        let kills = |dialect| [How::Ok, How::Cancel, How::Closed, How::Timeout, How::Extra(0)].map(|how| signal(dialect, &how));
        assert_eq!(kills(Dialect::Zenity), [None, Some(libc::SIGHUP), None, None, None]);
        let term = Some(libc::SIGTERM);
        assert_eq!(kills(Dialect::Qarma), [None, term, term, term, term]);
    }

    #[test]
    fn notifications() {
        let action = |args: &[&str]| p(&[&["--notification"], args].concat()).unwrap().action;
        let notify = |title: &str, body: &str, icon: &str, listen, timeout| Action::Notify { title: title.into(), body: body.into(), icon: icon.into(), listen, timeout };
        assert_eq!(action(&[r"--text=T\nB\nC"]), notify("T", "B\nC", "", false, None));
        assert_eq!(action(&["--text=<b>T</b>", "--icon=mail", "--timeout=3"]), notify("<b>T</b>", "", "mail", false, Some(3)));
        assert_eq!(action(&["--text=T", "--window-icon=mail"]), notify("T", "", "mail", false, None));
        // They are for the one notification of its own.
        assert_eq!(action(&["--listen", "--text=T", "--icon=mail"]), notify("", "", "", true, None));
        assert_eq!(p(&["--notification"]).unwrap_err(), Fail { stderr: String::new(), code: 1 });
        assert_eq!(p(&["--notification", "--text="]).unwrap_err(), Fail { stderr: "Could not parse message\n".into(), code: 1 });

        let qarma = |args: &[&str]| q(&[&["--notification"], args].concat()).action;
        assert_eq!(qarma(&[r"--text=a\nb", "--timeout=3"]), notify(r"a\nb", r"a\nb", "dialog-information", false, None));
        let long = "é23456789 123456789 123456789 12";
        assert_eq!(qarma(&["--text", long]), notify("é23456789 123456789 12345...", long, "dialog-information", false, None));
        assert_eq!(qarma(&["--listen", "--text=a"]), notify("a", "a", "dialog-information", true, None));
        assert_eq!(qarma(&["--listen"]), notify("", "", "dialog-information", true, None));
    }

    #[test]
    fn qarma_hands_its_rarities_over() {
        let q = |a: &[&str]| parse(Dialect::Qarma, &os(a), &env());
        assert!(matches!(q(&["--font-selection"]).unwrap().action, Action::HandOver));
        assert!(matches!(q(&["--dzen", "-p"]).unwrap().action, Action::HandOver));
        assert!(matches!(q(&["--title=t", "--dzen", "-fg", "red"]).unwrap().action, Action::HandOver));
        // The first mode flag wins.
        assert_eq!(q(&["--info", "--dzen"]).unwrap_err().stderr, UNAVAILABLE);
        assert_eq!(p(&["--font-selection"]).unwrap_err().code, 255);
    }

    #[test]
    fn qarmas_additions() {
        let number = |args: &[&str], n| qout(args, ok(Value::Number(n))).0;
        assert_eq!(number(&["--entry", "--float=1.5"], 2.0), b"2.00\n");
        assert_eq!(number(&["--entry", "--int=3"], 2.0), b"2\n");
        let entry = |args: &[&str]| dialog(&q(args)).kind.clone();
        assert!(matches!(entry(&["--entry", "--values=a|b"]), Kind::Entry { choices, value, free: true, number: None, .. } if choices == ["a", "b"] && value == "a"));
        assert!(matches!(entry(&["--entry", "--values", "a|b", "--entry-text=c"]), Kind::Entry { value, .. } if value == "c"));
        assert!(matches!(entry(&["--entry", "--int=0x10"]), Kind::Entry { number: Some(Number::Int(16)), .. }));
        assert!(matches!(entry(&["--entry", "--int=1", "--float=-2.5"]), Kind::Entry { number: Some(Number::Float(x)), .. } if x == -2.5));
        for bad in ["--int=x", "--float=x", "--float=inf"] {
            assert_eq!(parse(Dialect::Qarma, &os(&["--entry", bad]), &env()).unwrap_err().stderr, UNAVAILABLE, "{bad}");
        }
        assert!(matches!(entry(&["--password", "--username", "--prompt=Who?"]), Kind::Password { text, username: true, .. } if text.s == "Who?"));
        let accepted = ["--selectable-labels", "--pos=+1-2", "--popup", "--class=c", "--name=n", "--custom-palette=a.gpl", "--preview-images=64"];
        for option in accepted {
            assert_eq!(entry(&["--color-selection", option]), entry(&["--color-selection"]), "{option}");
        }
        for option in accepted.into_iter().chain(["--values=a", "--int=1", "--float=1", "--prompt=p"]) {
            assert_eq!(stderr(&["--entry", option]), UNAVAILABLE, "{option}");
        }
    }
}
