//! `rustop-dialog portal`: what the desktop portal asks for a file, a permission or an application.
//! A service without a window. Each call shows its dialog in a process of its own, `rustop-dialog request`.

mod access;
mod apps;
mod files;
mod uri;

use crate::request::{Answer, Dialog};
use std::collections::HashMap;
use std::future::poll_fn;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Poll, Waker};
use zbus::blocking::MessageIterator;
use zbus::blocking::connection::{Builder, Connection};
use zbus::fdo::RequestNameFlags;
use zbus::object_server::ObjectServer;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const NAME: &str = "org.freedesktop.impl.portal.desktop.rustop_dialog";
const PATH: &str = "/org/freedesktop/portal/desktop";
/// The system's MIME types and their file names.
const GLOBS2: &str = "/usr/share/mime/globs2";

pub type Options = HashMap<String, OwnedValue>;
pub type Results = HashMap<String, OwnedValue>;
/// The response's number, and the results. Not for the interfaces: zbus must see that these are two values.
type Reply = (u32, Results);

/// An option; None if it is not there or of another type.
fn option<T: TryFrom<OwnedValue>>(options: &Options, key: &str) -> Option<T> {
    options.get(key)?.clone().try_into().ok()
}

fn accepted(results: Vec<(&str, Value)>) -> Reply {
    let own = |(key, value): (&str, Value)| (key.to_string(), value.try_into().expect("only a file descriptor can fail"));
    (0, results.into_iter().map(own).collect())
}

fn cancelled() -> Reply {
    (1, Results::new())
}

fn failed() -> Reply {
    (2, Results::new())
}

fn complain(what: &str) {
    let _ = writeln!(std::io::stderr(), "rustop-dialog: portal: {what}");
}

pub fn main() -> i32 {
    let connection = match std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| serve(exe).map_err(|e| format!("{NAME}: {e}"))) {
        Ok(connection) => connection,
        Err(e) => {
            complain(&e);
            return 1;
        }
    };
    // Until the bus is gone. Dialogs that are open then stay; nobody is left to take their answers.
    MessageIterator::from(&connection).take_while(Result::is_ok).for_each(drop);
    0
}

fn serve(exe: PathBuf) -> zbus::Result<Connection> {
    // Found once: after an update the running program's own path no longer leads anywhere.
    let dialogs = Dialogs { exe };
    let connection = Builder::session()?
        .serve_at(PATH, FileChooser(dialogs.clone()))?
        .serve_at(PATH, Access(dialogs.clone()))?
        .serve_at(PATH, AppChooser(dialogs))?
        .build()?;
    // Not the builder's `name`: it waits in line for a name that is taken, and says nothing.
    connection.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())?;
    Ok(connection)
}

/// The text of the table of MIME types, read when it is first needed.
fn globs2() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| std::fs::read(GLOBS2).map(|text| String::from_utf8_lossy(&text).into_owned()).unwrap_or_default())
}

#[derive(Clone)]
struct Dialogs {
    exe: PathBuf,
}

impl Dialogs {
    /// The reply to the call with this `handle`. `work` is given a function that shows a dialog;
    /// where it returns None, the call failed.
    async fn reply(
        &self,
        server: &ObjectServer,
        handle: OwnedObjectPath,
        work: impl FnOnce(&dyn Fn(&Dialog) -> Option<Answer>) -> Option<Reply> + Send + 'static,
    ) -> Reply {
        let shown = Arc::new(Mutex::new(Shown::default()));
        match server.at(&handle, Request(shown.clone())).await {
            Ok(true) => {}
            Ok(false) => {
                complain(&format!("{handle}: there is such a request"));
                return failed();
            }
            Err(e) => {
                complain(&format!("{handle}: {e}"));
                return failed();
            }
        }
        let exe = self.exe.clone();
        let reply = on_a_thread(move || work(&|dialog| ask(&shown, Command::new(&exe).arg("request"), dialog))).await;
        let _ = server.remove::<Request, _>(&handle).await;
        reply.flatten().unwrap_or_else(failed)
    }
}

/// Runs `work` on a thread of its own, so that the connection goes on serving; None if it panics.
async fn on_a_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let done = Arc::new(Mutex::new((None, None::<Waker>)));
    let result = done.clone();
    let run = move || {
        let value = catch_unwind(AssertUnwindSafe(work)).ok();
        let mut result = lock(&result);
        result.0 = Some(value);
        if let Some(waker) = result.1.take() {
            waker.wake();
        }
    };
    std::thread::Builder::new().spawn(run).ok()?;
    poll_fn(|context| {
        let mut done = lock(&done);
        match done.0.take() {
            Some(value) => Poll::Ready(value),
            None => {
                done.1 = Some(context.waker().clone());
                Poll::Pending
            }
        }
    })
    .await
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The process that shows a call's dialog.
#[derive(Default)]
struct Shown {
    /// From its start until it is waited for.
    child: Option<Child>,
    /// The call was closed, perhaps before there was a process.
    closed: bool,
}

/// Shows the dialog and waits for the answer; None if there is none.
fn ask(shown: &Mutex<Shown>, command: &mut Command, dialog: &Dialog) -> Option<Answer> {
    let json = serde_json::to_vec(dialog).ok()?;
    let (stdin, stdout) = {
        let mut shown = lock(shown);
        if shown.closed {
            return None;
        }
        let child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
        let child = shown.child.insert(child.map_err(|e| complain(&format!("cannot start a dialog: {e}"))).ok()?);
        (child.stdin.take(), child.stdout.take())
    };
    // One that ends early says why on stderr. The end of its stdin is where the pipe is dropped.
    let _ = stdin.map(|mut stdin| stdin.write_all(&json));
    let mut answer = Vec::new();
    let _ = stdout.map(|mut stdout| stdout.read_to_end(&mut answer));
    let mut shown = lock(shown);
    // Its stdout ends with it, so this does not keep `Close` waiting.
    let status = shown.child.take()?.wait().ok()?;
    if shown.closed || !status.success() {
        return None;
    }
    serde_json::from_slice(&answer).ok()
}

