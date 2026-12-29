//! The kdialog front-end: arguments in, a dialog out; an answer in, stdout and an exit code out.
//! The contract is `docs/superpowers/research/2026-12-28-cli-contracts.md`.

mod args;
mod build;
mod dontagain;
mod print;
mod progress;

pub use progress::helper as progress_helper;

use crate::process::{complain, print, today};
use crate::request::{Dialog, Fail, Kind};
use crate::text::{MOST, cut_off, read_file, read_most};
use crate::{app, handover, notify};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Seek, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};

/// What `parse` knows of the world.
pub struct Env<'a> {
    pub cwd: &'a Path,
    pub home: &'a Path,
    /// `~/.config`.
    pub config: &'a Path,
    pub today: (i32, u32, u32),
    /// Reads a text file; the path `-` is stdin.
    pub read: &'a dyn Fn(&Path) -> io::Result<Vec<u8>>,
    pub opens: &'a dyn Fn(&Path) -> bool,
    pub is_dir: &'a dyn Fn(&Path) -> bool,
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Show(Box<Dialog>),
    /// To stdout.
    Print(String),
    Notify { title: String, body: String, icon: String, timeout_ms: i32 },
    Progress { text: String, title: String, total: i32 },
    /// To the real program.
    HandOver,
    /// No dialog, only this exit code.
    Nothing(i32),
}

#[derive(Debug)]
pub struct Invocation {
    pub action: Action,
    pub out: print::Out,
    pub print_winid: bool,
    /// The file and the entry to keep the answer in.
    pub dont_again: Option<(PathBuf, String)>,
}

const USAGE: &str = "Usage: kdialog [options] [arg]

Message boxes:
  --yesno, --yesnocancel, --warningyesno, --warningyesnocancel, --warningcontinuecancel,
  --msgbox, --sorry, --error <text> [details]
  --detailedsorry, --detailederror <text> <details>
  --dontagain <file:entry>                 offer not to ask again, and keep the answer
  --yes-label, --no-label, --cancel-label, --continue-label, --ok-label <text>

Other dialogs:
  --inputbox <text> [init]                 ask for a line of text
  --password, --newpassword <text>         ask for a password
  --textbox <file> [width height]          show a text
  --textinputbox <text> [init [width height]]
  --imgbox <file>                          show a picture
  --imginputbox <file> [text]
  --combobox <text> item [item] ...        choose one, see also --default
  --menu <text> tag item [tag item] ...
  --checklist, --radiolist <text> tag item on/off [tag item on/off] ...
  --getopenfilename, --getopenurl [startDir] [filter]
  --getsavefilename, --getsaveurl [startDir] [filter]
  --getexistingdirectory [startDir]
  --geticon [group] [context]              needs the real kdialog
  --progressbar <text> [total]
  --getcolor                               see also --default, --format
  --slider <text> <min> <max> <step>
  --calendar <text>                        see also --default, --dateformat
  --passivepopup <text> [seconds]          send a notification, see also --icon

Options:
  --title <text>, --geometry <WxH>, --multiple, --separate-output, --print-winid
  -h, --help                               print this
  -v, --version                            print the version

The dialogs are drawn by rustop-dialog; the options are kdialog's.
";

pub fn parse(args: &[OsString], env: &Env) -> Result<Invocation, Fail> {
    let options = args::read(args)?;
    let only = |text: &str| Invocation { action: Action::Print(text.into()), out: Default::default(), print_winid: false, dont_again: None };
    if options.has("version") {
        return Ok(only("kdialog 26.12.0\n"));
    }
    let Some((name, mode)) = options.mode().filter(|_| !options.about()) else { return Ok(only(USAGE)) };
    let dont_again = dontagain::asked(&options).filter(|_| mode.is_message()).map(|(file, entry)| (dontagain::file(&file, env.config), entry));
    let stored = dont_again.as_ref().and_then(|(file, entry)| dontagain::read(&build::contents(env, file)?, entry));
    Ok(Invocation {
        action: build::action(name, mode, &options, env, stored)?,
        out: print::Out::new(mode, &options),
        print_winid: options.has("print-winid"),
        dont_again,
    })
}

/// Makes `text` what stdin has to say, for the program that takes over after it was read.
fn give_back(text: &str) {
    // SAFETY: it only makes a new file, whose descriptor is ours.
    let mut file = match unsafe { libc::memfd_create(c"stdin".as_ptr(), 0) } {
        -1 => return,
        fd => unsafe { File::from_raw_fd(fd) },
    };
    if file.write_all(text.as_bytes()).and_then(|()| file.rewind()).is_ok() {
        // SAFETY: both are open files; nothing here reads stdin any more.
        unsafe { libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&file), 0) };
    }
}

