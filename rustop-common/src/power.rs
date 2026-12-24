//! The session and power commands, and whether the machine can hibernate.
use std::time::Duration;

pub const LOCK: &[&str] = &["swaylock", "-f", "-c", "000000"];
pub const LOG_OUT: &[&str] = &["swaymsg", "exit"];
pub const SUSPEND: &[&str] = &["systemctl", "suspend"];
pub const HIBERNATE: &[&str] = &["systemctl", "hibernate"];
pub const REBOOT: &[&str] = &["systemctl", "reboot"];
pub const POWER_OFF: &[&str] = &["systemctl", "poweroff"];

/// logind's CanHibernate answer in `busctl call … CanHibernate` output (`s "yes"`), or None if
/// the output isn't a string reply.
fn hibernate_answer(busctl: &str) -> Option<&str> {
    busctl.trim().strip_prefix("s \"")?.strip_suffix('"')
}

/// Whether logind says the machine can hibernate (it needs a swap file on disk at least as big
/// as RAM). Blocks: call it off the UI thread.
pub fn can_hibernate() -> bool {
    let call = ["busctl", "call", "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager", "CanHibernate"];
    crate::run(&call, Duration::from_secs(5)).is_ok_and(|out| hibernate_answer(&out) == Some("yes"))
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
}
