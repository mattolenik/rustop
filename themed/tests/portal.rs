//! The portal backend on a private bus, with the test as the portal.

mod bus;

use bus::Bus;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use themed::desktop::{Appearance, Desktop, Runner, gsettings_args};
use zbus::blocking::connection::{Builder, Connection};
use zbus::blocking::{MessageIterator, fdo::PropertiesProxy};
use zbus::zvariant::{OwnedValue, Value};

const NAME: &str = "org.freedesktop.impl.portal.desktop.rustop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.impl.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const LIMIT: Duration = Duration::from_secs(5);

const DARK: Appearance = Appearance {
    dark: true,
    accent: [0.2, 0.4, 0.6],
};
const LIGHT: Appearance = Appearance {
    dark: false,
    accent: [0.1, 0.3, 0.5],
};

type Changed = (String, String, OwnedValue);
type All = HashMap<String, HashMap<String, OwnedValue>>;

/// A runner that reports what it was asked to run and then gives `result`.
fn recorder(result: fn() -> io::Result<()>) -> (Runner, Receiver<Vec<String>>) {
    let (tx, rx) = channel();
    let run = move |args: &[&str]| {
        let _ = tx.send(args.iter().map(|a| a.to_string()).collect());
        result()
    };
    (Box::new(run), rx)
}

fn connect(bus: &Bus) -> Connection {
    let builder = Builder::address(bus.address.as_str()).unwrap();
    builder.method_timeout(LIMIT).build().unwrap()
}

/// A `Desktop` that has published `DARK`, and a client of its bus.
struct Rig {
    desktop: Desktop,
    client: Connection,
    changes: Receiver<Changed>,
    ran: Receiver<Vec<String>>,
    _bus: Bus,
}

impl Rig {
    fn new(name: &str, result: fn() -> io::Result<()>) -> Self {
        let bus = Bus::new(name);
        let client = connect(&bus);
        let rule = format!("type='signal',interface='{INTERFACE}',member='SettingChanged'");
        let signals = MessageIterator::for_match_rule(rule.as_str(), &client, None).unwrap();
        let (tx, changes) = channel();
        std::thread::spawn(move || {
            for signal in signals.map_while(Result::ok) {
                let _ = tx.send(signal.body().deserialize::<Changed>().unwrap());
            }
        });
        let (run, ran) = recorder(result);
        let desktop = Desktop::start(Some(bus.address.clone()), run, None);
        desktop.publish(DARK, None);
        let rig = Self {
            desktop,
            client,
            changes,
            ran,
            _bus: bus,
        };
        // Both are announced once the name is taken, so from here on it is serving.
        rig.expect_change("color-scheme", 1u32.into());
        rig.expect_change("accent-color", (0.2, 0.4, 0.6).into());
        rig
    }

    fn expect_change(&self, key: &str, value: Value<'static>) {
        let (namespace, changed, new) = self.changes.recv_timeout(LIMIT).expect("a signal");
        assert_eq!((namespace.as_str(), changed.as_str()), (APPEARANCE, key));
        assert_eq!(*new, value);
    }

    fn expect_run(&self, dark: bool) {
        assert_eq!(self.ran.recv_timeout(LIMIT).unwrap(), gsettings_args(dark));
    }

    fn read(&self, namespace: &str, key: &str) -> zbus::Result<OwnedValue> {
        self.client
            .call_method(Some(NAME), PATH, Some(INTERFACE), "Read", &(namespace, key))?
            .body()
            .deserialize()
    }

    fn read_all(&self, namespaces: &[&str]) -> All {
        self.client
            .call_method(Some(NAME), PATH, Some(INTERFACE), "ReadAll", &(namespaces,))
            .unwrap()
            .body()
            .deserialize()
            .unwrap()
    }
}

fn silent<T: std::fmt::Debug>(rx: &Receiver<T>) {
    let got = rx.recv_timeout(Duration::from_millis(200));
    assert_eq!(got.unwrap_err(), RecvTimeoutError::Timeout);
}

#[test]
fn read_serves_two_keys_and_refuses_the_rest() {
    let rig = Rig::new("read", || Ok(()));
    let scheme = rig.read(APPEARANCE, "color-scheme").unwrap();
    assert_eq!(*scheme, Value::from(1u32));
    let accent = rig.read(APPEARANCE, "accent-color").unwrap();
    assert_eq!(*accent, Value::from((0.2, 0.4, 0.6)));
    for (namespace, key) in [
        (APPEARANCE, "contrast"),
        ("org.gnome.desktop.interface", "font-name"),
        ("org.gnome.desktop.interface", "color-scheme"),
    ] {
        match rig.read(namespace, key) {
            Err(zbus::Error::MethodError(name, ..)) => {
                assert_eq!(name.as_str(), "org.freedesktop.portal.Error.NotFound");
            }
            other => panic!("{other:?}"),
        }
    }
    let properties = PropertiesProxy::new(&rig.client, NAME, PATH).unwrap();
    let version = properties.get(INTERFACE.try_into().unwrap(), "version");
    assert_eq!(*version.unwrap(), Value::from(2u32));
}

