//! `--progressbar`: a detached copy of this program shows the bar, and scripts drive it over D-Bus.

use crate::app::{self, Feeder};
use crate::process::print;
use crate::request::{Button, Dialog, How, Kind, Text, Update};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::{Flags, Message, Type};
use zbus::fdo;
use zbus::zvariant::{self, OwnedValue, Value};

const PATH: &str = "/ProgressDialog";
const INTERFACE: &str = "org.kde.kdialog.ProgressDialog";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
const PEER: &str = "org.freedesktop.DBus.Peer";
/// How long the copy has to take its name.
const STARTING: Duration = Duration::from_secs(5);
/// How long scripts can still ask `wasCancelled` after Cancel. The original is gone at once.
const CANCELLED: Duration = Duration::from_secs(2);
/// How the dialog ends when the bus refuses the service; no button of it means this.
const NOT_SERVED: How = How::No;

fn bus_name(pid: u32) -> String {
    format!("org.kde.kdialog-{pid}")
}

/// The copy's exit code when it can open no window. A panic's is 101.
const NO_WINDOW: i32 = 3;

/// Why there is no progress dialog.
#[derive(Debug, PartialEq)]
pub enum Failed {
    /// The real program may be able to open one.
    NoWindow,
    Other(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if let Failed::Other(why) = self { why } else { "the progress dialog cannot open a window" })
    }
}

impl From<String> for Failed {
    fn from(why: String) -> Failed {
        Failed::Other(why)
    }
}

/// Starts the copy and prints where it is served.
pub fn start(text: &str, title: &str, total: i32) -> Result<(), Failed> {
    let pid = launch(text, title, total)?;
    print(format!("{} {PATH}\n", bus_name(pid)).as_bytes());
    Ok(())
}

