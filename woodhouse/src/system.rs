//! Session and power commands listed in search.
use rustop_common::power;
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
    Action { name: "Lock", aliases: &["lock screen"], argv: power::LOCK, confirm: None, needs_hibernate: false },
    Action { name: "Log out", aliases: &["logout", "exit sway", "sign out"], argv: power::LOG_OUT, confirm: Some("log out"), needs_hibernate: false },
    Action { name: "Suspend", aliases: &["sleep"], argv: power::SUSPEND, confirm: None, needs_hibernate: false },
    Action { name: "Hibernate", aliases: &[], argv: power::HIBERNATE, confirm: None, needs_hibernate: true },
    Action { name: "Reboot", aliases: &["restart"], argv: power::REBOOT, confirm: Some("reboot"), needs_hibernate: false },
    Action { name: "Power off", aliases: &["shutdown", "shut down", "halt"], argv: power::POWER_OFF, confirm: Some("power off"), needs_hibernate: false },
    Action { name: "Reload sway", aliases: &["reload config"], argv: &["swaymsg", "reload"], confirm: None, needs_hibernate: false },
];

pub fn listed(a: &Action) -> bool {
    !a.needs_hibernate || HIBERNATE.load(Ordering::Relaxed)
}

/// Asks logind (`CanHibernate`) on a thread; Hibernate is listed once it answers "yes".
pub fn probe_hibernate() {
    std::thread::spawn(|| HIBERNATE.store(power::can_hibernate(), Ordering::Relaxed));
}
