//! `--progressbar`: a detached copy of this program shows the bar, and scripts drive it over D-Bus.

use crate::app::{self, Feeder};
use crate::process::{complain, print};
use crate::request::{Button, Dialog, How, Kind, Text, Update};
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use zbus::blocking::connection::{Builder, Connection};
use zbus::blocking::fdo::DBusProxy;
use zbus::object_server::ResponseDispatchNotifier;

const PATH: &str = "/ProgressDialog";
/// How long the copy has to take its name.
const STARTING: Duration = Duration::from_secs(5);
/// How long scripts can still ask `wasCancelled` after Cancel. The original is gone at once.
const CANCELLED: Duration = Duration::from_secs(2);
/// How the dialog ends when the bus refuses the service; no button of it means this.
const NOT_SERVED: How = How::No;

fn bus_name(pid: u32) -> String {
    format!("org.kde.kdialog-{pid}")
}

/// Starts the copy and prints where it is served.
pub fn start(text: &str, title: &str, total: i32) -> i32 {
    match launch(text, title, total) {
        Ok(pid) => {
            print(format!("{} {PATH}\n", bus_name(pid)).as_bytes());
            0
        }
        Err(e) => {
            complain(&format!("kdialog: {e}\n"));
            1
        }
    }
}

fn launch(text: &str, title: &str, total: i32) -> Result<u32, String> {
    let no_bus = |e: &dyn std::fmt::Display| format!("no session bus: {e}");
    let connection = Connection::session().map_err(|e| no_bus(&e))?;
    let bus = DBusProxy::new(&connection).map_err(|e| no_bus(&e))?;
    let mut child = std::env::current_exe()
        .and_then(|exe| {
            let mut command = Command::new(exe);
            command.args(["kdialog-progress", title, &total.to_string(), text]);
            // Its own streams: `$(kdialog --progressbar …)` waits until nobody has the pipe.
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).current_dir("/").spawn()
        })
        .map_err(|e| format!("cannot start the progress dialog: {e}"))?;
    let name = zbus::names::OwnedBusName::try_from(bus_name(child.id())).map_err(|e| e.to_string())?;
    started(&mut child, STARTING, || bus.name_has_owner(name.as_ref()).map_err(|e| no_bus(&e)))?;
    Ok(child.id())
}

