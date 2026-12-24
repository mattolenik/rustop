//! The system menu under the bar's first button (♣): its rows, and what a click on one does.
use crate::actions::{self, Action};
use crate::model::TrayEntry;
use rustop_common::power;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The menu's address: tray addresses are D-Bus names, so it can't collide.
pub const MENU: &str = "system";

const ABOUT: i32 = 1;
const SETTINGS: i32 = 2;
const FORCE_QUIT: i32 = 3;
const SLEEP: i32 = 4;
const RESTART: i32 = 5;
const HIBERNATE: i32 = 6;
const SHUT_DOWN: i32 = 7;
const LOCK: i32 = 8;
const LOG_OUT: i32 = 9;

/// The rows in order, `None` a divider.
const ROWS: [Option<i32>; 13] = [
    Some(ABOUT), None, Some(SETTINGS), None, Some(FORCE_QUIT), None,
    Some(SLEEP), Some(RESTART), Some(HIBERNATE), Some(SHUT_DOWN), None, Some(LOCK), Some(LOG_OUT),
];

/// What a second click does, for the rows that ask for one: "Click again to …".
fn confirm(id: i32) -> Option<&'static str> {
    match id {
        RESTART => Some("restart"),
        SHUT_DOWN => Some("shut down"),
        LOG_OUT => Some("log out"),
        _ => None,
    }
}

#[derive(Default)]
pub struct Menu {
    /// The row clicked once that needs a second click.
    armed: Option<i32>,
    /// logind's last answer; `opened` asks again.
    hibernate: Arc<AtomicBool>,
}

impl Menu {
    pub fn new() -> Menu {
        let m = Menu::default();
        m.probe();
        m
    }

    /// Asks logind on a thread; the answer shows the next time the rows are built.
    fn probe(&self) {
        let flag = self.hibernate.clone();
        std::thread::spawn(move || flag.store(power::can_hibernate(), Ordering::Relaxed));
    }

    /// The menu is opening: nothing is armed, and hibernation may have changed.
    pub fn opened(&mut self) {
        self.armed = None;
        self.probe();
    }

    pub fn rows(&self, user: &str) -> Vec<TrayEntry> {
        let label = |id| match id {
            _ if self.armed == Some(id) => format!("Click again to {}", confirm(id).unwrap_or_default()),
            ABOUT => "About this computer".into(),
            SETTINGS => "System settings…".into(),
            FORCE_QUIT => "Force Quit…".into(),
            SLEEP => "Sleep".into(),
            RESTART => "Restart…".into(),
            HIBERNATE => "Hibernate".into(),
            SHUT_DOWN => "Shut Down…".into(),
            LOCK => "Lock Screen".into(),
            _ => format!("Log Out {user}…"),
        };
        let row = |id| match id {
            Some(id) => TrayEntry { id, label: label(id), enabled: id != HIBERNATE || self.hibernate.load(Ordering::Relaxed), ..Default::default() },
            None => TrayEntry { separator: true, ..Default::default() },
        };
        ROWS.map(row).into()
    }

    /// A click on row `id`: what to run, if anything yet, and whether the menu closes.
    pub fn click(&mut self, id: i32) -> (Option<Action>, bool) {
        if confirm(id).is_some() && self.armed != Some(id) {
            self.armed = Some(id);
            return (None, false);
        }
        self.armed = None;
        // The button is the bar's first thing, so its popups open at the bar's left end.
        let popup = |open: fn(f32, f32) -> Action| open(0.0, f32::INFINITY);
        let act = match id {
            ABOUT => popup(actions::about_computer),
            SETTINGS => actions::settings(None),
            FORCE_QUIT => popup(|center, right| actions::activity("cpu", center, right)),
            SLEEP => actions::exec(power::SUSPEND),
            RESTART => actions::exec(power::REBOOT),
            HIBERNATE => actions::exec(power::HIBERNATE),
            SHUT_DOWN => actions::exec(power::POWER_OFF),
            LOCK => actions::exec(power::LOCK),
            LOG_OUT => actions::exec(power::LOG_OUT),
            _ => return (None, true),
        };
        (Some(act), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(m: &Menu) -> Vec<String> {
        m.rows("matt").into_iter().map(|r| if r.separator { "-".into() } else { r.label }).collect()
    }

    #[test]
    fn rows_in_matts_order() {
        let m = Menu::default();
        assert_eq!(labels(&m), [
            "About this computer", "-", "System settings…", "-", "Force Quit…", "-",
            "Sleep", "Restart…", "Hibernate", "Shut Down…", "-", "Lock Screen", "Log Out matt…",
        ]);
        // Hibernate is greyed out until logind says it works.
        let enabled = |m: &Menu, label: &str| m.rows("matt").into_iter().find(|r| r.label == label).unwrap().enabled;
        assert!(!enabled(&m, "Hibernate") && enabled(&m, "Sleep") && enabled(&m, "Shut Down…"));
        m.hibernate.store(true, Ordering::Relaxed);
        assert!(enabled(&m, "Hibernate"));
    }

    #[test]
    fn rows_with_an_ellipsis_for_a_command_need_a_second_click() {
        let mut m = Menu::default();
        for (id, argv, again) in [(RESTART, power::REBOOT, "Click again to restart"), (SHUT_DOWN, power::POWER_OFF, "Click again to shut down"), (LOG_OUT, power::LOG_OUT, "Click again to log out")] {
            assert_eq!(m.click(id), (None, false));
            assert!(labels(&m).contains(&again.to_string()), "{:?}", labels(&m));
            assert_eq!(m.click(id), (Some(actions::exec(argv)), true));
            assert!(!labels(&m).contains(&again.to_string()));
        }
        // Another row, or opening the menu again, disarms.
        m.click(RESTART);
        assert_eq!(m.click(SHUT_DOWN), (None, false));
        assert_eq!(m.click(RESTART), (None, false));
        m.opened();
        assert_eq!(m.click(RESTART), (None, false));
    }

    #[test]
    fn the_other_rows_act_at_once() {
        let mut m = Menu::default();
        assert_eq!(m.click(SLEEP), (Some(actions::exec(power::SUSPEND)), true));
        assert_eq!(m.click(LOCK), (Some(actions::exec(power::LOCK)), true));
        assert_eq!(m.click(HIBERNATE), (Some(actions::exec(power::HIBERNATE)), true));
        assert_eq!(m.click(SETTINGS), (Some(actions::settings(None)), true));
        assert!(matches!(m.click(ABOUT), (Some(Action::Popup { app_id, .. }), true) if app_id == "me.olenik.about-computer"));
        assert!(matches!(m.click(FORCE_QUIT), (Some(Action::Popup { app_id, .. }), true) if app_id == "me.olenik.activity-monitor"));
        assert_eq!(m.click(99), (None, true));
    }
}
