//! The six power choices and the commands behind them (as the old rofi powermenu.sh ran them).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Lock,
    LogOut,
    Suspend,
    Hibernate,
    Reboot,
    PowerOff,
}

pub const ALL: [Choice; 6] =
    [Choice::Lock, Choice::LogOut, Choice::Suspend, Choice::Hibernate, Choice::Reboot, Choice::PowerOff];

impl Choice {
    pub fn glyph(self) -> &'static str {
        match self {
            Choice::Lock => "\u{f033e}",
            Choice::LogOut => "\u{f0343}",
            Choice::Suspend => "\u{f0904}",
            Choice::Hibernate => "\u{f02ca}",
            Choice::Reboot => "\u{f0709}",
            Choice::PowerOff => "\u{f0425}",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Choice::Lock => "Lock",
            Choice::LogOut => "Log out",
            Choice::Suspend => "Suspend",
            Choice::Hibernate => "Hibernate",
            Choice::Reboot => "Reboot",
            Choice::PowerOff => "Power off",
        }
    }

    pub fn argv(self) -> &'static [&'static str] {
        match self {
            Choice::Lock => &["swaylock", "-f", "-c", "000000"],
            Choice::LogOut => &["swaymsg", "exit"],
            Choice::Suspend => &["systemctl", "suspend"],
            Choice::Hibernate => &["systemctl", "hibernate"],
            Choice::Reboot => &["systemctl", "reboot"],
            Choice::PowerOff => &["systemctl", "poweroff"],
        }
    }
}

/// logind's CanHibernate answer from `busctl call … CanHibernate` output (`s "yes"`),
/// or None if the output isn't a string reply.
pub fn hibernate_answer(busctl: &str) -> Option<&str> {
    busctl.trim().strip_prefix("s \"")?.strip_suffix('"')
}

/// Asks logind whether hibernate is possible. Blocks: call off the UI thread.
pub fn can_hibernate() -> Option<String> {
    let out = std::process::Command::new("busctl")
        .args(["call", "org.freedesktop.login1", "/org/freedesktop/login1"])
        .args(["org.freedesktop.login1.Manager", "CanHibernate"])
        .output()
        .ok()?;
    hibernate_answer(&String::from_utf8_lossy(&out.stdout)).map(str::to_owned)
}

/// Starts `argv` detached from this window (`setsid -f`), which closes right after.
/// Errors only if setsid can't start; setsid forks and exits at once, so it is never waited on.
pub fn run(argv: &[&str]) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    // setsid -f succeeds even when the program is missing, so check first or it fails silently.
    let prog = argv.first().copied().unwrap_or_default();
    if !on_path(prog, &std::env::var("PATH").unwrap_or_default()) {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{prog} is not installed")));
    }
    Command::new("setsid")
        .arg("-f")
        .args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// Whether `prog` is an executable file in one of `path`'s directories.
fn on_path(prog: &str, path: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    !prog.is_empty()
        && std::env::split_paths(path)
            .any(|d| d.join(prog).metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hibernate_answer_reads_busctl() {
        assert_eq!(hibernate_answer("s \"yes\"\n"), Some("yes"));
        assert_eq!(hibernate_answer("s \"na\""), Some("na"));
        assert_eq!(hibernate_answer(""), None);
        assert_eq!(hibernate_answer("Call failed: Access denied"), None);
    }

    #[test]
    fn run_starts_setsid() {
        assert!(run(&["true"]).is_ok());
    }

    #[test]
    fn run_refuses_a_missing_program() {
        let e = run(&["no-such-locker-xyz"]).unwrap_err();
        assert_eq!(e.to_string(), "no-such-locker-xyz is not installed");
        assert!(!on_path("sh", "/nonexistent"));
        assert!(on_path("sh", "/nonexistent:/usr/bin"));
        assert!(!on_path("", "/usr/bin"));
    }
}
