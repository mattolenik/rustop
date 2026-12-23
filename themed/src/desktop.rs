//! Makes the rest of the desktop follow: the XDG desktop portal, as one of its settings
//! backends, and GNOME's own light/dark setting.

use rustop_theme::{Palette, Scheme};
use std::collections::HashMap;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::Address;
use zbus::address::transport::{Transport, UnixSocket};
use zbus::blocking::connection::{Builder, Connection};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::Value;

const NAME: &str = "org.freedesktop.impl.portal.desktop.rustop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const NAMESPACE: &str = "org.freedesktop.appearance";

/// What other programs are told about the scheme in effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    pub dark: bool,
    /// Red, green and blue, each 0.0..=1.0.
    pub accent: [f64; 3],
}

pub fn appearance(scheme: &Scheme) -> Appearance {
    let accent = Palette::from_scheme(scheme).accent;
    Appearance {
        dark: scheme.is_dark(),
        accent: [accent.r(), accent.g(), accent.b()].map(|c| f64::from(c) / 255.0),
    }
}

pub fn gsettings_args(dark: bool) -> [&'static str; 5] {
    let value = if dark { "prefer-dark" } else { "prefer-light" };
    let interface = "org.gnome.desktop.interface";
    ["gsettings", "set", interface, "color-scheme", value]
}

/// Runs a command, program first, and waits for it.
pub type Runner = Box<dyn Fn(&[&str]) -> io::Result<()> + Send>;

/// Two threads, so that a stuck bus and a stuck command hold up neither each other nor
/// whoever publishes.
pub struct Desktop {
    portal: Sender<Appearance>,
    gnome: Sender<Appearance>,
}

impl Desktop {
    /// Serves on the bus at the address `bus`, or on the session bus. Returns at once; nothing
    /// is done until the first `publish`.
    pub fn start(bus: Option<String>, run: Runner) -> Desktop {
        let (portal, published) = channel();
        std::thread::spawn(move || {
            if let Err(e) = serve(bus, &published) {
                eprintln!("themed: portal: {e}; carrying on without it");
            }
        });
        let (gnome, published) = channel();
        std::thread::spawn(move || keep_gnome_in_step(&run, &published));
        Desktop { portal, gnome }
    }

    /// Only hands `a` over, so it never waits.
    pub fn publish(&self, a: Appearance) {
        // The portal's thread is gone if there is no bus.
        let _ = self.portal.send(a);
        let _ = self.gnome.send(a);
    }
}

fn keep_gnome_in_step(run: &Runner, published: &Receiver<Appearance>) {
    let mut last = None;
    let mut logged = false;
    for Appearance { dark, .. } in published {
        if last == Some(dark) {
            continue;
        }
        let result = run(&gsettings_args(dark));
        // After a failure the setting is unknown, so the next publish tries again.
        last = result.is_ok().then_some(dark);
        if let Err(e) = result
            && !logged
        {
            eprintln!("themed: gsettings: {e}; not reported again");
            logged = true;
        }
    }
}

/// Announces what is published until the bus fails. zbus answers calls on a thread of its own.
fn serve(bus: Option<String>, published: &Receiver<Appearance>) -> zbus::Result<()> {
    // Before the name is taken: the portal must never find the name without an answer behind it.
    let Ok(first) = published.recv() else {
        return Ok(());
    };
    let current = Arc::new(Mutex::new(first));
    let address = match &bus {
        Some(address) => address.parse()?,
        None => Address::session()?,
    };
    // The builder serves the object before it asks for the name.
    let connection: Connection = Builder::async_io_unix_stream(connect(&address)?)
        .serve_at(PATH, Settings(current.clone()))?
        .allow_name_replacements(false)
        .replace_existing_names(false)
        .name(NAME)?
        .build()?;
    let emitter = SignalEmitter::new(connection.inner(), PATH)?;
    let announce = |key, value| zbus::block_on(emitter.setting_changed(NAMESPACE, key, value));
    // The portal says nothing when a backend appears, so programs that asked before must hear.
    for (key, value) in values(first) {
        announce(key, value)?;
    }
    for new in published {
        let old = std::mem::replace(&mut *lock(&current), new);
        for ((key, value), (_, before)) in values(new).into_iter().zip(values(old)) {
            if value != before {
                announce(key, value)?;
            }
        }
    }
    Ok(())
}