/// What the portal ends a call with.
struct Request(Arc<Mutex<Shown>>);

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    fn close(&self) {
        let mut shown = lock(&self.0);
        shown.closed = true;
        if let Some(child) = &mut shown.child {
            let _ = child.kill();
        }
    }
}

struct FileChooser(Dialogs);

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    #[zbus(out_args("response", "results"))]
    async fn open_file(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        self.choose(server, handle, title, options, files::open_request).await
    }

    #[zbus(out_args("response", "results"))]
    async fn save_file(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        self.choose(server, handle, title, options, files::save_request).await
    }

    #[zbus(out_args("response", "results"))]
    async fn save_files(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        let work = move |show: &dyn Fn(&Dialog) -> Option<Answer>| {
            // Before the user is asked for nothing.
            files::names(&options)?;
            Some(files::files_reply(&show(&files::save_files_request(&title, &options))?, &options, true))
        };
        self.0.reply(server, handle, work).await
    }
}

impl FileChooser {
    async fn choose(&self, server: &ObjectServer, handle: OwnedObjectPath, title: String, mut options: Options, request: fn(&str, &Options, &str) -> Dialog) -> Reply {
        let work = move |show: &dyn Fn(&Dialog) -> Option<Answer>| {
            let globs2 = if files::has_mime_types(&options) { globs2() } else { "" };
            files::drop_empty_filters(&mut options, globs2);
            Some(files::files_reply(&show(&request(&title, &options, globs2))?, &options, false))
        };
        self.0.reply(server, handle, work).await
    }
}

struct Access(Dialogs);

#[zbus::interface(name = "org.freedesktop.impl.portal.Access")]
impl Access {
    #[zbus(out_args("response", "results"))]
    #[allow(clippy::too_many_arguments, reason = "they are the D-Bus method's")]
    async fn access_dialog(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        title: String,
        subtitle: String,
        body: String,
        options: Options,
    ) -> (u32, Results) {
        let work = move |show: &dyn Fn(&Dialog) -> Option<Answer>| Some(access::access_reply(&show(&access::access_request(&title, &subtitle, &body, &options))?));
        self.0.reply(server, handle, work).await
    }
}

struct AppChooser(Dialogs);

#[zbus::interface(name = "org.freedesktop.impl.portal.AppChooser")]
impl AppChooser {
    #[zbus(out_args("response", "results"))]
    async fn choose_application(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        choices: Vec<String>,
        options: Options,
    ) -> (u32, Results) {
        let work = move |show: &dyn Fn(&Dialog) -> Option<Answer>| Some(apps::apps_reply(&show(&apps::apps_request(&choices, &options, &apps::look_up))?));
        self.0.reply(server, handle, work).await
    }

    /// An open list stays as it is.
    fn update_choices(&self, _handle: OwnedObjectPath, _choices: Vec<String>) {}
}

#[cfg(test)]
fn opts(options: &[(&str, Value)]) -> Options {
    options.iter().map(|(key, value)| (key.to_string(), value.try_to_owned().unwrap())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::How;
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_dialog_gets_its_request_and_gives_its_answer() {
        let ask = |script: &str| {
            let shown = Mutex::new(Shown::default());
            let answer = ask(&shown, &mut sh(script), &Dialog { title: "hello".into(), ..Default::default() });
            assert!(lock(&shown).child.is_none());
            answer
        };
        // `cat` only ends when its stdin does.
        assert_eq!(ask(r#"cat | grep -q '"title":"hello"' && echo '{"how":"Ok"}'"#).unwrap().how, How::Ok);
        assert_eq!(ask("exit 1"), None);
        assert_eq!(ask("cat >/dev/null"), None);
        assert_eq!(ask(r#"cat >/dev/null; echo '{"how":"Ok"}'; exit 1"#), None);
    }

    #[test]
    fn close_ends_the_dialog_also_before_it_starts() {
        let shown = Arc::new(Mutex::new(Shown::default()));
        let start = Instant::now();
        let waiting = std::thread::spawn({
            let shown = shown.clone();
            move || ask(&shown, &mut sh("exec sleep 30"), &Dialog::default())
        });
        while lock(&shown).child.is_none() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let request = Request(shown.clone());
        request.close();
        assert_eq!(waiting.join().unwrap(), None);
        assert!(lock(&shown).child.is_none());
        // Once more, now that there is nothing to kill.
        request.close();
        assert_eq!(ask(&shown, &mut sh("exec sleep 30"), &Dialog::default()), None);
        assert!(start.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_thread_gives_its_value_to_who_awaits_it() {
        let slow = || {
            std::thread::sleep(Duration::from_millis(30));
            7
        };
        assert_eq!(zbus::block_on(on_a_thread(slow)), Some(7));
        assert_eq!(zbus::block_on(on_a_thread(|| 8)), Some(8));
        assert_eq!(zbus::block_on(on_a_thread(|| if true { panic!("expected by the test") })), None);
    }

    #[test]
    fn the_portal_file_names_what_is_served() {
        let portal = include_str!("../../assets/rustop-dialog.portal");
        let service = include_str!("../../assets/org.freedesktop.impl.portal.desktop.rustop_dialog.service");
        assert!(portal.contains(&format!("DBusName={NAME}\n")) && service.contains(&format!("\nName={NAME}\n")));
    }
}