fn launch(text: &str, title: &str, total: i32) -> Result<u32, Failed> {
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
fn started(child: &mut Child, limit: Duration, mut served: impl FnMut() -> Result<bool, String>) -> Result<(), Failed> {
    let deadline = Instant::now() + limit;
    let failed = loop {
        match served() {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => break e,
        }
        match child.try_wait() {
            Ok(Some(status)) => return Err(ended(status)),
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
    Err(Failed::Other(failed))
}

/// Why the copy ended before it was served.
fn ended(status: ExitStatus) -> Failed {
    match status.code() {
        Some(NO_WINDOW) => Failed::NoWindow,
        _ => Failed::Other(format!("the progress dialog ended before it could be reached ({status})")),
    }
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
        // The process ends without this thread.
        if serve(service).is_err() {
            feeder.send(Update::Close(NOT_SERVED));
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
        Err(_) => NO_WINDOW,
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

/// Answers calls until the bus is gone; Err if it never could.
// By hand, not with zbus's object server: that one refuses a call that names no interface, and
// `Properties` with an empty interface name, and scripts written for Qt's kdialog do both.
fn serve(mut service: Service) -> zbus::Result<()> {
    let connection = Connection::session()?;
    let messages = MessageIterator::from(&connection);
    // It is an error if another process has the name.
    connection.request_name(bus_name(std::process::id()))?;
    for call in messages.map_while(Result::ok).filter(|m| m.message_type() == Type::MethodCall) {
        let answer = service.answer(&call);
        // The caller can be gone. What follows happens all the same.
        if !call.primary_header().flags().contains(Flags::NoReplyExpected) {
            let _ = match &answer {
                Ok(answer) => connection.send(&answer.reply),
                Err(e) => connection.reply_dbus_error(&call.header(), e.clone()),
            };
        }
        match answer.map(|answer| answer.then) {
            Ok(Then::Changed(name, value)) => {
                let _ = changed(name, value).and_then(|signal| connection.send(&signal));
            }
            // The caller has its answer before the process is gone.
            Ok(Then::Close) => {
                let _ = service.closed.send(());
                service.feeder.send(Update::Close(How::Closed));
            }
            Ok(Then::Nothing) | Err(_) => {}
        }
    }
    Ok(())
}

/// The signal that a property was set.
fn changed(name: &str, value: Value) -> zbus::Result<Message> {
    // Not an array: one without elements has the type of no element.
    let body = (INTERFACE, HashMap::from([(name, value)]), Vec::<&str>::new());
    Message::signal(PATH, PROPERTIES, "PropertiesChanged")?.build(&body)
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

struct Answer {
    reply: Message,
    then: Then,
}

/// What is done once the reply is sent.
#[derive(Debug, PartialEq)]
enum Then {
    Nothing,
    /// A property was set.
    Changed(&'static str, Value<'static>),
    Close,
}

const PARENT: &str = r#"<node>
  <node name="ProgressDialog"/>
</node>
"#;
const OBJECT: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect">
      <arg name="xml_data" type="s" direction="out"/>
    </method>
  </interface>
  <interface name="org.freedesktop.DBus.Peer">
    <method name="Ping"/>
    <method name="GetMachineId">
      <arg name="machine_uuid" type="s" direction="out"/>
    </method>
  </interface>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get">
      <arg name="interface_name" type="s" direction="in"/>
      <arg name="property_name" type="s" direction="in"/>
      <arg name="value" type="v" direction="out"/>
    </method>
    <method name="Set">
      <arg name="interface_name" type="s" direction="in"/>
      <arg name="property_name" type="s" direction="in"/>
      <arg name="value" type="v" direction="in"/>
    </method>
    <method name="GetAll">
      <arg name="interface_name" type="s" direction="in"/>
      <arg name="values" type="a{sv}" direction="out"/>
    </method>
    <signal name="PropertiesChanged">
      <arg name="interface_name" type="s"/>
      <arg name="changed_properties" type="a{sv}"/>
      <arg name="invalidated_properties" type="as"/>
    </signal>
  </interface>
  <interface name="org.kde.kdialog.ProgressDialog">
    <property name="value" type="i" access="readwrite"/>
    <property name="maximum" type="i" access="readwrite"/>
    <property name="autoClose" type="b" access="readwrite"/>
    <method name="setLabelText">
      <arg name="label" type="s" direction="in"/>
    </method>
    <method name="showCancelButton">
      <arg name="value" type="b" direction="in"/>
    </method>
    <method name="wasCancelled">
      <arg type="b" direction="out"/>
    </method>
    <method name="close"/>
  </interface>
</node>
"#;

/// The call's arguments.
fn arguments<T: for<'a> zvariant::DynamicDeserialize<'a>>(call: &Message) -> fdo::Result<T> {
    call.body().deserialize().map_err(|e| fdo::Error::InvalidArgs(e.to_string()))
}

/// `qdbus` sends what a property is set to as a string, and Qt converts it.
fn int(value: &Value) -> Option<i32> {
    match value {
        Value::I32(n) => Some(*n),
        Value::Str(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(on) => Some(*on),
        Value::Str(s) => Some(!["", "0", "false"].contains(&s.to_lowercase().as_str())),
        _ => None,
    }
}

impl Service {
    fn answer(&mut self, call: &Message) -> fdo::Result<Answer> {
        let header = call.header();
        let path = header.path().map(|p| p.as_str()).unwrap_or_default();
        let member = header.member().map(|m| m.as_str()).unwrap_or_default();
        // No two of them have a method of the same name.
        let owner = match member {
            "Introspect" => INTROSPECTABLE,
            "Ping" | "GetMachineId" => PEER,
            "Get" | "Set" | "GetAll" => PROPERTIES,
            _ => INTERFACE,
        };
        let unknown = || fdo::Error::UnknownMethod(format!("Unknown method '{member}'"));
        if header.interface().is_some_and(|name| name.as_str() != owner) {
            return Err(unknown());
        }
        if path != PATH && owner != PEER && !(path == "/" && owner == INTROSPECTABLE) {
            return Err(fdo::Error::UnknownObject(format!("Unknown object '{path}'")));
        }
        let done = |then| Ok(Answer { reply: Message::method_return(&header)?.build(&())?, then });
        macro_rules! reply {
            ($body:expr) => {
                Ok(Answer { reply: Message::method_return(&header)?.build(&$body)?, then: Then::Nothing })
            };
        }
        match member {
            "Introspect" => reply!(if path == PATH { OBJECT } else { PARENT }),
            "Ping" => done(Then::Nothing),
            "GetMachineId" => {
                let id = std::fs::read_to_string("/etc/machine-id").map_err(|e| fdo::Error::Failed(format!("/etc/machine-id: {e}")))?;
                reply!(id.trim_end())
            }
            "Get" => {
                let (interface, name): (String, String) = arguments(call)?;
                ours(&interface)?;
                let (_, value) = self.properties().into_iter().find(|(n, _)| *n == name).ok_or_else(|| no_property(&name))?;
                reply!(value)
            }
            "GetAll" => {
                ours(&arguments::<String>(call)?)?;
                reply!(HashMap::from(self.properties()))
            }
            "Set" => {
                let (interface, name, value): (String, String, OwnedValue) = arguments(call)?;
                ours(&interface)?;
                let name = self.set(&name, &value)?;
                let value = self.properties().into_iter().find(|(n, _)| *n == name).ok_or_else(|| no_property(name))?.1;
                done(Then::Changed(name, value))
            }
            "setLabelText" => {
                self.feeder.send(Update::Label(Text { s: arguments(call)?, ..Default::default() }));
                done(Then::Nothing)
            }
            "showCancelButton" => {
                self.feeder.send(Update::Buttons(if arguments(call)? { cancel_button() } else { Vec::new() }));
                done(Then::Nothing)
            }
            "wasCancelled" => reply!(self.cancelled.load(Ordering::SeqCst)),
            "close" => done(Then::Close),
            _ => Err(unknown()),
        }
    }

    fn properties(&self) -> [(&'static str, Value<'static>); 3] {
        [("value", self.state.value.into()), ("maximum", self.state.maximum.into()), ("autoClose", self.auto_close.into())]
    }

    /// Sets a property; its name.
    fn set(&mut self, name: &str, value: &Value) -> fdo::Result<&'static str> {
        let wrong = || fdo::Error::InvalidArgs(format!("{value} is no value for '{name}'"));
        Ok(match name {
            "value" => {
                if let Some(update) = self.state.set_value(int(value).ok_or_else(wrong)?) {
                    self.feeder.send(update);
                }
                "value"
            }
            "maximum" => {
                let updates = self.state.set_maximum(int(value).ok_or_else(wrong)?);
                updates.into_iter().for_each(|update| self.feeder.send(update));
                "maximum"
            }
            // Kept and nothing more, as in kdialog.
            "autoClose" => {
                self.auto_close = bool(value).ok_or_else(wrong)?;
                "autoClose"
            }
            _ => return Err(no_property(name)),
        })
    }
}

/// `Properties` is asked about our interface: by its name, or by none, as only it has any.
fn ours(interface: &str) -> fdo::Result<()> {
    if ["", INTERFACE].contains(&interface) { Ok(()) } else { Err(fdo::Error::UnknownInterface(format!("Unknown interface '{interface}'"))) }
}

fn no_property(name: &str) -> fdo::Error {
    fdo::Error::UnknownProperty(format!("Unknown property '{name}'"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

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
    fn only_a_missing_window_is_for_the_real_program() {
        let ended = |code: i32| ended(ExitStatus::from_raw(code << 8));
        assert_eq!(ended(NO_WINDOW), Failed::NoWindow);
        // The name was refused, bad arguments, a panic; and killed by a signal.
        for other in [0, 1, 2, 101] {
            assert!(matches!(ended(other), Failed::Other(_)), "{other}");
        }
        assert!(matches!(super::ended(ExitStatus::from_raw(9)), Failed::Other(_)));
    }

    fn call<B: serde::Serialize + zvariant::DynamicType>(interface: Option<&'static str>, member: &'static str, body: &B) -> Message {
        let call = Message::method_call(PATH, member).unwrap();
        interface.map_or(call.clone(), |i| call.interface(i).unwrap()).build(body).unwrap()
    }

    fn service() -> (Service, std::sync::mpsc::Receiver<Update>) {
        let (feeder, updates) = Feeder::for_test();
        let (closed, _) = channel();
        (Service { state: State::new(6), auto_close: false, cancelled: Arc::default(), closed, feeder }, updates)
    }

    /// The types the introspection gives what `<kind name="…">` sends.
    fn promised(kind: &str, name: &str) -> String {
        let (_, rest) = OBJECT.split_once(&format!("<{kind} name=\"{name}\"")).unwrap();
        let (own, _) = rest.split_once('>').unwrap();
        let body = if own.ends_with('/') { own } else { rest.split_once(&format!("</{kind}>")).unwrap().0 };
        let sent = body.lines().filter(|line| !line.contains("direction=\"in\""));
        sent.filter_map(|line| Some(line.split_once("type=\"")?.1.split_once('"')?.0)).collect()
    }

    fn signature(message: &Message) -> String {
        message.body().signature().to_string_no_parens()
    }

    #[test]
    fn what_is_sent_has_the_types_promised() {
        let (mut service, _updates) = service();
        for (member, types, request) in [
            ("Introspect", "s", call(None, "Introspect", &())),
            ("Ping", "", call(None, "Ping", &())),
            ("GetMachineId", "s", call(None, "GetMachineId", &())),
            ("Get", "v", call(None, "Get", &("", "value"))),
            ("Set", "", call(None, "Set", &("", "value", Value::from(1)))),
            ("GetAll", "a{sv}", call(None, "GetAll", &""))  ,
            ("setLabelText", "", call(None, "setLabelText", &"x")),
            ("showCancelButton", "", call(None, "showCancelButton", &true)),
            ("wasCancelled", "b", call(None, "wasCancelled", &())),
            ("close", "", call(None, "close", &())),
        ] {
            assert_eq!(promised("method", member), types, "{member}");
            assert_eq!(signature(&service.answer(&request).unwrap().reply), types, "{member}");
        }
        for (name, value) in service.properties() {
            let types = promised("property", name);
            assert_eq!(value.value_signature().to_string(), types, "{name}");
            let got = service.answer(&call(None, "Get", &("", name))).unwrap().reply;
            assert_eq!(got.body().deserialize::<Value>().unwrap().value_signature().to_string(), types, "{name}");
        }
        for request in [call(None, "Open", &()), call(None, "Get", &("", "x")), call(None, "Get", &("x", "value")), call(None, "Set", &1)] {
            let error = service.answer(&request).err().unwrap();
            let reply = zbus::DBusError::create_reply(&error, &request.header()).unwrap();
            assert_eq!((reply.message_type(), signature(&reply).as_str()), (Type::Error, "s"));
        }
        let signal = changed("value", 3.into()).unwrap();
        assert_eq!((signature(&signal), promised("signal", "PropertiesChanged").as_str()), ("sa{sv}as".into(), "sa{sv}as"));
        let header = signal.header();
        assert_eq!((header.path().unwrap().as_str(), header.interface().unwrap().as_str(), header.member().unwrap().as_str()), (PATH, PROPERTIES, "PropertiesChanged"));
    }

    #[test]
    fn calls_are_answered_as_qts_kdialog_answers_them() {
        let (mut service, updates) = service();
        let mut value = -1;
        // With the interface's name, without it, and as a call to no interface at all.
        for (n, name) in [("3", INTERFACE), ("4", "")] {
            for interface in [Some(PROPERTIES), None] {
                for given in [Value::from(n.parse::<i32>().unwrap()), Value::from(n)] {
                    let answer = service.answer(&call(interface, "Set", &(name, "value", &given))).unwrap();
                    value = n.parse().unwrap();
                    assert_eq!(answer.then, Then::Changed("value", value.into()));
                    assert_eq!(updates.try_iter().last(), Some(Update::Percent(100.0 * value as f32 / 6.0)));
                }
                let got = service.answer(&call(interface, "Get", &(name, "value"))).unwrap().reply;
                assert_eq!(got.body().signature().to_string(), "v");
                assert_eq!(got.body().deserialize::<Value>().unwrap(), Value::from(value));
                let all = service.answer(&call(interface, "GetAll", &name)).unwrap().reply;
                let all: HashMap<String, OwnedValue> = all.body().deserialize().unwrap();
                assert_eq!((all.len(), &*all["value"], &*all["autoClose"]), (3, &Value::from(value), &Value::from(false)));
            }
        }
        for (given, on) in [(Value::from("true"), true), ("false".into(), false), (true.into(), true)] {
            service.answer(&call(None, "Set", &("", "autoClose", given))).unwrap();
            assert_eq!(service.auto_close, on);
        }

        // What there is not, and what fits nowhere, is refused and changes nothing.
        let mut error = |interface, member, body: &(&str, &str, Value)| service.answer(&call(interface, member, body)).err().unwrap();
        let three = || Value::from(3);
        assert!(matches!(error(Some(PROPERTIES), "Set", &("no.such", "value", three())), fdo::Error::UnknownInterface(_)));
        assert!(matches!(error(Some(PROPERTIES), "Set", &("", "nothing", three())), fdo::Error::UnknownProperty(_)));
        assert!(matches!(error(Some(PROPERTIES), "Set", &("", "value", "x".into())), fdo::Error::InvalidArgs(_)));
        assert!(matches!(error(Some(PROPERTIES), "Set", &("", "value", true.into())), fdo::Error::InvalidArgs(_)));
        assert!(matches!(error(Some(PROPERTIES), "GetAll", &("", "", three())), fdo::Error::InvalidArgs(_)));
        assert!(matches!(error(Some(INTERFACE), "Set", &("", "value", three())), fdo::Error::UnknownMethod(_)));
        assert!(matches!(error(None, "Open", &("", "value", three())), fdo::Error::UnknownMethod(_)));
        assert_eq!((service.state.value, updates.try_iter().count()), (value, 0));

        for interface in [Some(INTERFACE), None] {
            service.answer(&call(interface, "setLabelText", &"<b>")).unwrap();
            assert_eq!(updates.try_recv(), Ok(Update::Label(Text { s: "<b>".into(), ..Default::default() })));
            service.answer(&call(interface, "showCancelButton", &false)).unwrap();
            assert_eq!(updates.try_recv(), Ok(Update::Buttons(vec![])));
            let cancelled = service.answer(&call(interface, "wasCancelled", &())).unwrap().reply;
            assert!(!cancelled.body().deserialize::<bool>().unwrap());
            assert_eq!(service.answer(&call(interface, "close", &())).unwrap().then, Then::Close);
        }
        let elsewhere = |member| Message::method_call("/", member).unwrap().build(&()).unwrap();
        assert!(matches!(service.answer(&elsewhere("close")), Err(fdo::Error::UnknownObject(_))));
        assert!(service.answer(&elsewhere("Ping")).is_ok());
        let xml = service.answer(&elsewhere("Introspect")).unwrap().reply.body().deserialize::<String>().unwrap();
        assert!(xml.contains("ProgressDialog"));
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
        assert!(started(&mut run("exit 1"), long, || Ok(false)).unwrap_err().to_string().contains("exit status: 1"));
        assert_eq!(started(&mut run("exit 3"), long, || Ok(false)), Err(Failed::NoWindow));
        assert!(started(&mut run("exit 0"), long, || Ok(false)).is_err());
        let mut child = run("exec sleep 30");
        assert_eq!(started(&mut child, long, || Ok(true)), Ok(()));
        assert!(child.try_wait().unwrap().is_none());
        assert!(started(&mut child, Duration::ZERO, || Ok(false)).is_err());
        assert!(child.try_wait().unwrap().is_some());
        assert!(start.elapsed() < long);
    }
}