/// Left to itself, zbus connects on a thread of the `blocking` crate, which as of 1.7.0 then stays
/// and wakes twice a second.
fn connect(address: &Address) -> zbus::Result<UnixStream> {
    let Transport::Unix(unix) = address.transport() else {
        return Err(zbus::Error::Unsupported);
    };
    let socket = match unix.path() {
        UnixSocket::File(path) => SocketAddr::from_pathname(path)?,
        UnixSocket::Abstract(name) => SocketAddr::from_abstract_name(name.as_bytes())?,
        _ => return Err(zbus::Error::Unsupported),
    };
    Ok(UnixStream::connect_addr(&socket)?)
}

fn values(a: Appearance) -> [(&'static str, Value<'static>); 2] {
    let [r, g, b] = a.accent;
    let scheme: u32 = if a.dark { 1 } else { 2 };
    [
        ("color-scheme", scheme.into()),
        ("accent-color", (r, g, b).into()),
    ]
}

/// The portal passes patterns on as it got them: none, `""`, a name, or a start and `*`.
fn matches(patterns: &[String]) -> bool {
    patterns.is_empty()
        || patterns.iter().any(|p| match p.strip_suffix('*') {
            Some(start) => NAMESPACE.starts_with(start),
            None => p.is_empty() || p == NAMESPACE,
        })
}

fn lock(current: &Mutex<Appearance>) -> MutexGuard<'_, Appearance> {
    current.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.portal.Error")]
enum Refused {
    NotFound(String),
}

/// The lock is only ever held to copy the value: the portal, and every program that asks it,
/// waits for these answers.
struct Settings(Arc<Mutex<Appearance>>);

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    /// Anything not served must be an error, or the portal would not ask its next backend.
    fn read(&self, namespace: &str, key: &str) -> Result<Value<'static>, Refused> {
        values(*lock(&self.0))
            .into_iter()
            .find(|(k, _)| namespace == NAMESPACE && *k == key)
            .map(|(_, value)| value)
            .ok_or_else(|| Refused::NotFound("Requested setting not found".into()))
    }

    fn read_all(
        &self,
        namespaces: Vec<String>,
    ) -> HashMap<&'static str, HashMap<&'static str, Value<'static>>> {
        let mut all = HashMap::new();
        if matches(&namespaces) {
            all.insert(NAMESPACE, HashMap::from(values(*lock(&self.0))));
        }
        all
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    #[zbus(signal)]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: Value<'_>,
    ) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustop_theme::{BUILTIN, Palette, parse};

    fn builtin(id: &str) -> Scheme {
        let text = BUILTIN.iter().find(|b| b.0 == id).unwrap().1;
        parse(id, text).unwrap()
    }

    #[test]
    fn appearance_of_a_scheme() {
        let scheme = builtin("gruvbox-dark-medium");
        let accent = Palette::from_scheme(&scheme).accent;
        let channels = [accent.r(), accent.g(), accent.b()];
        let got = appearance(&scheme);
        assert!(got.dark);
        assert_eq!(got.accent, channels.map(|c| f64::from(c) / 255.0));
        assert!(!appearance(&builtin("solarized-light")).dark);
    }

    #[test]
    fn gsettings_command() {
        let args = |value| {
            let interface = "org.gnome.desktop.interface";
            ["gsettings", "set", interface, "color-scheme", value]
        };
        assert_eq!(gsettings_args(true), args("prefer-dark"));
        assert_eq!(gsettings_args(false), args("prefer-light"));
    }

    #[test]
    fn namespace_patterns() {
        let matches = |patterns: &[&str]| {
            matches(&patterns.iter().map(|p| p.to_string()).collect::<Vec<_>>())
        };
        assert!(matches(&[]));
        assert!(matches(&[""]));
        assert!(matches(&["org.freedesktop.appearance"]));
        assert!(matches(&["org.freedesktop.*"]));
        assert!(matches(&["org.gnome.desktop.interface", "*"]));
        assert!(!matches(&["org.gnome.desktop.interface"]));
        assert!(!matches(&["org.freedesktop.appearanc"]));
        assert!(!matches(&["org.gnome.*"]));
    }
}
