//! The focused app's menu in the bar. Owning the registrar's name makes apps export their menubar
//! over D-Bus (dbusmenu) instead of drawing it; sway says which menu is the focused window's, or
//! an X11 app registered it here. Sends `Update::AppMenu` with the top-level menus.
pub mod logic;
pub mod table;

use crate::menu_rows::{item, submenu_ids};
use crate::model::{Focus, MenuAddr, Update};
use logic::{CALL_TIMEOUT, CLICK_WAIT, PREFIX, Pending, pick, ready, tops};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use system_tray::menu::MenuItem;
use table::Table;
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;
use zbus::export::futures_core::Stream;
use zbus::export::serde::Serialize;
use zbus::zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, Message, MessageStream};

const NAME: &str = "com.canonical.AppMenu.Registrar";
const PATH: &str = "/com/canonical/AppMenu/Registrar";
const DBUSMENU: &str = "com.canonical.dbusmenu";
const DBUS: &str = "org.freedesktop.DBus";

pub enum Cmd {
    /// The item is shown in the layout: own the registrar's name; hidden: give it up.
    Shown(bool),
    Focus(Focus),
    /// A top-level menu is opening, by its address (`appmenu:<id>`).
    Opened(String),
    /// A row was clicked.
    Click(i32),
}

pub fn spawn_worker(tx: Sender<Update>) -> mpsc::UnboundedSender<Cmd> {
    let (cmd_tx, cmds) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => return eprintln!("statusbar: app menu runtime: {e}"),
        };
        if let Err(e) = rt.block_on(run(tx, cmds)) {
            eprintln!("statusbar: app menu: {e}");
        }
    });
    cmd_tx
}

/// The menus registered by X11 window id, shared with the D-Bus interface.
struct Registered {
    table: Mutex<Table>,
    changed: Notify,
}

impl Registered {
    /// `f` says whether it changed the table.
    fn edit(&self, f: impl FnOnce(&mut Table) -> bool) {
        if f(&mut self.table.lock().unwrap_or_else(PoisonError::into_inner)) {
            self.changed.notify_one();
        }
    }

