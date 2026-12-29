//! The built program as a script starts it, in calls that open no window and find no real program.

use std::process::{Command, Output, Stdio};

/// `rustop-dialog` where no window can open and `PATH` leads to nothing.
fn program() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rustop-dialog"));
    command.stdin(Stdio::null()).env("PATH", "/nonexistent").env_remove("RUSTOP_DIALOG_HANDED_OVER");
    for name in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"] {
        command.env_remove(name);
    }
    command
}

fn end(out: Output) -> (Option<i32>, String, String) {
    (out.status.code(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn what_only_the_real_program_has_is_an_unknown_option_without_it() {
    let qarma = "This option is not available. Please see --help for all possible usages.\n";
    for (args, code, stderr) in [
        (&["qarma", "--font-selection"][..], 255, qarma),
        (&["qarma", "--dzen", "-p"], 255, qarma),
        (&["kdialog", "--geticon", "Desktop"], 1, "kdialog: Unknown option 'geticon'.\n"),
    ] {
        assert_eq!(end(program().args(args).output().unwrap()), (Some(code), String::new(), stderr.into()), "{args:?}");
    }
}

#[test]
fn a_closed_stdout_is_no_failure() {
    let version = || {
        let mut command = program();
        command.args(["zenity", "--version"]).stderr(Stdio::piped());
        command
    };
    assert_eq!(end(version().output().unwrap()), (Some(0), "4.2.2\n".into(), String::new()));

    // A pipe that nobody reads.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    assert_eq!(end(version().stdout(writer).spawn().unwrap().wait_with_output().unwrap()), (Some(0), String::new(), String::new()));

    // No stdout at all.
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "exec \"$0\" zenity --version >&-", env!("CARGO_BIN_EXE_rustop-dialog")]);
    assert_eq!(end(shell.stdin(Stdio::null()).output().unwrap()), (Some(0), String::new(), String::new()));
}
