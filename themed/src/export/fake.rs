//! Pretend desktop tools over a scratch folder, for the tests of anything that takes [`Tools`].

use super::files::Paths;
use super::update::Tools;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

type Hook = Box<dyn Fn(&Paths, &str) + Send + Sync>;

/// A sway session on Materia with `breeze` icons and KDE's `BreezeDark`, everything installed.
pub struct Fake {
    pub dir: PathBuf,
    /// What `systemctl --user show-environment` prints.
    pub environment: String,
    /// Programs that are not installed.
    pub missing: Vec<&'static str>,
    /// Commands that start with one of these fail.
    pub failing: Mutex<Vec<&'static str>>,
    /// The same, but each entry fails one command and is then used up.
    pub failing_once: Mutex<Vec<&'static str>>,
    /// Called with every logged line before it takes effect.
    pub hook: Option<Hook>,
    /// Every command with the limit it was given.
    pub limits: Mutex<Vec<(String, Duration)>>,
    /// Whether a connection to sway's socket is accepted.
    pub live: AtomicBool,
    /// Whether an accepted connection stays open.
    pub open: AtomicBool,
    /// Every socket that `wait_closed` was called for.
    pub waits: Mutex<Vec<PathBuf>>,
    settings: Mutex<HashMap<String, String>>,
    log: Mutex<Vec<String>>,
}

impl Fake {
    pub fn new(name: &str) -> Fake {
        let dir = std::env::temp_dir().join(format!("tu-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let fake = Fake {
            dir,
            environment: "HOME=/h\nXDG_CURRENT_DESKTOP=sway\nLANG=C\n".into(),
            missing: Vec::new(),
            failing: Mutex::default(),
            failing_once: Mutex::default(),
            hook: None,
            limits: Mutex::default(),
            live: true.into(),
            open: true.into(),
            waits: Mutex::default(),
            settings: Mutex::default(),
            log: Mutex::default(),
        };
        for (key, value) in [
            ("gtk-theme", "Materia"),
            ("icon-theme", "breeze"),
            ("font-name", "Noto Sans  10"),
            ("high-contrast", "false"),
        ] {
            fake.set(key, value);
        }
        let p = fake.paths();
        for folder in ["themes/Breeze", "themes/Materia"] {
            fs::create_dir_all(p.root.join("usr/share").join(folder)).unwrap();
        }
        put(
            &p.root.join("usr/share/color-schemes/BreezeDark.colors"),
            "",
        );
        put(
            &p.config.join("kdeglobals"),
            "[KDE]\nx=1\n\n[General]\nColorScheme=BreezeDark\nfont=f\n",
        );
        fake
    }

    pub fn paths(&self) -> Paths {
        Paths {
            config: self.dir.join("config"),
            data: self.dir.join("data"),
            state: self.dir.join("state"),
            root: self.dir.join("root"),
        }
    }

    pub fn set(&self, key: &str, value: &str) {
        lock(&self.settings).insert(key.into(), value.into());
    }

    pub fn setting(&self, key: &str) -> String {
        lock(&self.settings)[key].clone()
    }

    /// Every command and `sleep N` (milliseconds) since the last call, in order.
    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.log))
    }

    /// As `take_log`, without the commands that only read.
    pub fn take_actions(&self) -> Vec<String> {
        let mut log = self.take_log();
        log.retain(|l| !l.starts_with("gsettings get") && !l.starts_with("sha1sum"));
        log
    }

    fn record(&self, line: &str) {
        lock(&self.log).push(line.into());
        if let Some(hook) = &self.hook {
            hook(&self.paths(), line);
        }
    }

    /// As the real tool: `[General] ColorScheme=ID` in `kdeglobals`, the rest kept.
    fn apply(&self, id: &str) -> io::Result<String> {
        let p = self.paths();
        let file = format!("color-schemes/{id}.colors");
        if !p.data.join(&file).exists() && !p.root.join("usr/share").join(&file).exists() {
            return Err(io::Error::other("no such scheme"));
        }
        let globals = p.config.join("kdeglobals");
        let old = fs::read_to_string(&globals).unwrap_or_default();
        let mut lines: Vec<&str> = old
            .lines()
            .filter(|l| !l.starts_with("ColorScheme="))
            .collect();
        let general = lines.iter().position(|l| *l == "[General]");
        let general = general.unwrap_or_else(|| {
            lines.push("[General]");
            lines.len() - 1
        });
        let entry = format!("ColorScheme={id}");
        lines.insert(general + 1, &entry);
        put(&globals, &(lines.join("\n") + "\n"));
        Ok(String::new())
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Tools for Fake {
    fn run(&self, args: &[&str], limit: Duration) -> io::Result<String> {
        let line = args.join(" ");
        lock(&self.limits).push((line.clone(), limit));
        self.record(&line);
        if !self.has(args[0]) {
            return Err(io::ErrorKind::NotFound.into());
        }
        if lock(&self.failing).iter().any(|f| line.starts_with(f)) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut once = lock(&self.failing_once);
        if let Some(at) = once.iter().position(|f| line.starts_with(f)) {
            once.remove(at);
            return Err(io::ErrorKind::TimedOut.into());
        }
        drop(once);
        let schema = |key: &str| match key {
            "high-contrast" => "org.gnome.desktop.a11y.interface",
            _ => "org.gnome.desktop.interface",
        };
        match args {
            ["systemctl", "--user", "show-environment"] => Ok(self.environment.clone()),
            ["gsettings", "get", s, key] if *s == schema(key) => {
                Ok(match self.setting(key).as_str() {
                    b @ ("true" | "false") => format!("{b}\n"),
                    text => format!("'{}'\n", text.replace('\'', "\\'")),
                })
            }
            ["gsettings", "set", s, key, value] if *s == schema(key) => {
                self.set(key, value);
                Ok(String::new())
            }
            ["plasma-apply-colorscheme", id] => self.apply(id),
            // The "hash" of a file is its text.
            ["sha1sum", file] => Ok(format!("{}  {file}\n", fs::read_to_string(file)?)),
            _ => panic!("unexpected command: {line}"),
        }
    }

    fn sleep(&self, d: Duration) {
        self.record(&format!("sleep {}", d.as_millis()));
    }

    fn has(&self, program: &str) -> bool {
        !self.missing.contains(&program)
    }

    fn connects(&self, _: &Path) -> bool {
        self.live.load(Ordering::SeqCst)
    }

    fn wait_closed(&self, socket: &Path) {
        lock(&self.waits).push(socket.to_owned());
        while self.live.load(Ordering::SeqCst) && self.open.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// So that a test can watch the tools it gave away.
impl Tools for Arc<Fake> {
    fn run(&self, args: &[&str], limit: Duration) -> io::Result<String> {
        (**self).run(args, limit)
    }

    fn sleep(&self, d: Duration) {
        (**self).sleep(d);
    }

    fn has(&self, program: &str) -> bool {
        (**self).has(program)
    }

    fn connects(&self, socket: &Path) -> bool {
        (**self).connects(socket)
    }

    fn wait_closed(&self, socket: &Path) {
        (**self).wait_closed(socket);
    }
}

pub fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A failed assertion in a hook must not hide behind a poisoned lock.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
