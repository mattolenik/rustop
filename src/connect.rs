//! How to connect to a network, and the guard that undoes a failed attempt.
//!
//! The worker runs the sequences:
//! - new secured network: `add_profile` (autoconnect off) → [`Attempt::new_profile`]
//!   → `set_psk` → `up` → [`Attempt::succeed`] → `set_autoconnect(uuid, true)`
//!   (a failure there is only a note: the profile has connected);
//! - saved network whose `up` fails with [`is_secret_failure`]: ask for a password
//!   (`AskPassword { new_profile: false }`) → `get_psk` ([`old_psk_from_output`])
//!   → [`Attempt::update`] → `set_psk` → `up` → [`Attempt::succeed`].
//!
//! A failed attempt deletes only the profile it created; a saved profile is
//! never deleted, and a failed password update restores the previous secret.

use crate::cmd::{self, NmCmd};
use crate::model::Network;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMgmt {
    Open,
    Psk,
    Sae,
    Unsupported,
}

impl KeyMgmt {
    /// The `wifi-sec.key-mgmt` value for a new profile, if one is needed.
    pub fn nm_value(self) -> Option<&'static str> {
        match self {
            KeyMgmt::Psk => Some("wpa-psk"),
            KeyMgmt::Sae => Some("sae"),
            KeyMgmt::Open | KeyMgmt::Unsupported => None,
        }
    }
}

/// Maps nmcli's SECURITY column to how a new profile authenticates.
/// WPA2/WPA3 transition networks use PSK, which works with both; anything
/// enterprise, WEP, or unknown is unsupported.
pub fn key_mgmt_for_security(sec: &str) -> KeyMgmt {
    let tokens: Vec<&str> = sec.split_whitespace().filter(|t| *t != "--").collect();
    if tokens.is_empty() {
        return KeyMgmt::Open;
    }
    let mut psk = false;
    let mut sae = false;
    for t in tokens {
        match t {
            "WPA1" | "WPA2" => psk = true,
            "WPA3" => sae = true,
            _ => return KeyMgmt::Unsupported,
        }
    }
    if psk {
        KeyMgmt::Psk
    } else if sae {
        KeyMgmt::Sae
    } else {
        KeyMgmt::Unsupported
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    Up { uuid: String },
    ConnectOpen,
    AskPassword { new_profile: bool },
    Unsupported,
}

pub fn plan(net: &Network) -> Plan {
    if let Some(p) = &net.saved {
        return Plan::Up {
            uuid: p.uuid.clone(),
        };
    }
    match key_mgmt_for_security(&net.security) {
        KeyMgmt::Open => Plan::ConnectOpen,
        KeyMgmt::Psk | KeyMgmt::Sae => Plan::AskPassword { new_profile: true },
        KeyMgmt::Unsupported => Plan::Unsupported,
    }
}

/// Whether an nmcli error means the password is wrong or missing.
pub fn is_secret_failure(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("secrets were required") || lower.contains("802-11-wireless-security.psk")
}

/// The secret printed by `cmd::get_psk`: line ending removed, `-g` escaping
/// (`\:`, `\\`) undone; `None` when no secret is stored.
pub fn old_psk_from_output(out: &str) -> Option<String> {
    let line = out.strip_suffix('\n').unwrap_or(out);
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.is_empty() {
        return None;
    }
    let mut psk = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            psk.push(c);
            continue;
        }
        match chars.next() {
            Some(e @ (':' | '\\')) => psk.push(e),
            Some(other) => {
                psk.push('\\');
                psk.push(other);
            }
            None => psk.push('\\'),
        }
    }
    Some(psk)
}

type Runner = Box<dyn FnMut(&NmCmd) -> Result<String, String>>;

enum Undo {
    DeleteProfile { uuid: String },
    RestorePsk { uuid: String, old: Option<String> },
}

/// Undoes a connect attempt when dropped without [`Attempt::succeed`].
pub struct Attempt {
    undo: Undo,
    armed: bool,
    runner: Runner,
}

impl Attempt {
    /// Guards a profile created for this attempt: deleted on failure.
    pub fn new_profile(uuid: &str) -> Self {
        Self::with(Undo::DeleteProfile {
            uuid: uuid.to_string(),
        })
    }

    /// Guards a password update of a saved profile: the previous secret is
    /// restored on failure (nothing happens if there was none).
    pub fn update(uuid: &str, old_psk: Option<String>) -> Self {
        Self::with(Undo::RestorePsk {
            uuid: uuid.to_string(),
            old: old_psk,
        })
    }

    fn with(undo: Undo) -> Self {
        Attempt {
            undo,
            armed: true,
            runner: Box::new(cmd::run),
        }
    }

    /// Replaces the command runner (tests record calls with it).
    pub fn with_runner(
        mut self,
        runner: impl FnMut(&NmCmd) -> Result<String, String> + 'static,
    ) -> Self {
        self.runner = Box::new(runner);
        self
    }

    /// The attempt worked: keep everything as it is now.
    pub fn succeed(mut self) {
        self.armed = false;
    }

