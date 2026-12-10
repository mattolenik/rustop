//! Session and power commands listed in search (the power-button widget's argv).
use std::sync::atomic::{AtomicBool, Ordering};

/// logind said hibernation works (asked once at start; see `probe_hibernate`).
static HIBERNATE: AtomicBool = AtomicBool::new(false);

pub struct Action {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub argv: &'static [&'static str],
    /// Verb for "Enter again to …": these need a second Enter.
    pub confirm: Option<&'static str>,
    /// Listed only when logind allows hibernation.
    pub needs_hibernate: bool,
}

pub const ACTIONS: [Action; 7] = [
    Action { name: "Lock", aliases: &["lock screen"], argv: &["swaylock", "-f", "-c", "000000"], confirm: None, needs_hibernate: false },
    Action { name: "Log out", aliases: &["logout", "exit sway", "sign out"], argv: &["swaymsg", "exit"], confirm: Some("log out"), needs_hibernate: false },
    Action { name: "Suspend", aliases: &["sleep"], argv: &["systemctl", "suspend"], confirm: None, needs_hibernate: false },
    Action { name: "Hibernate", aliases: &[], argv: &["systemctl", "hibernate"], confirm: None, needs_hibernate: true },
    Action { name: "Reboot", aliases: &["restart"], argv: &["systemctl", "reboot"], confirm: Some("reboot"), needs_hibernate: false },
    Action { name: "Power off", aliases: &["shutdown", "shut down", "halt"], argv: &["systemctl", "poweroff"], confirm: Some("power off"), needs_hibernate: false },
    Action { name: "Reload sway", aliases: &["reload config"], argv: &["swaymsg", "reload"], confirm: None, needs_hibernate: false },
];

pub fn listed(a: &Action) -> bool {
    !a.needs_hibernate || HIBERNATE.load(Ordering::Relaxed)
}

/// Asks logind (`CanHibernate`) on a thread; Hibernate is listed once it answers "yes".
pub fn probe_hibernate() {
    std::thread::spawn(|| {
        let out = std::process::Command::new("busctl")
            .args(["call", "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager", "CanHibernate"])
            .output();
        let yes = out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "s \"yes\"");
        HIBERNATE.store(yes, Ordering::Relaxed);
    });
}