    fn read<T>(&self, f: impl FnOnce(&Table) -> T) -> T {
        f(&self.table.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

struct Registrar(Arc<Registered>);

// Not spawned: Qt registers, unregisters and registers again, and the order matters.
#[zbus::interface(name = "com.canonical.AppMenu.Registrar", spawn = false)]
impl Registrar {
    fn register_window(&self, window_id: u32, menu_object_path: ObjectPath<'_>, #[zbus(header)] hdr: zbus::message::Header<'_>) {
        if let Some(caller) = hdr.sender() {
            self.0.edit(|t| t.register(caller, window_id, &menu_object_path));
        }
    }

    fn unregister_window(&self, window_id: u32, #[zbus(header)] hdr: zbus::message::Header<'_>) {
        if let Some(caller) = hdr.sender() {
            self.0.edit(|t| t.unregister(caller, window_id));
        }
    }

    fn get_menu_for_window(&self, window_id: u32) -> (String, OwnedObjectPath) {
        let found = self.0.read(|t| t.get(window_id));
        found.and_then(|a| Some((a.service, OwnedObjectPath::try_from(a.path).ok()?))).unwrap_or_default()
    }
}

type Reading = Pin<Box<dyn Future<Output = Option<Vec<MenuItem>>>>>;
/// dbusmenu's layout of one entry: id, properties, children.
type Node = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

/// Runs until the bar or the bus is gone.
async fn run(tx: Sender<Update>, mut cmds: mpsc::UnboundedReceiver<Cmd>) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(DBUS)?.interface(DBUS)?.member("NameOwnerChanged")?.build();
    let mut owners = Some(MessageStream::for_match_rule(rule, &conn, None).await?);
    let kept = Table::parse(&std::fs::read_to_string(table::file()).unwrap_or_default());
    let reg = Arc::new(Registered { table: Mutex::new(kept), changed: Notify::new() });
    for service in reg.read(Table::services) {
        let owned = match bus(&conn, "NameHasOwner", &service).await {
            Ok(reply) => reply.body().deserialize()?,
            Err(_) => false, // not a name
        };
        if !owned {
            reg.edit(|t| t.drop_service(&service));
        }
    }
    conn.object_server().at(PATH, Registrar(reg.clone())).await?;

    // The last focus that was not `Elsewhere`.
    let mut focus = Focus::Nothing;
    // The menu to show, its signals, and its top-level entries as last read.
    let mut current: Option<MenuAddr> = None;
    let mut signals: Option<MessageStream> = None;
    let mut items: Vec<MenuItem> = Vec::new();
    // The read that runs, and the ids to announce as opening before the next one, if one is due.
    let mut reading: Option<Reading> = None;
    let mut next: Option<Vec<i32>> = None;
    let mut pending: Option<Pending> = None;
    loop {
        let want = reg.read(|t| pick(&focus, t));
        if want != current {
            reading = None;
            signals = None;
            next = want.is_some().then(Vec::new);
            // At once, not when the new one is read: a click must not reach a window left behind.
            items.clear();
            if tx.send(Update::AppMenu(Vec::new())).is_err() {
                return Ok(());
            }
            if let Some(addr) = &want {
                // Without its signals a menu still shows.
                signals = timeout(CALL_TIMEOUT, listen(&conn, addr)).await.ok().and_then(Result::ok);
            }
            current = want;
        }
        if reading.is_none()
            && let (Some(addr), Some(opening)) = (&current, next.take())
        {
            reading = Some(Box::pin(read(conn.clone(), addr.clone(), opening)));
        }
        tokio::select! {
            cmd = cmds.recv() => match cmd {
                None => return Ok(()),
                Some(Cmd::Shown(on)) => {
                    // Flags 0: wait in the queue if another bar has the name.
                    let ask = async { if on { bus(&conn, "RequestName", &(NAME, 0u32)).await } else { bus(&conn, "ReleaseName", &NAME).await } };
                    let res = timeout(CALL_TIMEOUT, ask).await.unwrap_or_else(|_| Err(zbus::Error::Failure("no answer from the bus".into())));
                    if let Err(e) = res {
                        eprintln!("statusbar: app menu: {NAME}: {e}");
                    }
                }
                Some(Cmd::Focus(f)) => {
                    if let Some(p) = pending.take_if(|p| ready(p, &f, Instant::now())) {
                        click(&conn, p);
                    }
                    if f != Focus::Elsewhere {
                        focus = f;
                    }
                }
                Some(Cmd::Opened(addr)) => {
                    let id = addr.strip_prefix(PREFIX).and_then(|id| id.parse().ok());
                    if let Some(top) = items.iter().find(|m| Some(m.id) == id) {
                        let ids = next.get_or_insert_default();
                        ids.push(top.id);
                        submenu_ids(&top.submenu, ids);
                    }
                }
                Some(Cmd::Click(id)) => {
                    // Without entries the row was of a menu that has just gone.
                    if !items.is_empty() && let (Some(addr), Focus::Window { con_id, .. }) = (&current, &focus) {
                        let p = Pending { addr: addr.clone(), id, con_id: *con_id, deadline: Instant::now() + CLICK_WAIT };
                        if let Some(before) = pending.replace(p) {
                            click(&conn, before);
                        }
                    }
                }
            },
            () = reg.changed.notified() => {
                if let Err(e) = rustop_common::write_atomic(&table::file(), reg.read(Table::to_text)) {
                    eprintln!("statusbar: app menu: saving the registered menus: {e}");
                }
            }
            msg = recv(&mut owners) => {
                let Some(msg) = msg else { return Err(zbus::Error::Failure("the bus is gone".into())) };
                if let Ok((name, _, new)) = msg?.body().deserialize::<(String, String, String)>() && new.is_empty() {
                    reg.edit(|t| t.drop_service(&name));
                    // The read fails at once and takes the menu away: while it is open the focus does not change.
                    if current.as_ref().is_some_and(|a| a.service == name) {
                        next.get_or_insert_default();
                    }
                }
            }
            msg = recv(&mut signals) => match msg {
                Some(Ok(m)) if matches!(m.header().member().map(|m| m.as_str()), Some("LayoutUpdated" | "ItemsPropertiesUpdated")) => {
                    next.get_or_insert_default();
                }
                Some(_) => {}
                None => signals = None,
            },
            read = async { reading.as_mut().unwrap().await }, if reading.is_some() => {
                reading = None;
                items = read.unwrap_or_default();
                if tx.send(Update::AppMenu(tops(&items))).is_err() {
                    return Ok(());
                }
            }
            () = async { tokio::time::sleep_until(pending.as_ref().unwrap().deadline.into()).await }, if pending.is_some() => {
                pending.take().into_iter().for_each(|p| click(&conn, p));
            }
        }
    }
}

/// The stream's next message; waits forever without one.
async fn recv(stream: &mut Option<MessageStream>) -> Option<zbus::Result<Message>> {
    match stream {
        Some(s) => std::future::poll_fn(|cx| Pin::new(&mut *s).poll_next(cx)).await,
        None => std::future::pending().await,
    }
}

/// Calls the bus itself.
async fn bus(conn: &Connection, method: &str, body: &(impl Serialize + DynamicType)) -> zbus::Result<Message> {
    conn.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), method, body).await
}

/// Calls the app that serves the menu `to`; None when it does not answer in time.
async fn call(conn: &Connection, to: &MenuAddr, method: &str, body: &(impl Serialize + DynamicType)) -> Option<zbus::Result<Message>> {
    timeout(CALL_TIMEOUT, conn.call_method(Some(to.service.as_str()), to.path.as_str(), Some(DBUSMENU), method, body)).await.ok()
}

async fn listen(conn: &Connection, to: &MenuAddr) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(to.service.as_str())?.path(to.path.as_str())?.interface(DBUSMENU)?.build();
    MessageStream::for_match_rule(rule, conn, None).await
}

/// Tells the app that the menus `opening` open, so that it fills them, then reads the whole menu.
/// None: no usable answer (an address may outlive its menu).
async fn read(conn: Connection, addr: MenuAddr, opening: Vec<i32>) -> Option<Vec<MenuItem>> {
    for id in opening {
        // An error only means the app ignores AboutToShow; after no answer the rest would wait too.
        if call(&conn, &addr, "AboutToShow", &(id,)).await.is_none() {
            break;
        }
    }
    let reply = call(&conn, &addr, "GetLayout", &(0i32, -1i32, Vec::<&str>::new())).await?.ok()?;
    let body = reply.body();
    let (_, (_, _, tops)): (u32, Node) = body.deserialize().ok()?;
    Some(tops.iter().filter_map(item).collect())
}

/// Sends the click on a task of its own: an app may answer only once the dialog it opened closes.
fn click(conn: &Connection, p: Pending) {
    let conn = conn.clone();
    tokio::spawn(async move {
        if let Some(Err(e)) = call(&conn, &p.addr, "Event", &(p.id, "clicked", Value::from(0i32), 0u32)).await {
            eprintln!("statusbar: app menu: click: {e}");
        }
    });
}
