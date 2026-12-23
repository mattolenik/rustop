//! Makes the rest of the desktop follow: the XDG desktop portal, as one of its settings
//! backends, GNOME's own light/dark setting, and the colours of other toolkits' apps.

use crate::export::{Export, update};
use rustop_theme::{Palette, Scheme};
use std::collections::{HashMap, HashSet};
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use zbus::Address;
use zbus::address::transport::{Transport, UnixSocket};
use zbus::blocking::connection::{Builder, Connection};
use zbus::fdo::RequestNameFlags;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::Value;

const NAME: &str = "org.freedesktop.impl.portal.desktop.rustop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const NAMESPACE: &str = "org.freedesktop.appearance";
/// Where GTK 3 on Wayland looks for the modules to load.
const GTK_NAME: &str = "org.gtk.Settings";
const GTK_PATH: &str = "/org/gtk/Settings";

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

/// What the bus thread is told.
enum Message {
    Appearance(Appearance),
    /// Whether GTK 3 apps are to load KDE's module that reloads their colours.
    OfferModule(bool),
}

/// What the export thread is told.
enum AppsMessage {
    Follow(Option<Palette>),
    /// The sway that listened on this socket closed its connection.
    SessionEnded(PathBuf),
}

/// A thread each, so that a stuck bus and stuck commands hold up neither each other nor
/// whoever publishes.
pub struct Desktop {
    bus: Sender<Message>,
    gnome: Sender<Appearance>,
    /// The only strong one, so that a thread waiting for sway's end does not keep the export thread.
    apps: Arc<Sender<AppsMessage>>,
}

impl Desktop {
    /// Serves on the bus at the address `bus`, or on the session bus. Returns at once; until the
    /// first `publish` only a `high-contrast` flip left by an earlier run is undone.
    pub fn start(bus: Option<String>, run: Runner, export: Option<Arc<Export>>) -> Desktop {
        let address = bus;
        let (bus, messages) = channel();
        std::thread::spawn(move || {
            if let Err(e) = serve(address, &messages) {
                eprintln!("themed: portal: {e}; carrying on without it");
            }
        });
        let (gnome, published) = channel();
        std::thread::spawn(move || keep_gnome_in_step(&run, &published));
        let (apps, messages) = channel();
        let apps = Arc::new(apps);
        if let Some(export) = export {
            let (bus, own) = (bus.clone(), Arc::downgrade(&apps));
            std::thread::spawn(move || keep_apps_in_step(&export, &messages, &own, &bus));
        }
        Desktop { bus, gnome, apps }
    }

    /// Only hands its arguments over, so it never waits. `follow` is what other toolkits' apps
    /// are to show; with `None` they get back what they had before.
    pub fn publish(&self, a: Appearance, follow: Option<Palette>) {
        // The bus thread is gone if there is no bus.
        let _ = self.bus.send(Message::Appearance(a));
        let _ = self.gnome.send(a);
        // Nor is there a thread for this without an `Export`.
        let _ = self.apps.send(AppsMessage::Follow(follow));
    }
}