/// The process: parse, show, print, exit code.
pub fn main(args: &[OsString]) -> i32 {
    let env = Env {
        cwd: &std::env::current_dir().unwrap_or_else(|_| "/".into()),
        home: &std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(),
        config: &rustop_common::config_dir(),
        today: today(),
        read: &|path| {
            let (bytes, cut) = if path == Path::new("-") { read_most(io::stdin(), MOST) } else { read_file(path, MOST) }?;
            if cut {
                complain(&cut_off(path));
            }
            Ok(bytes)
        },
        opens: &|path| File::open(path).is_ok(),
        is_dir: &Path::is_dir,
    };
    let invocation = match parse(args, &env) {
        Ok(invocation) => invocation,
        Err(fail) => {
            complain(&fail.stderr);
            return fail.code;
        }
    };
    let dialog = match invocation.action {
        Action::Show(dialog) => dialog,
        Action::Nothing(code) => return code,
        Action::Print(text) => {
            print(text.as_bytes());
            return 0;
        }
        Action::Notify { title, body, icon, timeout_ms } => {
            return match notify::send("kdialog", 0, &icon, &title, &body, timeout_ms) {
                Ok(_) => 0,
                Err(e) => {
                    complain(&format!("kdialog: {e}\n"));
                    1
                }
            };
        }
        Action::Progress { text, title, total } => {
            let Err(failed) = progress::start(&text, &title, total) else { return 0 };
            if failed == progress::Failed::NoWindow {
                handover::exec("kdialog", args);
            }
            complain(&format!("kdialog: {failed}\n"));
            return 1;
        }
        Action::HandOver => {
            let e = handover::exec("kdialog", args);
            if e.kind() != io::ErrorKind::NotFound {
                complain(&format!("rustop-dialog: kdialog: {e}\n"));
            }
            // As the original fails on an option it doesn't have.
            complain("kdialog: Unknown option 'geticon'.\n");
            return 1;
        }
    };
    let mut hooks = app::Hooks::default();
    if invocation.print_winid {
        // With the window: without one the real program prints its own.
        hooks.feed = Some(Box::new(|_| print(b"winId: 0\n")));
    }
    match app::run((*dialog).clone(), hooks) {
        Ok(answer) => {
            if let Some((file, entry)) = &invocation.dont_again
                && answer.dont_again
                && let Some(value) = dontagain::kept(invocation.out.mode, &answer.how)
                && let Err(e) = dontagain::save(file, entry, value)
            {
                complain(&format!("kdialog: {}: {e}\n", file.display()));
            }
            let (bytes, code) = print::output(&invocation.out, &answer);
            print(&bytes);
            code
        }
        // No window: the real program, if there is one.
        Err(e) => {
            if let Kind::TextView { text, editable: false, .. } = &dialog.kind {
                give_back(text);
            }
            handover::exec("kdialog", args);
            complain(&format!("rustop-dialog: {e}\n"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::print::output;
    use super::*;
    use crate::request::{Answer, Button, Files, FilesMode, Filter, How, Icon, List, Select, Text, Value};
    use std::os::unix::ffi::OsStringExt;

    const GLOBS2: &str = "# a comment\n50:image/png:*.png\n50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n";

    /// The only folders are `/`, `/work` and `/home/u/Documents`. `files` are all there is to open.
    fn parse_with(args: &[OsString], files: &[(&str, &[u8])]) -> Result<Invocation, Fail> {
        let folders = ["/", "/work", "/home/u", "/home/u/Documents"].map(Path::new);
        let file = |path: &Path| files.iter().find(|(name, _)| Path::new(name) == path).map(|(_, bytes)| bytes.to_vec());
        let env = Env {
            cwd: Path::new("/work"),
            home: Path::new("/home/u"),
            config: Path::new("/home/u/.config"),
            today: (2026, 12, 28),
            read: &|path| file(path).ok_or(io::ErrorKind::NotFound.into()),
            opens: &|path| file(path).is_some(),
            is_dir: &|path| folders.contains(&path),
        };
        parse(args, &env)
    }
    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }
    fn p(args: &[&str]) -> Result<Invocation, Fail> {
        let files: [(&str, &[u8]); 5] =
            [("-", b"from\nstdin\n"), ("/work/a.txt", b"one\r\ntwo\xff\n\n"), ("/work/-", b"a file"), ("/work/a.png", b""), ("/usr/share/mime/globs2", GLOBS2.as_bytes())];
        parse_with(&os(args), &files)
    }
    fn p_with_config(args: &[&str], config: &str) -> Invocation {
        parse_with(&os(args), &[("/home/u/.config/f", config.as_bytes()), ("/abs/f", b"[Notification Messages]\nx=true\n")]).unwrap()
    }
    fn show(args: &[&str]) -> Dialog {
        match p(args).unwrap().action {
            Action::Show(dialog) => *dialog,
            other => panic!("{args:?}: {other:?}"),
        }
    }
    fn out(args: &[&str], answer: Answer) -> (Vec<u8>, i32) {
        show(args);
        output(&p(args).unwrap().out, &answer)
    }
    fn ended(how: How) -> Answer {
        Answer { how, ..Default::default() }
    }
    fn ok(value: Value) -> Answer {
        Answer { how: How::Ok, value, dont_again: false }
    }
    fn typed(text: &str) -> Answer {
        ok(Value::Text(text.into()))
    }
    fn rows(rows: &[&[&str]]) -> Answer {
        ok(Value::Rows(rows.iter().map(|row| row.iter().map(|cell| cell.to_string()).collect()).collect()))
    }
    fn code(args: &[&str], how: How) -> i32 {
        let (bytes, code) = out(args, ended(how));
        assert!(!p(args).unwrap().out.mode.is_message() || bytes.is_empty());
        code
    }
    fn list(args: &[&str]) -> List {
        let Kind::List(list) = show(args).kind else { panic!() };
        list
    }
    fn files(args: &[&str]) -> Files {
        let Kind::Files(files) = show(args).kind else { panic!() };
        files
    }
    fn plain(s: &str) -> Text {
        Text { s: s.into(), ..Default::default() }
    }
    fn labels(args: &[&str]) -> Vec<(String, How)> {
        show(args).buttons.into_iter().map(|b| (b.label, b.how)).collect()
    }
    fn stderr(args: &[&str]) -> String {
        let fail = p(args).unwrap_err();
        assert_eq!(fail.code, 1, "{args:?}");
        fail.stderr
    }

    #[test]
    fn message_box_exit_codes() {
        for mode in ["--yesno", "--warningyesno"] {
            assert_eq!([How::Ok, How::No, How::Closed].map(|how| code(&[mode, "q"], how)), [0, 1, 2], "{mode}");
        }
        for mode in ["--yesnocancel", "--warningyesnocancel"] {
            assert_eq!([How::Ok, How::No, How::Cancel, How::Closed].map(|how| code(&[mode, "q"], how)), [0, 1, 2, 2], "{mode}");
        }
        for mode in ["--msgbox", "--sorry", "--error", "--detailedsorry", "--detailederror"] {
            assert_eq!([How::Ok, How::Closed].map(|how| code(&[mode, "m"], how)), [0, 2], "{mode}");
            assert_eq!(labels(&[mode, "m"]), [("OK".into(), How::Ok)], "{mode}");
        }
        assert_eq!([How::Ok, How::No, How::Closed].map(|how| code(&["--warningcontinuecancel", "q"], how)), [0, 1, 2]);
        let d = show(&["--warningcontinuecancel", "w", "--continue-label", "&Go"]);
        assert_eq!(d.buttons, [Button { label: "Cancel".into(), how: How::No }, Button { label: "Go".into(), how: How::Ok }]);
        assert_eq!((d.title.as_str(), d.closable), ("KDialog", true));
        assert_eq!(code(&["--inputbox", "t"], How::Closed), 1);
    }

    #[test]
    fn labels_belong_to_their_buttons() {
        let all = ["--yes-label", "Y", "--no-label", "N", "--cancel-label", "C&&A", "--continue-label", "G", "--ok-label", "&K"];
        let labels = |mode: &str| labels(&[&[mode, "t"], &all[..]].concat()).into_iter().map(|(label, _)| label).collect::<Vec<_>>();
        for (mode, want) in [
            ("--yesno", &["N", "Y"][..]),
            ("--warningyesno", &["N", "Y"]),
            ("--yesnocancel", &["C&A", "N", "Y"]),
            ("--warningyesnocancel", &["C&A", "N", "Y"]),
            ("--warningcontinuecancel", &["C&A", "G"]),
            ("--msgbox", &["K"]),
            ("--detailederror", &["K"]),
            ("--inputbox", &["Cancel", "OK"]),
            ("--calendar", &["Cancel", "OK"]),
            ("--textinputbox", &["OK"]),
        ] {
            assert_eq!(labels(mode), want, "{mode}");
        }
    }

    #[test]
    fn buttons_mean_what_they_say_and_enter_accepts() {
        let (ok, no, cancel) = (How::Ok, How::No, How::Cancel);
        for (mode, want) in [
            ("--yesno", vec![("No", &no), ("Yes", &ok)]),
            ("--warningyesno", vec![("No", &no), ("Yes", &ok)]),
            ("--yesnocancel", vec![("Cancel", &cancel), ("No", &no), ("Yes", &ok)]),
            ("--warningyesnocancel", vec![("Cancel", &cancel), ("No", &no), ("Yes", &ok)]),
            ("--warningcontinuecancel", vec![("Cancel", &no), ("Continue", &ok)]),
            ("--msgbox", vec![("OK", &ok)]),
            ("--sorry", vec![("OK", &ok)]),
            ("--detailedsorry", vec![("OK", &ok)]),
            ("--error", vec![("OK", &ok)]),
            ("--detailederror", vec![("OK", &ok)]),
        ] {
            let d = show(&[mode, "t"]);
            assert_eq!(d.buttons.iter().map(|b| (b.label.as_str(), &b.how)).collect::<Vec<_>>(), want, "{mode}");
            assert_eq!(d.default.map(|i| &d.buttons[i].how), Some(&ok), "{mode}");
        }
    }

    #[test]
    fn icons_and_titles() {
        for (mode, want) in [
            ("--yesno", Icon::Question),
            ("--yesnocancel", Icon::Question),
            ("--warningyesno", Icon::Warning),
            ("--warningyesnocancel", Icon::Warning),
            ("--warningcontinuecancel", Icon::Warning),
            ("--sorry", Icon::Warning),
            ("--detailedsorry", Icon::Warning),
            ("--error", Icon::Error),
            ("--detailederror", Icon::Error),
            ("--msgbox", Icon::Info),
        ] {
            // `--icon` is the window's.
            assert!(matches!(show(&[mode, "t", "--icon", "x"]).kind, Kind::Message { icon, .. } if icon == want), "{mode}");
        }
        assert_eq!(show(&["--msgbox", "t", "--title", r"a\nb"]).title, r"a\nb");
        assert_eq!(show(&["--getcolor", "--title="]).title, "KDialog");
    }

    #[test]
    fn errors() {
        for (args, want) in [
            (&["--bogus"][..], "Unknown option 'bogus'."),
            (&["--alpha", "--yesno", "q"], "Unknown option 'alpha'."),
            (&["--caption=x"], "Unknown option 'caption'."),
            (&["--passwordbox", "x"], "Unknown option 'passwordbox'."),
            (&["-title", "x"], "Unknown options: t, i, t, l, e."),
            (&["--slider", "t", "-5", "5", "1"], "Unknown option '5'."),
            (&["--yesno"], "Missing value after '--yesno'."),
            (&["--multiple=x", "--getopenfilename"], "Unexpected value after '--multiple'."),
            (&["--slider=x"], "Unexpected value after '--slider'."),
            (&["--bogus", "--yesno"], "Missing value after '--yesno'."),
            (&["-v=x"], "Unexpected value after '-v'."),
            (&["--version", "--bogus"], "Unknown option 'bogus'."),
        ] {
            assert_eq!(stderr(args), format!("kdialog: {want}\n"), "{args:?}");
        }
        for (args, want) in [
            (&["--combobox", "t"][..], "--combobox <text> item [item] ..."),
            (&["--menu", "t", "tag"], "--menu text tag item [tag item] ..."),
            (&["--checklist", "t", "a", "b"], "--checklist text tag item on/off [tag item on/off] ..."),
            (&["--radiolist", "t", "a", "b"], "--radiolist text tag item on/off [tag item on/off] ..."),
            (&["--slider", "t", "1", "2"], "--slider <text> <min> <max> <step>"),
            (&["--slider", "t", "1", "2", "3", "4"], "--slider <text> <min> <max> <step>"),
            (&["--slider"], "--slider <text> <min> <max> <step>"),
        ] {
            assert_eq!(p(args).unwrap_err(), Fail { stderr: format!("Syntax: {want}\n"), code: 255 }, "{args:?}");
        }
        for args in [&[][..], &["stray"], &["--title", "x"], &["--help"], &["-h"], &["--help-all"], &["--author"], &["--license"], &["--help", "--yesno", "q"]] {
            assert!(matches!(p(args).unwrap().action, Action::Print(text) if text == USAGE), "{args:?}");
        }
        for args in [&["--version"][..], &["-v"], &["-hv"], &["--yesno", "q", "--version"]] {
            assert!(matches!(p(args).unwrap().action, Action::Print(v) if v == "kdialog 26.12.0\n"), "{args:?}");
        }
    }

    #[test]
    fn arguments_are_read_as_qt_reads_them() {
        let asked = |args: &[&str]| {
            let Kind::Message { text, details, .. } = show(args).kind else { panic!() };
            (text.s, details)
        };
        assert_eq!(asked(&["--yesno", "-foo"]).0, "-foo");
        assert_eq!(asked(&["--yesno", "--title"]).0, "--title");
        assert_eq!(asked(&["--yesno=a=b"]).0, "a=b");
        assert_eq!(asked(&["--yesno", "a", "--yesno", "b"]).0, "b");
        assert_eq!(asked(&["more", "--error", "a"]), ("a".into(), Some("more".into())));
        assert_eq!(asked(&["--error", "a", "--", "--more"]).1, Some("--more".into()));
        assert_eq!(asked(&["--error", "a", "-"]).1, Some("-".into()));
        // The first mode in kdialog's order, not on the line.
        assert_eq!(asked(&["--msgbox", "m", "--sorry", "s"]).0, "s");
        assert!(matches!(show(&["--calendar", "c", "--inputbox", "i"]).kind, Kind::Entry { .. }));
        assert_eq!(files(&["--getsavefilename", "--getopenfilename"]).mode, FilesMode::Open);
        // Accepted, and nothing more.
        assert_eq!(asked(&["--yesno", "q", "--attach", "7", "--embed", "8", "--desktopfile", "x"]), ("q".into(), None));
        assert!(p(&["--yesno", "q", "--print-winid"]).unwrap().print_winid && !p(&["--yesno", "q"]).unwrap().print_winid);
    }

    #[test]
    fn list_outputs() {
        let cl = ["--checklist", "t", "a", "A", "on", "c d", "C", "off"];
        let separate = [&cl[..], &["--separate-output"]].concat();
        let both = [&["true", "a", "A"][..], &["false", "c d", "C"]];
        assert_eq!(out(&cl, rows(&both)), (b"\"a\" \"c d\" \n".to_vec(), 0));
        assert_eq!(out(&cl, rows(&[&["true", "a\"b", "A"]])).0, b"\"a\"b\" \n");
        assert_eq!(out(&separate, rows(&both)), (b"a\nc d\n".to_vec(), 0));
        assert_eq!(out(&separate, rows(&[&["true", "", "A"]])), (vec![], 0));
        assert_eq!(out(&cl, rows(&[])), (vec![], 0));
        assert_eq!(out(&separate, rows(&[])), (vec![], 0));
        assert_eq!(out(&cl, ended(How::Cancel)), (vec![], 1));
        let menu = ["--menu", "t", "k1", "One", "k2", "Two"];
        assert_eq!(out(&menu, rows(&[&["k2", "Two"]])), (b"k2\n".to_vec(), 0));
        assert_eq!(out(&menu, ended(How::Cancel)), (vec![], 1));
        // The filter can leave nothing to choose.
        assert_eq!(out(&menu, rows(&[])), (vec![], 1));
        let radio = ["--radiolist", "t", "a", "A", "off"];
        assert_eq!(out(&radio, rows(&[&["true", "a", "A"]])), (b"a\n".to_vec(), 0));
        assert_eq!(out(&radio, ended(How::Cancel)), (b"\n".to_vec(), 1));
    }

    #[test]
    fn lists() {
        let menu = list(&["--menu", r"a\nb", "k1", r"One\n", "k2", "Two", "rest"]);
        assert_eq!((menu.text, menu.rows, menu.hidden), (plain("a\nb"), vec![vec!["k1".into(), r"One\n".into()], vec!["k2".into(), "Two".into()]], vec![0]));
        assert!(menu.select == Select::One && !menu.show_header && !menu.state_column && menu.preselect == Some(0));
        // The item's text, not its tag.
        assert_eq!(list(&["--menu", "t", "k1", "One", "k2", "Two", "--default", "Two"]).preselect, Some(1));
        assert_eq!(list(&["--menu", "t", "k1", "One", "k2", "Two", "--default", "k2"]).preselect, Some(0));
        let states = |args: &[&str]| list(args).rows.into_iter().map(|row| row[0].clone()).collect::<Vec<_>>();
        let rows = ["t", "a", "A", "on", "b", "B", "ON", "c", "C", "on", "d", "D"];
        assert_eq!(states(&[&["--checklist"], &rows[..]].concat()), ["true", "false", "true"]);
        assert_eq!(states(&[&["--radiolist"], &rows[..]].concat()), ["false", "false", "true"]);
        assert_eq!(states(&["--radiolist", "t", "a", "A", "off", "b", "B", "off"]), ["true", "false"]);
        let check = list(&["--checklist", "t", "a", "A", "on"]);
        assert!(check.select == Select::Check && check.state_column && check.hidden == [1] && check.rows == [["true", "a", "A"]]);
        assert_eq!(list(&["--radiolist", "t", "a", "A", "on"]).select, Select::Radio);
    }

    #[test]
    fn text_and_details() {
        let d = show(&["--error", r"a\nb\tc\\", r"mo\nre"]);
        assert!(matches!(&d.kind, Kind::Message { text, details: Some(x), icon: Icon::Error, .. } if text.s == "a\nb\\tc\\" && x == "mo\nre"));
        for args in [&["--error", "a"][..], &["--error", "a", "b", "c"], &["--error", "a", ""]] {
            assert!(matches!(show(args).kind, Kind::Message { details: None, .. }));
        }
        let text = |s: &str| match show(&["--msgbox", s]).kind {
            Kind::Message { text, .. } => {
                assert_eq!(text.lenient, text.markup);
                (text.s, text.markup)
            }
            _ => panic!(),
        };
        assert_eq!(text(r"<b>x</b>\ny"), ("<b>x</b> y".into(), true));
        for s in ["<b>AT&T</b><br>second line&nbsp;here", "<p>1 < 2<p><font color=red>b</font>", "<ul><li>a<li>b</ul>"] {
            assert_eq!(text(s), (s.into(), true));
        }
        for s in ["1 < 2", "a &amp; b", "a&nbsp;b", "AT&T <3", "<b>open", "a\\"] {
            assert_eq!(text(s), (s.into(), false));
        }
    }

    #[test]
    fn fields() {
        for mode in ["--inputbox", "--password", "--newpassword", "--combobox"] {
            let args = [mode, "t", "a"];
            assert_eq!(out(&args, typed("x y")), (b"x y\n".to_vec(), 0), "{mode}");
            assert_eq!(out(&args, Answer { how: How::Closed, ..typed("x") }), (b"\n".to_vec(), 1), "{mode}");
        }
        assert!(matches!(show(&["--inputbox", r"a\nb", r"a\nb"]).kind, Kind::Entry { text, value, choices, hide: false, number: None, .. }
            if text == plain("a\nb") && value == r"a\nb" && choices.is_empty()));
        assert!(matches!(show(&["--password", "t"]).kind, Kind::Password { username: false, verify: false, .. }));
        assert!(matches!(show(&["--newpassword", "t"]).kind, Kind::Password { username: false, verify: true, .. }));
        assert!(matches!(show(&["--combobox", "t", "a", "b", "--default", "b"]).kind, Kind::Entry { value, choices, free: false, .. } if value == "b" && choices == ["a", "b"]));
        assert_eq!(out(&["--combobox", "t", "a"], typed("")), (b"\n".to_vec(), 0));
    }

    #[test]
    fn texts_and_pictures() {
        let view = |args: &[&str]| {
            let d = show(args);
            assert_eq!(d.buttons.len(), 1);
            let Kind::TextView { prompt, text, editable, .. } = d.kind else { panic!() };
            (prompt.s, text, editable, d.width.zip(d.height))
        };
        assert_eq!(view(&["--textbox", "a.txt"]), (String::new(), "one\ntwo\u{fffd}\n".into(), false, None));
        assert_eq!(view(&["--textbox", "-", "300", "200"]), (String::new(), "from\nstdin".into(), false, Some((300.0, 200.0))));
        assert_eq!(view(&["--textbox", "/dev/stdin"]).1, "from\nstdin");
        assert_eq!(view(&["--textbox", "/work/a.txt", "300"]).3, None);
        assert_eq!(view(&["--textinputbox", r"a\nb", r"c\nd"]), ("a\nb".into(), "c\nd".into(), true, Some((400.0, 200.0))));
        assert_eq!(view(&["--textinputbox", "t", "i", "500", "300"]).3, Some((500.0, 300.0)));
        assert_eq!(view(&["--textinputbox", "t", "i", "500", "300", "--geometry", "=640X480-1+2"]).3, Some((640.0, 480.0)));
        for bad in ["+10+10", "x", "640", "0x5", "640xa", "é"] {
            assert_eq!(show(&["--msgbox", "m", "--geometry", bad]).width, None, "{bad}");
        }

        assert_eq!(out(&["--textbox", "a.txt"], ended(How::Ok)), (vec![], 0));
        assert_eq!(out(&["--textbox", "a.txt"], ended(How::Closed)), (vec![], 1));
        assert_eq!(out(&["--imgbox", "a.png"], ended(How::Ok)), (vec![], 0));
        assert_eq!(out(&["--imgbox", "a.png"], ended(How::Closed)), (vec![], 1));
        assert_eq!(out(&["--imginputbox", "a.png"], typed("x")), (b"x\n".to_vec(), 0));
        assert_eq!(out(&["--imginputbox", "a.png"], Answer { how: How::Closed, ..typed("x") }), (b"\n".to_vec(), 1));
        assert_eq!(out(&["--textinputbox", "t"], typed("a\nb")), (b"a\nb\n".to_vec(), 0));
        assert_eq!(out(&["--textinputbox", "t"], Answer { how: How::Closed, ..typed("a\nb") }), (b"a\nb\n".to_vec(), 1));

        assert!(matches!(show(&["--imgbox", "a.png"]).kind, Kind::Picture { path, text: None, entry: false } if path == Path::new("/work/a.png")));
        assert!(matches!(show(&["--imginputbox", "a.png", r"a\nb"]).kind, Kind::Picture { text: Some(text), entry: true, .. } if text == plain("a\nb")));
        // Only `--textbox` knows stdin.
        assert!(matches!(show(&["--imgbox", "-"]).kind, Kind::Picture { path, .. } if path == Path::new("/work/-")));
        assert_eq!(p(&["--textbox", "none"]).unwrap().action, Action::Nothing(0));
        assert_eq!(p(&["--imgbox", "none"]).unwrap().action, Action::Nothing(0));
        assert_eq!(p(&["--imginputbox", "none"]).unwrap().action, Action::Print("\n".into()));
    }

    #[test]
    fn without_a_window() {
        let popup = |args: &[&str]| match p(args).unwrap().action {
            Action::Notify { title, body, icon, timeout_ms } => (title, body, icon, timeout_ms),
            other => panic!("{other:?}"),
        };
        assert_eq!(popup(&["--passivepopup", r"a\nb", "5"]), ("KDialog".into(), "a\nb".into(), "dialog-information".into(), 5000));
        assert_eq!(popup(&["--passivepopup", "t", "--title", "T", "--icon", "x"]), ("T".into(), "t".into(), "x".into(), 10_000));
        for (seconds, want) in [("0", 10_000), ("abc", 10_000), ("1.5", 10_000), ("-3", -1), ("-9999999", -1), ("9999999", i32::MAX)] {
            assert_eq!(popup(&["--passivepopup", "t", "--", seconds]).3, want, "{seconds}");
        }
        assert_eq!(p(&["--geticon", "Desktop"]).unwrap().action, Action::HandOver);
        for (args, want) in [(&["--progressbar", r"a\nb", "7"][..], 7), (&["--progressbar", r"a\nb"], 100), (&["--progressbar", r"a\nb", "7", "8"], 100)] {
            assert_eq!(p(args).unwrap().action, Action::Progress { text: "a\nb".into(), title: "KDialog".into(), total: want });
        }
    }

    #[test]
    fn file_dialogs() {
        let start = |given: &str| {
            let f = files(&["--getsavefilename", given]);
            (f.folder, f.name)
        };
        let documents = || Some(PathBuf::from("/home/u/Documents"));
        for (given, folder, name) in [
            ("~/Documents", documents(), None),
            ("~", Some("/home/u".into()), None),
            ("~/Documents/new.txt", documents(), Some("new.txt")),
            ("/home/u/Documents/", documents(), None),
            ("file:///home/u/Documents/a%20b", documents(), Some("a b")),
            (".", Some("/work".into()), None),
            ("..", Some("/".into()), None),
            ("a.txt", Some("/work".into()), Some("a.txt")),
            ("./sub/a.txt", Some("/work/sub".into()), Some("a.txt")),
            ("/no/such/dir", Some("/no/such".into()), Some("dir")),
            ("/no/such/", Some("/no/such".into()), None),
            (":label", None, None),
            ("sftp://host/x", None, None),
            ("", None, None),
        ] {
            assert_eq!(start(given), (folder, name.map(OsString::from)), "{given}");
        }
        assert_eq!(files(&["--getopenfilename"]), Files::default());
        let mode = |args: &[&str]| files(args).mode;
        assert_eq!(mode(&["--getopenfilename", "--multiple"]), FilesMode::OpenMany);
        assert_eq!(mode(&["--getopenurl"]), FilesMode::Open);
        assert_eq!((mode(&["--getsaveurl", "--multiple"]), mode(&["--getsavefilename"])), (FilesMode::Save, FilesMode::Save));
        assert_eq!(mode(&["--getexistingdirectory"]), FilesMode::Folder);
        assert_eq!(labels(&["--getsavefilename"]), [("Cancel".into(), How::Cancel), ("Save".into(), How::Ok)]);
    }

    #[test]
    fn file_filters() {
        let filters = |given: &str| files(&["--getopenfilename", "/", given]).filters.into_iter().map(|f| (f.name, f.patterns.join(" "))).collect::<Vec<_>>();
        for (given, want) in [
            ("*.cpp *.cc|C++ files|*.h|Headers", &[("C++ files", "*.cpp *.cc"), ("Headers", "*.h")][..]),
            ("*.txt|Text files (*.txt)", &[("Text files", "*.txt")]),
            ("Images (*.png *.jpg)", &[("Images", "*.png *.jpg")]),
            ("Images (*.png);;All (*)", &[("Images", "*.png"), ("All", "*")]),
            (r"*.a\n*.b|B", &[("", "*.a"), ("B", "*.b")]),
            ("*.a|A|*.b|", &[("A", "*.a"), ("", "*.b")]),
            ("image/jpeg image/png", &[("image/jpeg", "*.jpg *.jpeg"), ("image/png", "*.png")]),
            ("application/octet-stream", &[("application/octet-stream", "*")]),
            ("", &[]),
        ] {
            assert_eq!(filters(given), want.iter().map(|(n, p)| (n.to_string(), p.to_string())).collect::<Vec<_>>(), "{given}");
        }
        assert_eq!(files(&["--getexistingdirectory", "/", "*.a"]).filters, Vec::<Filter>::new());
    }

    #[test]
    fn file_answers() {
        let a = ok(Value::Files { paths: vec!["/a b".into(), "/c#".into()], filter: 0 });
        let one = ok(Value::Files { paths: vec!["/é (1)%\"?.txt".into()], filter: 0 });
        for (args, want) in [
            (&["--getopenfilename", "--multiple"][..], "/a b /c# \n"),
            (&["--getopenfilename", "--multiple", "--separate-output"], "/a b\n/c#\n"),
            (&["--getopenurl", "--multiple"], "file:///a b file:///c%23 \n"),
            (&["--getopenurl", "--multiple", "--separate-output"], "file:///a b\nfile:///c%23\n"),
        ] {
            assert_eq!(out(args, a.clone()), (want.into(), 0), "{args:?}");
        }
        for (mode, want) in [
            ("--getopenfilename", "/é (1)%\"?.txt\n"),
            ("--getsavefilename", "/é (1)%\"?.txt\n"),
            ("--getexistingdirectory", "/é (1)%\"?.txt\n"),
            ("--getopenurl", "file:///é (1)%25%22%3F.txt\n"),
            ("--getsaveurl", "file:///é (1)%25%22%3F.txt\n"),
        ] {
            assert_eq!(out(&[mode], one.clone()), (want.into(), 0), "{mode}");
            assert_eq!(out(&[mode], ended(How::Closed)), (vec![], 1), "{mode}");
        }
        assert_eq!(out(&["--getsavefilename", "--multiple"], one).0, "/é (1)%\"?.txt\n".as_bytes());
    }

    #[test]
    fn names_that_are_not_utf8_keep_their_bytes() {
        let bytes = |b: &[u8]| OsString::from_vec(b.to_vec());
        let Action::Show(d) = parse_with(&["--getsavefilename".into(), bytes(b"~/Documents/a\xffb")], &[]).unwrap().action else { panic!() };
        assert!(matches!(d.kind, Kind::Files(f) if f.name == Some(bytes(b"a\xffb"))));
        let answer = ok(Value::Files { paths: vec![bytes(b"/a\xffb").into()], filter: 0 });
        assert_eq!(out(&["--getopenfilename"], answer.clone()).0, b"/a\xffb\n");
        assert_eq!(out(&["--getopenurl"], answer).0, b"file:///a%FFb\n");
        assert_eq!(parse_with(&[bytes(b"--textbox=\xff")], &[]).unwrap().action, Action::Nothing(0));
        assert_eq!(parse_with(&[bytes(b"--\xff")], &[]).unwrap_err().stderr, "kdialog: Unknown option '\u{fffd}'.\n");
    }

    #[test]
    fn colours() {
        let c = || ok(Value::Color([255, 128, 0, 255]));
        assert_eq!(out(&["--getcolor"], c()), (b"#ff8000\n".to_vec(), 0));
        assert_eq!(out(&["--getcolor"], ended(How::Cancel)), (vec![], 1));
        for (format, want) in [
            ("%d,%d,%d", "255,128,0"),
            ("%f %f %f", "1.000000 0.501961 0.000000"),
            ("#%02X%02X%02X", "#FF8000"),
            ("%3d|%-4i|%+lld", "255|128 |+0"),
            ("%.2f/%.0e/%g", "1.00/5e-01/0"),
            ("é%u%%%u%s%u", "é255%128%s0"),
            ("%*d %d %d", "255 128 0"),
            ("%d", "Invalid format pattern"),
            ("%d %d %d %d", "Invalid format pattern"),
            ("%d %d %f", "Invalid format pattern"),
            ("% d % d % d", "Invalid format pattern"),
            ("", "Invalid format pattern"),
            ("%", "Invalid format pattern"),
        ] {
            assert_eq!(out(&["--getcolor", "--format", format], c()), (format!("{want}\n").into_bytes(), 0), "{format}");
        }
        for (default, want) in [
            ("#ff8000", [255, 128, 0]),
            ("#f80", [255, 136, 0]),
            ("#11ff8000", [255, 128, 0]),
            ("Light Blue", [173, 216, 230]),
            ("#1234", [0; 3]),
            ("rgb(1,2,3)", [0; 3]),
            ("#ééé", [0; 3]),
            ("bogus", [0; 3]),
        ] {
            let [r, g, b] = want;
            assert!(matches!(show(&["--getcolor", "--default", default]).kind, Kind::Color { rgba, alpha: false, .. } if rgba == [r, g, b, 255]), "{default}");
        }
    }

    #[test]
    fn sliders_and_calendars() {
        let slider = |args: [&str; 3]| match show(&[&["--slider", "--", r"a\nb"], &args[..]].concat()).kind {
            Kind::Scale { text, value, min, max, step, hide_value: false } if text == plain("a\nb") => (value, min, max, step),
            other => panic!("{other:?}"),
        };
        // As PySide6's QSlider answers them.
        assert_eq!(slider(["1", "10", "2"]), (1, 1, 10, 2));
        assert_eq!(slider(["-5", "5", "1"]), (0, -5, 5, 1));
        assert_eq!(slider(["-10", "-5", "1"]), (-5, -10, -5, 1));
        assert_eq!(slider(["5", "1", "x"]), (1, 1, 1, 0));
        assert_eq!(out(&["--slider", "t", "1", "9", "1"], ok(Value::Number(7.0))), (b"7\n".to_vec(), 0));
        assert_eq!(out(&["--slider", "t", "1", "9", "1"], ended(How::Closed)), (vec![], 1));

        let d = || ok(Value::Date { year: 2026, month: 12, day: 28 });
        assert_eq!(out(&["--calendar", "t"], d()), (b"Mon Dec 28 2026\n".to_vec(), 0));
        assert_eq!(out(&["--calendar", "t", "--dateformat", "yyyy-MM-dd"], d()).0, b"2026-12-28\n");
        assert_eq!(out(&["--calendar", "t"], ended(How::Cancel)), (vec![], 1));
        let date = |args: &[&str]| match show(&[&["--calendar", "t"], args].concat()).kind {
            Kind::Calendar { year, month, day, .. } => (year, month, day),
            _ => panic!(),
        };
        assert_eq!(date(&[]), (2026, 12, 28));
        assert_eq!(date(&["--default", "Sat Feb 3 2024"]), (2024, 2, 3));
        assert_eq!(date(&["--default", "2024-02-03"]), (2026, 12, 28));
        assert_eq!(date(&["--default", "2024-02-03", "--dateformat", "yyyy-MM-dd"]), (2024, 2, 3));
    }

    #[test]
    fn dont_again_file() {
        let cfg = "[Other]\nk=v\n\n[Notification Messages]\nasked=true\nno=false\n";
        assert_eq!((dontagain::read(cfg, "asked"), dontagain::read(cfg, "no"), dontagain::read(cfg, "x")), (Some(true), Some(false), None));
        assert_eq!(dontagain::write(cfg, "x", false), "[Other]\nk=v\n\n[Notification Messages]\nasked=true\nno=false\nx=false\n");
        assert_eq!(dontagain::write("", "x", true), "[Notification Messages]\nx=true\n");
        assert_eq!(dontagain::write("[A]\nx=1", "x", true), "[A]\nx=1\n\n[Notification Messages]\nx=true\n");
        // Another group's entry is not ours, and what comes after the group stays after it.
        let cfg = "[A]\nx=true\n[Notification Messages]\n y = no \r\nempty=\n\n[B]\nz=true\n";
        assert_eq!(["x", "y", "z", "empty"].map(|e| dontagain::read(cfg, e)), [None, Some(false), None, None]);
        assert_eq!(dontagain::write(cfg, "x", true), "[A]\nx=true\n[Notification Messages]\n y = no \r\nempty=\nx=true\n\n[B]\nz=true\n");
        assert_eq!(dontagain::write(cfg, "empty", true), cfg.replace("empty=", "empty=true"));
        // A name can't end its line, its key or its group.
        for entry in ["a=b", "a\n[B]", " a ", r"a\b", "é"] {
            let text = dontagain::write(cfg, entry, true);
            assert_eq!((dontagain::read(&text, entry), text.lines().count()), (Some(true), cfg.lines().count() + 1), "{entry:?}");
        }
        assert_eq!(dontagain::write("", "a=[b] ", true), "[Notification Messages]\na\\x3d\\x5bb\\x5d\\s=true\n");
    }

    #[test]
    fn a_kept_answer_is_given_again() {
        let cfg = "[Notification Messages]\nasked=true\nno=false\n";
        let code = |mode: &str, asked: &str| match p_with_config(&[mode, "q", "--dontagain", asked], cfg).action {
            Action::Nothing(code) => Some(code),
            Action::Show(_) => None,
            other => panic!("{other:?}"),
        };
        for mode in ["--yesno", "--yesnocancel", "--warningyesno", "--warningyesnocancel", "--msgbox", "--sorry", "--error", "--detailedsorry", "--detailederror"] {
            assert_eq!(["f:asked", "f:no", "f:new"].map(|a| code(mode, a)), [Some(0), Some(1), None], "{mode}");
        }
        assert_eq!(["f:asked", "f:no", "f:new"].map(|a| code("--warningcontinuecancel", a)), [None, Some(0), None]);
        assert_eq!(code("--yesno", "/abs/f:x"), Some(0));

        let asks = |asked: &str| {
            let inv = p_with_config(&["--yesno", "q", "--dontagain", asked], cfg);
            let Action::Show(d) = inv.action else { panic!() };
            assert!(matches!(d.kind, Kind::Message { dont_again, .. } if dont_again == inv.dont_again.is_some()));
            inv.dont_again
        };
        assert_eq!(asks("f:new"), Some(("/home/u/.config/f".into(), "new".into())));
        for ignored in ["nocolon", "f:", ":no", "f:no:x", ""] {
            assert_eq!(asks(ignored), None, "{ignored}");
        }
        assert!(p_with_config(&["--inputbox", "q", "--dontagain", "f:no"], cfg).dont_again.is_none());
    }

    #[test]
    fn what_is_kept() {
        use args::Mode;
        let kept = |mode| [How::Ok, How::No, How::Cancel, How::Closed].map(|how| dontagain::kept(mode, &how));
        for mode in [Mode::YesNo, Mode::YesNoCancel, Mode::WarningYesNo, Mode::WarningYesNoCancel] {
            assert_eq!(kept(mode), [Some(true), Some(false), None, Some(false)], "{mode:?}");
        }
        assert_eq!(kept(Mode::WarningContinueCancel), [Some(false), None, None, None]);
        for mode in [Mode::MsgBox, Mode::Sorry, Mode::Error, Mode::DetailedSorry, Mode::DetailedError] {
            assert_eq!((dontagain::kept(mode, &How::Ok), dontagain::kept(mode, &How::Closed)), (Some(false), Some(false)), "{mode:?}");
        }
    }

    #[test]
    fn saving_keeps_the_file() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("rustop-dialog-dontagain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (real, link) = (dir.join("real"), dir.join("sub/link"));
        dontagain::save(&real, "a", true).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        symlink(&real, &link).unwrap();
        dontagain::save(&link, "b", false).unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "[Notification Messages]\na=true\nb=false\n");
        assert_eq!(real.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::write(&real, b"\xff\n").unwrap();
        assert!(dontagain::save(&real, "a", true).is_err());
        assert_eq!(std::fs::read(&real).unwrap(), b"\xff\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