/// Waits until the copy is `served`. One that is not in time is killed: nobody would know of it.
fn started(child: &mut Child, limit: Duration, mut served: impl FnMut() -> Result<bool, String>) -> Result<(), String> {
    let deadline = Instant::now() + limit;
    let failed = loop {
        match served() {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => break e,
        }
        match child.try_wait() {
            Ok(Some(status)) => return Err(format!("the progress dialog ended before it could be reached ({status})")),
            Ok(None) => {}
            Err(e) => break e.to_string(),
        }
        if Instant::now() >= deadline {
            break "the progress dialog did not start in time".into();
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(failed)
}

/// The copy: `<title> <total> <text>`.
pub fn helper(args: &[OsString]) -> i32 {
    let [title, total, text] = args else { return 2 };
    let Some(total) = total.to_str().and_then(|total| total.parse().ok()) else { return 2 };
    let dialog = dialog(&title.to_string_lossy(), total, &text.to_string_lossy());
    let cancelled = Arc::new(AtomicBool::new(false));
    let (closed, close) = channel();
    let was_cancelled = cancelled.clone();
    let feed = move |feeder: Feeder| {
        let service = Service { state: State::new(total), auto_close: false, cancelled: was_cancelled, closed, feeder: feeder.clone() };
        match serve(service) {
            // It answers for as long as it exists; the process ends without this thread.
            Ok(_connection) => loop {
                std::thread::park();
            },
            Err(_) => feeder.send(Update::Close(NOT_SERVED)),
        }
    };
    match app::run(dialog, app::Hooks { feed: Some(Box::new(feed)), changed: None }) {
        Ok(answer) if answer.how == NOT_SERVED => 1,
        Ok(answer) => {
            if answer.how == How::Cancel {
                cancelled.store(true, Ordering::SeqCst);
                let _ = close.recv_timeout(CANCELLED);
            }
            0
        }
        Err(_) => 1,
    }
}

fn dialog(title: &str, total: i32, text: &str) -> Dialog {
    let text = Text { s: text.into(), ..Default::default() };
    Dialog {
        title: title.into(),
        buttons: cancel_button(),
        kind: Kind::Progress { text, percent: 0.0, pulsate: pulses(total), auto_close: false, time_remaining: false },
        ..Default::default()
    }
}

/// Whether the bar only shows that something goes on, as Qt's does without a maximum.
fn pulses(maximum: i32) -> bool {
    maximum <= 0
}

fn cancel_button() -> Vec<Button> {
    vec![Button { label: "Cancel".into(), how: How::Cancel }]
}

fn serve(service: Service) -> zbus::Result<Connection> {
    // The builder serves the object before it asks for the name.
    Builder::session()?.serve_at(PATH, service)?.name(bus_name(std::process::id()))?.build()
}

struct State {
    value: i32,
    maximum: i32,
}

impl State {
    fn new(maximum: i32) -> State {
        State { value: -1, maximum }
    }

    fn set_value(&mut self, value: i32) -> Option<Update> {
        (value <= self.maximum).then(|| {
            self.value = value;
            self.percent()
        })
    }

    fn set_maximum(&mut self, maximum: i32) -> [Update; 2] {
        self.maximum = maximum;
        // As Qt does: a value outside the new range is none.
        if self.value > maximum {
            self.value = -1;
        }
        [Update::Pulsate(pulses(maximum)), self.percent()]
    }

    fn percent(&self) -> Update {
        let part = if self.value > 0 { f64::from(self.value) / f64::from(self.maximum) } else { 0.0 };
        Update::Percent((100.0 * part) as f32)
    }
}

struct Service {
    state: State,
    auto_close: bool,
    cancelled: Arc<AtomicBool>,
    /// Ends the wait after Cancel.
    closed: Sender<()>,
    feeder: Feeder,
}

#[zbus::interface(name = "org.kde.kdialog.ProgressDialog")]
impl Service {
    #[zbus(property, name = "value")]
    fn value(&self) -> i32 {
        self.state.value
    }

    #[zbus(property, name = "value")]
    fn set_value(&mut self, value: i32) {
        if let Some(update) = self.state.set_value(value) {
            self.feeder.send(update);
        }
    }

    #[zbus(property, name = "maximum")]
    fn maximum(&self) -> i32 {
        self.state.maximum
    }

    #[zbus(property, name = "maximum")]
    fn set_maximum(&mut self, maximum: i32) {
        self.state.set_maximum(maximum).into_iter().for_each(|update| self.feeder.send(update));
    }

    /// Kept and nothing more, as in kdialog.
    #[zbus(property, name = "autoClose")]
    fn auto_close(&self) -> bool {
        self.auto_close
    }

    #[zbus(property, name = "autoClose")]
    fn set_auto_close(&mut self, on: bool) {
        self.auto_close = on;
    }

    #[zbus(name = "setLabelText")]
    fn set_label_text(&self, label: String) {
        self.feeder.send(Update::Label(Text { s: label, ..Default::default() }));
    }

    #[zbus(name = "showCancelButton")]
    fn show_cancel_button(&self, value: bool) {
        self.feeder.send(Update::Buttons(if value { cancel_button() } else { Vec::new() }));
    }

    #[zbus(name = "wasCancelled")]
    fn was_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    #[zbus(name = "close")]
    fn close(&self) -> ResponseDispatchNotifier<()> {
        let (response, sent) = ResponseDispatchNotifier::new(());
        let (closed, feeder) = (self.closed.clone(), self.feeder.clone());
        // The caller gets its answer before the process is gone.
        std::thread::spawn(move || {
            zbus::block_on(sent);
            let _ = closed.send(());
            feeder.send(Update::Close(How::Closed));
        });
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_rules() {
        let mut s = State::new(6);
        assert_eq!((s.value, s.maximum), (-1, 6));
        assert_eq!(s.set_value(3), Some(Update::Percent(50.0)));
        assert_eq!(s.set_value(9), None);
        assert_eq!(s.value, 3);
        assert_eq!(s.set_maximum(12), [Update::Pulsate(false), Update::Percent(25.0)]);
        assert_eq!(s.set_value(-4), Some(Update::Percent(0.0)));
        assert_eq!(State::new(0).set_value(0), Some(Update::Percent(0.0))); // no division by zero
        // The maximum falls below the value.
        s.set_value(12);
        assert_eq!(s.set_maximum(4), [Update::Pulsate(false), Update::Percent(0.0)]);
        assert_eq!(s.value, -1);
    }

    #[test]
    fn without_a_maximum_the_bar_pulses() {
        let pulses = |total| matches!(dialog("t", total, "x").kind, Kind::Progress { pulsate: true, .. });
        assert!(pulses(0) && !pulses(6));
        let mut s = State::new(6);
        s.set_value(3);
        assert_eq!(s.set_maximum(0), [Update::Pulsate(true), Update::Percent(0.0)]);
        assert_eq!(s.set_maximum(4), [Update::Pulsate(false), Update::Percent(0.0)]);
        assert_eq!(s.set_value(2), Some(Update::Percent(50.0)));
    }

    #[test]
    fn it_opens_with_a_cancel_button() {
        assert_eq!(dialog("t", 6, "x").buttons, [Button { label: "Cancel".into(), how: How::Cancel }]);
    }

    #[test]
    fn a_copy_that_does_not_start_is_noticed() {
        let run = |line: &str| Command::new("sh").args(["-c", line]).spawn().unwrap();
        let long = Duration::from_secs(20);
        let start = Instant::now();
        assert!(started(&mut run("exit 1"), long, || Ok(false)).unwrap_err().contains("exit status: 1"));
        assert!(started(&mut run("exit 0"), long, || Ok(false)).is_err());
        let mut child = run("exec sleep 30");
        assert_eq!(started(&mut child, long, || Ok(true)), Ok(()));
        assert!(child.try_wait().unwrap().is_none());
        assert!(started(&mut child, Duration::ZERO, || Ok(false)).is_err());
        assert!(child.try_wait().unwrap().is_some());
        assert!(start.elapsed() < long);
    }
}