/// `own` sends into `messages`.
fn keep_apps_in_step(
    export: &Arc<Export>,
    messages: &Receiver<AppsMessage>,
    own: &Weak<Sender<AppsMessage>>,
    bus: &Sender<Message>,
) {
    let (paths, tools) = (&export.paths, &*export.tools);
    update::repair(paths, tools);
    let mut logged = HashSet::new();
    let mut watched = HashSet::new();
    let mut follow = None;
    while let Ok(first) = messages.recv() {
        let mut published = false;
        // An update takes most of a second, so only the newest is worth one.
        for message in std::iter::once(first).chain(messages.try_iter()) {
            match message {
                AppsMessage::Follow(newer) => {
                    follow = newer;
                    published = true;
                }
                AppsMessage::SessionEnded(socket) => {
                    watched.remove(&socket);
                }
            }
        }
        let Some(palette) = follow else {
            if published {
                update::restore(paths, tools);
                let _ = bus.send(Message::OfferModule(false));
            }
            continue;
        };
        // Before the files are written: the module does not look at them when it is loaded, only
        // when they change after that.
        // shortcut: apps get only the time the Qt step takes to load it, so without
        // `plasma-apply-colorscheme` they miss this update; wait here if that matters.
        let offer = || {
            let _ = bus.send(Message::OfferModule(update::reload_module(paths)));
        };
        let Some((session, notes)) = update::update(paths, tools, &palette, offer) else {
            let _ = bus.send(Message::OfferModule(false));
            continue;
        };
        for note in notes {
            if !logged.contains(&note) {
                eprintln!("themed: apps: {note}");
                logged.insert(note);
            }
        }
        // Not after a mere `SessionEnded`: a socket that closes at once would go round for ever.
        if published
            && let Some(socket) = session.socket
            && watched.insert(socket.clone())
        {
            let (export, own) = (export.clone(), own.clone());
            std::thread::spawn(move || {
                export.tools.wait_closed(&socket);
                if let Some(own) = own.upgrade() {
                    let _ = own.send(AppsMessage::SessionEnded(socket));
                }
            });
        }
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
fn serve(bus: Option<String>, messages: &Receiver<Message>) -> zbus::Result<()> {
    let mut offered = false;
    // Before the name is taken: the portal must never find the name without an answer behind it.
    let first = loop {
        match messages.recv() {
            Ok(Message::Appearance(a)) => break a,
            Ok(Message::OfferModule(offer)) => offered = offer,
            Err(_) => return Ok(()),
        }
    };
    let current = Arc::new(Mutex::new(first));
    let address = match &bus {
        Some(address) => address.parse()?,
        None => Address::session()?,
    };
    // The builder serves the objects before it asks for the name.
    let connection: Connection = Builder::async_io_unix_stream(connect(&address)?)
        .serve_at(PATH, Settings(current.clone()))?
        .serve_at(GTK_PATH, GtkSettings)?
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
    let mut logged = false;
    let mut offer_module = |offer| {
        // zbus knows whether it has the name, and asks the bus only for a change.
        let result = if offer {
            let flags = RequestNameFlags::DoNotQueue.into();
            connection
                .request_name_with_flags(GTK_NAME, flags)
                .map(drop)
        } else {
            connection.release_name(GTK_NAME).map(drop)
        };
        // Not an error for the portal: `kded6` may have the name, and the next offer tries again.
        if let Err(e) = result
            && !logged
        {
            eprintln!("themed: {GTK_NAME}: {e}; not reported again");
            logged = true;
        }
    };
    offer_module(offered);
    for message in messages {
        let new = match message {
            Message::Appearance(new) => new,
            Message::OfferModule(offer) => {
                offer_module(offer);
                continue;
            }
        };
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

struct GtkSettings;

#[zbus::interface(name = "org.gtk.Settings")]
impl GtkSettings {
    #[zbus(property(emits_changed_signal = "const"))]
    fn modules(&self) -> &'static str {
        "colorreload-gtk-module"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::fake::{Fake, put};
    use crate::export::{adw, breeze};
    use rustop_theme::{BUILTIN, Palette, parse};
    use std::fs;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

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

    const DARK: Appearance = Appearance {
        dark: true,
        accent: [0.0; 3],
    };

    fn palette(id: &str) -> Palette {
        Palette::from_scheme(&builtin(id))
    }

    fn eventually(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A `Desktop` without a bus whose export runs on pretend tools.
    struct Rig {
        fake: Arc<Fake>,
        export: Arc<Export>,
        desktop: Desktop,
    }

    impl Rig {
        fn new(fake: Fake) -> Rig {
            let fake = Arc::new(fake);
            let export = Arc::new(Export {
                paths: fake.paths(),
                tools: Box::new(fake.clone()),
            });
            let bus = Some("unix:path=/nonexistent".into());
            let desktop = Desktop::start(bus, Box::new(|_| Ok(())), Some(export.clone()));
            Rig {
                fake,
                export,
                desktop,
            }
        }

        fn publish(&self, follow: Option<Palette>) {
            self.desktop.publish(DARK, follow);
        }

        /// Waits until everything published is done, by the thread's end.
        fn finish(self) -> Arc<Fake> {
            drop(self.desktop);
            eventually("the export thread ends", || {
                Arc::strong_count(&self.export) == 1
            });
            self.fake
        }
    }

    fn config(fake: &Fake, file: &str) -> String {
        fs::read_to_string(fake.paths().config.join(file)).unwrap_or_default()
    }

    fn assert_originals(fake: &Fake) {
        for (key, value) in [
            ("gtk-theme", "Materia"),
            ("icon-theme", "breeze"),
            ("font-name", "Noto Sans  10"),
            ("high-contrast", "false"),
        ] {
            assert_eq!(fake.setting(key), value, "{key}");
        }
        assert!(config(fake, "kdeglobals").contains("ColorScheme=BreezeDark\n"));
        let left = fs::read_dir(fake.paths().state).unwrap().count();
        assert_eq!(left, 0, "files in the state folder");
    }

    #[test]
    fn export_follows_each_publish() {
        let rig = Rig::new(Fake::new("follows"));
        let [first, second] = ["twilight", "solarized-light"].map(palette);
        rig.publish(Some(first));
        eventually("the first scheme's colours", || {
            config(&rig.fake, "gtk-4.0/rustop.css") == adw::css(&first)
        });
        rig.publish(Some(second));
        let fake = rig.finish();
        assert_eq!(config(&fake, "gtk-3.0/colors.css"), breeze::css(&second));
        assert_eq!(config(&fake, "gtk-4.0/colors.css"), breeze::css(&second));
        assert_eq!(config(&fake, "gtk-4.0/rustop.css"), adw::css(&second));
        assert!(config(&fake, "kdeglobals").contains("ColorScheme=RustopB\n"));
    }

    #[test]
    fn off_restores_once_and_then_is_idle() {
        let rig = Rig::new(Fake::new("off"));
        rig.publish(Some(palette("twilight")));
        eventually("on", || rig.fake.setting("gtk-theme") == "Breeze");
        rig.publish(None);
        eventually("restored", || {
            fs::read_dir(rig.fake.paths().state).unwrap().count() == 0
        });
        assert_originals(&rig.fake);
        rig.fake.take_log();
        rig.publish(None);
        rig.publish(None);
        assert_eq!(rig.finish().take_log(), [""; 0]);
    }

    #[test]
    fn never_on_runs_nothing() {
        let fake = Fake::new("never");
        fs::remove_dir_all(fake.paths().config).unwrap();
        let rig = Rig::new(fake);
        for _ in 0..3 {
            rig.publish(None);
        }
        let fake = rig.finish();
        assert_eq!(fake.take_log(), [""; 0]);
        let p = fake.paths();
        for folder in [p.config, p.data, p.state] {
            assert!(!folder.exists(), "{}", folder.display());
        }
    }

    #[test]
    fn a_left_over_flip_is_repaired_before_the_first_update() {
        let fake = Fake::new("left-over");
        fake.set("high-contrast", "true");
        let marker = fake.paths().state.join("apps-flip");
        put(&marker, "false");
        let rig = Rig::new(fake);
        // Nothing is published yet.
        eventually("repaired", || !marker.exists());
        let flip_back = "gsettings set org.gnome.desktop.a11y.interface high-contrast false";
        assert_eq!(rig.fake.take_log(), [flip_back]);
        rig.publish(Some(palette("twilight")));
        let fake = rig.finish();
        assert_eq!(fake.setting("gtk-theme"), "Breeze");
        assert_eq!(fake.setting("high-contrast"), "false");
    }

    fn with_socket(name: &str) -> Fake {
        let mut fake = Fake::new(name);
        fake.environment = "XDG_CURRENT_DESKTOP=sway\nSWAYSOCK=/x\n".into();
        fake
    }

    fn checks(fake: &Fake) -> usize {
        let commands = fake.limits.lock().unwrap();
        commands
            .iter()
            .filter(|(c, _)| c.starts_with("systemctl"))
            .count()
    }

    #[test]
    fn the_end_of_the_sway_session_is_noticed() {
        let rig = Rig::new(with_socket("ends"));
        let fake = &rig.fake;
        let first = palette("twilight");
        rig.publish(Some(first));
        eventually("a wait for the end", || {
            fake.waits.lock().unwrap().len() == 1
        });
        assert_eq!(*fake.waits.lock().unwrap(), [std::path::Path::new("/x")]);
        assert_eq!(config(fake, "gtk-4.0/rustop.css"), adw::css(&first));
        assert_eq!(checks(fake), 1);
        fake.take_log();

        fake.live.store(false, Ordering::SeqCst);
        eventually("another check", || checks(fake) == 2);
        rig.publish(Some(palette("solarized-light")));
        let fake = rig.finish();
        let check = "systemctl --user show-environment";
        assert_eq!(fake.take_log(), [check, check]);
        assert_eq!(config(&fake, "gtk-4.0/rustop.css"), adw::css(&first));
        assert_eq!(fake.waits.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_socket_that_closes_at_once_does_not_spin() {
        let fake = with_socket("spin");
        fake.open.store(false, Ordering::SeqCst);
        let rig = Rig::new(fake);
        rig.publish(Some(palette("twilight")));
        eventually("another check", || checks(&rig.fake) == 2);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(checks(&rig.fake), 2);
        assert_eq!(rig.fake.waits.lock().unwrap().len(), 1);
        // The next published value may wait again.
        rig.publish(Some(palette("twilight")));
        eventually("a second wait", || {
            rig.fake.waits.lock().unwrap().len() == 2
        });
        rig.finish();
    }

    #[test]
    fn one_wait_per_socket_which_does_not_keep_the_threads() {
        let rig = Rig::new(with_socket("one-wait"));
        for (n, id) in ["twilight", "solarized-light"].into_iter().enumerate() {
            rig.publish(Some(palette(id)));
            eventually("an update", || checks(&rig.fake) == n + 1);
        }
        eventually("a wait", || !rig.fake.waits.lock().unwrap().is_empty());
        let Rig {
            fake,
            export,
            desktop,
        } = rig;
        drop(desktop);
        // The blocked wait still has its share.
        eventually("the export thread ends", || Arc::strong_count(&export) == 2);
        assert_eq!(fake.waits.lock().unwrap().len(), 1);
        fake.live.store(false, Ordering::SeqCst);
        eventually("the wait ends", || Arc::strong_count(&export) == 1);
    }

    #[test]
    fn rapid_changes_then_off() {
        let gate = Arc::new(Mutex::new(()));
        let closed = gate.lock().unwrap();
        let (waiting, arrived) = channel();
        let mut fake = Fake::new("rapid");
        let hook_gate = gate.clone();
        fake.hook = Some(Box::new(move |_, line| {
            if line.starts_with("sleep") {
                let _ = waiting.send(());
                drop(hook_gate.lock());
            }
        }));
        let rig = Rig::new(fake);
        rig.publish(Some(palette("twilight")));
        arrived.recv_timeout(Duration::from_secs(5)).unwrap();
        for id in [
            "solarized-light",
            "solarized-dark",
            "atelier-cave",
            "gruvbox-light-medium",
        ] {
            rig.publish(Some(palette(id)));
        }
        rig.publish(None);
        drop(closed);

        let fake = rig.finish();
        let log = fake.take_log();
        let at = |start: &str| -> Vec<usize> {
            let found = log.iter().enumerate().filter(|(_, l)| l.starts_with(start));
            found.map(|(i, _)| i).collect()
        };
        assert_eq!(at("plasma-apply-colorscheme Rustop").len(), 1, "{log:#?}");
        let theme = "gsettings set org.gnome.desktop.interface gtk-theme";
        let (on, off) = (at(&format!("{theme} Breeze")), at(&format!("{theme} Mat")));
        assert!(on.len() == 1 && off.len() == 1 && on < off, "{log:#?}");
        // One for the update and one for the restore, each uninterrupted.
        let contrast = "gsettings set org.gnome.desktop.a11y.interface high-contrast";
        let flips = at(&format!("{contrast} true"));
        assert_eq!(flips.len(), 2, "{log:#?}");
        for flip in flips {
            let back = ["sleep 300".to_owned(), format!("{contrast} false")];
            assert_eq!(log[flip + 1..flip + 3], back, "{log:#?}");
        }
        assert_originals(&fake);
    }
}
