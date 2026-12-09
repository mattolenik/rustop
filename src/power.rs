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
    Command::new("setsid")
        .arg("-f")
        .args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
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
}
