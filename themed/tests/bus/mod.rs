use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use themed::export::Export;
use themed::export::files::Paths;
use themed::export::update::Tools;

/// A private D-Bus bus, stopped when dropped.
pub struct Bus {
    pub address: String,
    child: Child,
    dir: PathBuf,
}

impl Bus {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tb-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../blueferry-panel/scripts/test-bus.conf"
        );
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={config}"))
            .args(["--nofork", "--print-address"])
            .env_clear()
            .env("XDG_RUNTIME_DIR", &dir)
            .stdout(Stdio::piped())
            .spawn()
            .expect("these tests need `dbus-daemon` on PATH");
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            address,
            child,
            dir,
        }
    }

    /// A file in the configuration folder of [`pretend_export`].
    #[allow(dead_code)] // Not every test program that has a `Bus` uses this.
    pub fn config(&self, file: &str) -> PathBuf {
        self.dir.join("config").join(file)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // Not `Child::kill`, after which the bus would leave its socket behind.
        // SAFETY: the child has not been waited for, so the pid is still its own.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The session of an export from [`pretend_export`], for the test to change.
#[allow(dead_code)] // Not every test program that has a `Bus` has these.
pub struct Session {
    /// The value of `XDG_CURRENT_DESKTOP`.
    pub desktop: Mutex<&'static str>,
    /// Whether sway's socket accepts connections and keeps them open.
    pub live: AtomicBool,
    /// How often the session was asked for, which every update does once, first.
    pub checks: AtomicUsize,
    /// How often an update or a restore waited.
    pub sleeps: AtomicUsize,
    /// The value of `high-contrast`.
    pub high_contrast: AtomicBool,
}

/// Pretend desktop tools for an [`Export`] that works in a scratch folder.
#[allow(dead_code)] // As above.
struct Pretend {
    session: Arc<Session>,
    kdeglobals: PathBuf,
    settings: Mutex<HashMap<String, String>>,
}

/// An export in the folder of `bus`, and its session.
#[allow(dead_code)] // As above.
pub fn pretend_export(
    bus: &Bus,
    desktop: &'static str,
    module: bool,
) -> (Arc<Export>, Arc<Session>) {
    let [config, data, state, root] = ["config", "data", "state", "root"].map(|f| bus.dir.join(f));
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(root.join("usr/share/themes/Breeze/gtk-3.0")).unwrap();
    if module {
        let modules = root.join("usr/lib/gtk-3.0/modules");
        fs::create_dir_all(&modules).unwrap();
        fs::write(modules.join("libcolorreload-gtk-module.so"), "").unwrap();
    }
    let session = Arc::new(Session {
        desktop: Mutex::new(desktop),
        live: true.into(),
        checks: 0.into(),
        sleeps: 0.into(),
        high_contrast: false.into(),
    });
    let settings = [
        ("gtk-theme", "Materia"),
        ("icon-theme", "breeze"),
        ("font-name", "Noto Sans 10"),
    ];
    let tools = Pretend {
        session: session.clone(),
        kdeglobals: config.join("kdeglobals"),
        settings: Mutex::new(settings.map(|(k, v)| (k.into(), v.into())).into()),
    };
    let paths = Paths {
        config,
        data,
        state,
        root,
    };
    let tools = Box::new(tools);
    (Arc::new(Export { paths, tools }), session)
}

impl Tools for Pretend {
    fn run(&self, args: &[&str], _: Duration) -> io::Result<String> {
        let mut settings = self.settings.lock().unwrap();
        match args {
            ["systemctl", "--user", "show-environment"] => {
                self.session.checks.fetch_add(1, Ordering::SeqCst);
                let desktop = self.session.desktop.lock().unwrap();
                Ok(format!(
                    "XDG_CURRENT_DESKTOP={desktop}\nSWAYSOCK=/pretend\n"
                ))
            }
            ["gsettings", "get", _, "high-contrast"] => {
                let on = self.session.high_contrast.load(Ordering::SeqCst);
                Ok(format!("{on}\n"))
            }
            ["gsettings", "get", _, key] => Ok(format!("'{}'\n", settings[*key])),
            ["gsettings", "set", _, key, value] => {
                settings.insert(key.to_string(), value.to_string());
                Ok(String::new())
            }
            ["plasma-apply-colorscheme", id] => {
                let text = format!("[General]\nColorScheme={id}\n");
                fs::write(&self.kdeglobals, text).map(|()| String::new())
            }
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn sleep(&self, _: Duration) {
        self.session.sleeps.fetch_add(1, Ordering::SeqCst);
    }

    fn has(&self, _: &str) -> bool {
        true
    }

    fn connects(&self, _: &Path) -> bool {
        self.session.live.load(Ordering::SeqCst)
    }

    fn wait_closed(&self, _: &Path) {
        while self.session.live.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