#[test]
fn read_all_matches_patterns() {
    let rig = Rig::new("all", || Ok(()));
    for patterns in [&[][..], &["org.freedesktop.*"]] {
        let all = rig.read_all(patterns);
        assert_eq!(all.len(), 1);
        let ours = &all[APPEARANCE];
        assert_eq!(ours.len(), 2);
        assert_eq!(*ours["color-scheme"], Value::from(1u32));
        assert_eq!(*ours["accent-color"], Value::from((0.2, 0.4, 0.6)));
    }
    assert!(rig.read_all(&["org.gnome.desktop.interface"]).is_empty());
}

#[test]
fn setting_changed_only_for_what_changed() {
    let rig = Rig::new("changed", || Ok(()));
    rig.desktop.publish(LIGHT, None);
    rig.expect_change("color-scheme", 2u32.into());
    rig.expect_change("accent-color", (0.1, 0.3, 0.5).into());
    rig.desktop.publish(LIGHT, None);
    rig.desktop.publish(
        Appearance {
            accent: DARK.accent,
            ..LIGHT
        },
        None,
    );
    rig.expect_change("accent-color", (0.2, 0.4, 0.6).into());
    silent(&rig.changes);
}

#[test]
fn runner_is_called_on_a_light_dark_change_only() {
    let rig = Rig::new("runner", || Ok(()));
    rig.expect_run(true);
    rig.desktop.publish(LIGHT, None);
    rig.expect_run(false);
    rig.desktop.publish(
        Appearance {
            accent: DARK.accent,
            ..LIGHT
        },
        None,
    );
    silent(&rig.ran);
}

#[test]
fn a_failing_runner_is_called_on_each_publish() {
    let rig = Rig::new("failing", || Err(io::Error::other("no such thing")));
    rig.expect_run(true);
    for _ in 0..3 {
        rig.desktop.publish(LIGHT, None);
        rig.expect_run(false);
    }
    silent(&rig.ran);
    let scheme = rig.read(APPEARANCE, "color-scheme").unwrap();
    assert_eq!(*scheme, Value::from(2u32));
}

#[test]
fn a_runner_that_failed_once_is_called_until_it_succeeds() {
    let rig = Rig::new("once", || {
        static FAILED: AtomicBool = AtomicBool::new(false);
        if FAILED.swap(true, Ordering::Relaxed) {
            Ok(())
        } else {
            Err(io::Error::other("not yet"))
        }
    });
    rig.expect_run(true);
    rig.desktop.publish(DARK, None);
    rig.expect_run(true);
    rig.desktop.publish(DARK, None);
    silent(&rig.ran);
}

/// A `gsettings` that hangs must not hold up the portal or whoever publishes.
#[test]
fn a_stuck_runner_holds_nothing_up() {
    let rig = Rig::new("stuck", || {
        std::thread::sleep(Duration::from_secs(60));
        Ok(())
    });
    rig.expect_run(true);
    let start = Instant::now();
    rig.desktop.publish(LIGHT, None);
    assert!(start.elapsed() < Duration::from_millis(100));
    rig.expect_change("color-scheme", 2u32.into());
    let scheme = rig.read(APPEARANCE, "color-scheme").unwrap();
    assert_eq!(*scheme, Value::from(2u32));
}

#[test]
fn a_taken_name_does_not_stop_publish() {
    let bus = Bus::new("taken");
    let owner = connect(&bus);
    // zbus lets others take this name over; themed must not.
    owner.request_name(NAME).unwrap();
    let (run, ran) = recorder(|| Ok(()));
    let desktop = Desktop::start(Some(bus.address.clone()), run, None);
    for a in [DARK, LIGHT] {
        desktop.publish(a, None);
        assert_eq!(ran.recv_timeout(LIMIT).unwrap(), gsettings_args(a.dark));
    }
    std::thread::sleep(Duration::from_millis(200));
    let dbus = zbus::blocking::fdo::DBusProxy::new(&owner).unwrap();
    let now = dbus.get_name_owner(NAME.try_into().unwrap()).unwrap();
    assert_eq!(now.as_str(), owner.unique_name().unwrap().as_str());
}

#[test]
fn no_bus_at_all() {
    let (run, ran) = recorder(|| Ok(()));
    let start = Instant::now();
    let desktop = Desktop::start(Some("unix:path=/nonexistent/bus".into()), run, None);
    assert!(start.elapsed() < Duration::from_millis(500));
    for a in [DARK, LIGHT] {
        desktop.publish(a, None);
        assert_eq!(ran.recv_timeout(LIMIT).unwrap(), gsettings_args(a.dark));
    }
}

#[test]
fn bad_arguments_get_an_error() {
    let rig = Rig::new("bad", || Ok(()));
    let refused = |reply| assert!(matches!(reply, Err(zbus::Error::MethodError(..))));
    let (to, on) = (Some(NAME), Some(INTERFACE));
    let one = &(APPEARANCE,);
    refused(rig.client.call_method(to, PATH, on, "Read", one));
    let number = &(APPEARANCE, 1u32);
    refused(rig.client.call_method(to, PATH, on, "Read", number));
    rig.read(APPEARANCE, "color-scheme").unwrap();
}