    fn cleanup(&mut self) {
        let c = match &self.undo {
            Undo::DeleteProfile { uuid } => cmd::delete(uuid),
            Undo::RestorePsk {
                uuid,
                old: Some(old),
            } => match cmd::set_psk(uuid, old) {
                Ok(c) => c,
                // An unrepresentable old secret can't be written back.
                Err(_) => return,
            },
            Undo::RestorePsk { old: None, .. } => return,
        };
        // Best effort: nothing useful to do with a failure inside Drop.
        let _ = (self.runner)(&c);
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if self.armed {
            self.cleanup();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::{self, NmCmd};
    use crate::model::Network;
    use crate::nm::SavedProfile;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn key_mgmt_for_security_cases() {
        assert_eq!(key_mgmt_for_security("WPA3"), KeyMgmt::Sae);
        for s in ["WPA2 WPA3", "WPA2", "WPA1 WPA2", "WPA1"] {
            assert_eq!(key_mgmt_for_security(s), KeyMgmt::Psk, "{s}");
        }
        for s in ["", "--", "  "] {
            assert_eq!(key_mgmt_for_security(s), KeyMgmt::Open, "{s:?}");
        }
        for s in ["WEP", "WPA2 802.1X", "WPA3 802.1X", "OWE", "WPA2 WEP"] {
            assert_eq!(key_mgmt_for_security(s), KeyMgmt::Unsupported, "{s}");
        }
        assert_eq!(KeyMgmt::Psk.nm_value(), Some("wpa-psk"));
        assert_eq!(KeyMgmt::Sae.nm_value(), Some("sae"));
        assert_eq!(KeyMgmt::Open.nm_value(), None);
        assert_eq!(KeyMgmt::Unsupported.nm_value(), None);
    }

    fn net(security: &str, saved: Option<&str>) -> Network {
        Network {
            ssid: "Home".into(),
            signal: 70,
            security: security.into(),
            freq_mhz: 2412,
            chan: 1,
            current: false,
            saved: saved.map(|uuid| SavedProfile {
                name: "Home".into(),
                uuid: uuid.into(),
                timestamp: 1,
                ssid: "Home".into(),
            }),
        }
    }

    #[test]
    fn plan_cases() {
        assert_eq!(
            plan(&net("WPA2", Some("u-saved"))),
            Plan::Up {
                uuid: "u-saved".into()
            }
        );
        // Saved wins even when the security would otherwise be unsupported.
        assert_eq!(
            plan(&net("WPA2 802.1X", Some("u-ent"))),
            Plan::Up {
                uuid: "u-ent".into()
            }
        );
        assert_eq!(plan(&net("", None)), Plan::ConnectOpen);
        assert_eq!(plan(&net("--", None)), Plan::ConnectOpen);
        assert_eq!(
            plan(&net("WPA3", None)),
            Plan::AskPassword { new_profile: true }
        );
        assert_eq!(
            plan(&net("WPA2", None)),
            Plan::AskPassword { new_profile: true }
        );
        assert_eq!(plan(&net("WPA2 802.1X", None)), Plan::Unsupported);
        assert_eq!(plan(&net("WEP", None)), Plan::Unsupported);
    }

    #[test]
    fn secret_failure_detection() {
        assert!(is_secret_failure(
            "Connection activation failed: Secrets were required, but not provided"
        ));
        assert!(is_secret_failure(
            "802-11-wireless-security.psk: property is invalid"
        ));
        assert!(is_secret_failure(
            "Connection activation failed: (7) Secrets were required, but not provided"
        ));
        assert!(is_secret_failure("secrets were required, but not provided"));
        assert!(!is_secret_failure("No network with SSID 'x' found."));
        assert!(!is_secret_failure(""));
    }

    #[test]
    fn old_psk_parsing() {
        assert_eq!(
            old_psk_from_output("a\\:b\\\\c\n").as_deref(),
            Some("a:b\\c")
        );
        assert_eq!(old_psk_from_output("\n"), None);
        assert_eq!(old_psk_from_output(""), None);
        assert_eq!(
            old_psk_from_output("  spaced pw  \n").as_deref(),
            Some("  spaced pw  ")
        );
        assert_eq!(old_psk_from_output("plain\r\n").as_deref(), Some("plain"));
    }

    type Log = Rc<RefCell<Vec<NmCmd>>>;

    fn recorder(
        log: &Log,
        result: Result<String, String>,
    ) -> impl FnMut(&NmCmd) -> Result<String, String> + 'static {
        let log = log.clone();
        move |c: &NmCmd| {
            log.borrow_mut().push(c.clone());
            result.clone()
        }
    }

    #[test]
    fn attempt_guard_cleans_up_on_drop() {
        let log: Log = Rc::default();
        drop(Attempt::new_profile("u1").with_runner(recorder(&log, Ok(String::new()))));
        assert_eq!(*log.borrow(), vec![cmd::delete("u1")]);

        let log: Log = Rc::default();
        drop(
            Attempt::update("u2", Some("oldpass1".into()))
                .with_runner(recorder(&log, Ok(String::new()))),
        );
        assert_eq!(*log.borrow(), vec![cmd::set_psk("u2", "oldpass1").unwrap()]);
        assert!(log.borrow().iter().all(|c| c != &cmd::delete("u2")));

        let log: Log = Rc::default();
        drop(Attempt::update("u3", None).with_runner(recorder(&log, Ok(String::new()))));
        assert!(log.borrow().is_empty());

        let log: Log = Rc::default();
        Attempt::new_profile("u4")
            .with_runner(recorder(&log, Ok(String::new())))
            .succeed();
        Attempt::update("u5", Some("oldpass1".into()))
            .with_runner(recorder(&log, Ok(String::new())))
            .succeed();
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn attempt_update_with_unrepresentable_old_secret_does_nothing() {
        let log: Log = Rc::default();
        // "old" is too short for set_psk, so it can't be restored: no command.
        drop(
            Attempt::update("u6", Some("old".into()))
                .with_runner(recorder(&log, Ok(String::new()))),
        );
        drop(
            Attempt::update("u7", Some("bad\nline".into()))
                .with_runner(recorder(&log, Ok(String::new()))),
        );
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn attempt_cleanup_errors_are_ignored() {
        let log: Log = Rc::default();
        drop(Attempt::new_profile("u8").with_runner(recorder(&log, Err("boom".into()))));
        assert_eq!(*log.borrow(), vec![cmd::delete("u8")]);
    }
}
