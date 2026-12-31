//! The socket on which the first process takes what later launches were asked to open.

use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustop_common::dialog::files::places::{from_uri, to_uri};

/// How long a launch waits for the first process to listen, and how long that one hears a launch out.
const PATIENCE: Duration = Duration::from_secs(2);

/// What a request is answered with, once the window has it.
const TAKEN: u8 = b'y';
const REFUSED: u8 = b'n';

/// The most a launch may send: well above what a command line can hold, percent-encoded.
const LIMIT: u64 = 8 << 20;

/// What to show. The paths are absolute.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Open(Vec<PathBuf>),
    Select(Vec<PathBuf>),
    Properties(Vec<PathBuf>),
}

/// The line for a request, without its newline: the verb, then the paths as URIs, which hold neither space nor newline.
pub fn encode(r: &Request) -> String {
    let (verb, paths) = match r {
        Request::Open(paths) => ("open", paths),
        Request::Select(paths) => ("select", paths),
        Request::Properties(paths) => ("properties", paths),
    };
    std::iter::once(verb.to_owned()).chain(paths.iter().map(|path| to_uri(path))).collect::<Vec<_>>().join(" ")
}

/// None for a line that is no request.
pub fn decode(line: &str) -> Option<Request> {
    let mut words = line.split_ascii_whitespace();
    let verb = words.next()?;
    let paths = words.map(from_uri).collect::<Option<_>>()?;
    match verb {
        "open" => Some(Request::Open(paths)),
        "select" => Some(Request::Select(paths)),
        "properties" => Some(Request::Properties(paths)),
        _ => None,
    }
}

pub fn socket() -> PathBuf {
    rustop_common::runtime_dir().join("file-explorer.sock")
}

/// Takes requests from now on, on a thread of its own. Only the lock's holder may: a socket that is there already
/// is then a dead process's, and is replaced. `take` says whether it will be shown, which the launch is told;
/// `wake` is called after that.
pub fn listen(take: impl Fn(Request) -> bool + Send + 'static, wake: impl Fn() + Send + 'static) -> io::Result<()> {
    listen_at(&socket(), take, wake)
}

/// A connection that is read until a moment, however little comes at a time.
struct Until(UnixStream, Instant);

impl Read for Until {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let left = self.1.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        self.0.set_read_timeout(Some(left))?;
        self.0.read(into)
    }
}

pub fn listen_at(path: &Path, take: impl Fn(Request) -> bool + Send + 'static, wake: impl Fn() + Send + 'static) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = UnixListener::bind(path)?;
    std::thread::spawn(move || {
        // One after another: a launch writes at once and goes. One that does not is left after `PATIENCE` or `LIMIT`.
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                // Out of descriptors, say: not again at once.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            // One that does not read its answers is not waited for long.
            let Ok(mut answers) = stream.try_clone().and_then(|answers| answers.set_write_timeout(Some(PATIENCE)).map(|()| answers)) else { continue };
            let mut stream = BufReader::new(Until(stream, Instant::now() + PATIENCE).take(LIMIT));
            let mut line = Vec::new();
            // A last line without its newline was cut short, and could name another file.
            while stream.read_until(b'\n', &mut line).is_ok() && line.ends_with(b"\n") {
                let taken = std::str::from_utf8(&line).ok().and_then(decode).is_some_and(&take);
                // Gone without waiting for it is no matter: the lines after this one count too.
                let answered = answers.write_all(&[if taken { TAKEN } else { REFUSED }]);
                if taken {
                    wake();
                }
                if answered.is_err_and(|e| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)) {
                    break;
                }
                line.clear();
            }
        }
    });
    Ok(())
}

/// Hands a request to the process that listens. Blocks, for two seconds if none does: the first process has the lock
/// a moment before it listens. An error unless that one said that it has it: then it may never be shown.
pub fn send(r: &Request) -> io::Result<()> {
    send_to(&socket(), r)
}

pub fn send_to(path: &Path, r: &Request) -> io::Result<()> {
    let line = format!("{}\n", encode(r));
    if line.len() as u64 > LIMIT {
        return Err(io::Error::new(ErrorKind::InvalidInput, "too many files at once"));
    }
    let begun = Instant::now();
    let mut stream = loop {
        match UnixStream::connect(path) {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) && begun.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => break result?,
        }
    };
    // It may be hearing out another first.
    stream.set_write_timeout(Some(2 * PATIENCE))?;
    stream.set_read_timeout(Some(2 * PATIENCE))?;
    stream.write_all(line.as_bytes())?;
    let mut answer = [0];
    stream.read_exact(&mut answer)?;
    if answer == [TAKEN] { Ok(()) } else { Err(io::Error::other("the window is closing")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::ffi::OsStringExt;
    use std::sync::mpsc::{Receiver, channel};

    /// A runtime folder of the test's own, and the socket in it.
    fn runtime(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("file-explorer-ipc-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("file-explorer.sock");
        (dir, socket)
    }

    fn next(requests: &Receiver<Request>) -> Request {
        requests.recv_timeout(Duration::from_secs(5)).expect("a request")
    }

    #[test]
    fn a_round_trip_of_each_request() {
        let odd = [&b"/a b/100%"[..], b"/new\nline", b"/\xff\xfe", b"/-rf", b"/tab\t%20", "/ü".as_bytes()];
        let odd = || odd.iter().map(|name| PathBuf::from(OsString::from_vec(name.to_vec()))).collect::<Vec<_>>();
        for request in [Request::Open(odd()), Request::Select(odd()), Request::Properties(odd()), Request::Open(vec![])] {
            let line = encode(&request);
            assert!(!line.contains('\n'));
            assert_eq!(decode(&line), Some(request));
        }
        assert_eq!(encode(&Request::Select(vec!["/a b".into(), "/c".into()])), "select file:///a%20b file:///c");
    }

    #[test]
    fn two_senders_at_once_lose_nothing() {
        let (dir, socket) = runtime("two");
        let senders = ["a", "b"].map(|who| {
            let socket = socket.clone();
            std::thread::spawn(move || (0..50).for_each(|n| send_to(&socket, &Request::Open(vec![format!("/{who}/{n}").into()])).unwrap()))
        });
        // Only now, as when the first process has the lock and does not listen yet.
        std::thread::sleep(Duration::from_millis(50));
        let ((to, requests), (woken, wakes)) = (channel(), channel());
        listen_at(&socket, move |request| to.send(request).is_ok(), move || woken.send(()).unwrap()).unwrap();
        let mut got: Vec<_> = (0..100).map(|_| encode(&next(&requests))).collect();
        senders.into_iter().for_each(|sender| sender.join().unwrap());
        got.sort();
        let mut sent: Vec<_> = ["a", "b"].iter().flat_map(|who| (0..50).map(move |n| format!("open file:///{who}/{n}"))).collect();
        sent.sort();
        assert_eq!(got, sent);
        assert!((0..100).all(|_| wakes.recv_timeout(Duration::from_secs(5)).is_ok()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stale_socket_is_replaced() {
        let (dir, socket) = runtime("stale");
        drop(UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        let (to, requests) = channel();
        listen_at(&socket, move |request| to.send(request).is_ok(), || {}).unwrap();
        send_to(&socket, &Request::Open(vec!["/a".into()])).unwrap();
        assert_eq!(next(&requests), Request::Open(vec!["/a".into()]));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nonsense_lines_are_dropped() {
        for line in ["", " ", "close file:///a", "file:///a", "open /a", "open file:///a http://b/c", "select file:///%zz"] {
            assert_eq!(decode(line), None, "{line:?}");
        }
        let (dir, socket) = runtime("nonsense");
        let (to, requests) = channel();
        listen_at(&socket, move |request| to.send(request).is_ok(), || {}).unwrap();
        // The good ones among them arrive; the last is cut short.
        UnixStream::connect(&socket).unwrap().write_all(b"what\n\xff\n\nopen file:///a\nselect file:///b\nopen file:///cu").unwrap();
        send_to(&socket, &Request::Open(vec![])).unwrap();
        assert_eq!([next(&requests), next(&requests), next(&requests)], [Request::Open(vec!["/a".into()]), Request::Select(vec!["/b".into()]), Request::Open(vec![])]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_launch_is_told_whether_it_will_be_shown() {
        let (dir, socket) = runtime("told");
        let (to, requests) = channel();
        let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let is_open = open.clone();
        listen_at(&socket, move |request| is_open.load(std::sync::atomic::Ordering::Relaxed) && to.send(request).is_ok(), || {}).unwrap();
        let mut raw = UnixStream::connect(&socket).unwrap();
        raw.write_all(b"open file:///a\nwhat\n").unwrap();
        raw.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answers = String::new();
        raw.read_to_string(&mut answers).unwrap();
        assert_eq!((answers.as_str(), next(&requests)), ("yn", Request::Open(vec!["/a".into()])));
        // The window is closing; and it is gone, while its process still listens.
        let ask = || send_to(&socket, &Request::Open(vec!["/b".into()]));
        open.store(false, std::sync::atomic::Ordering::Relaxed);
        assert!(ask().is_err() && requests.try_recv().is_err());
        open.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(requests);
        assert!(ask().is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_process_that_goes_before_it_answers_has_not_taken_it() {
        let (dir, socket) = runtime("goes");
        let listener = UnixListener::bind(&socket).unwrap();
        let gone = std::thread::spawn(move || drop(listener.accept().unwrap()));
        assert!(send_to(&socket, &Request::Open(vec!["/a".into()])).is_err());
        gone.join().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_that_never_ends_is_left() {
        let (dir, socket) = runtime("slow");
        let (to, requests) = channel();
        listen_at(&socket, move |request| to.send(request).is_ok(), || {}).unwrap();
        let mut slow = UnixStream::connect(&socket).unwrap();
        // A byte now and then, and no newline: each read is quick.
        let slow = std::thread::spawn(move || while slow.write_all(b"x").is_ok() { std::thread::sleep(Duration::from_millis(50)) });
        send_to(&socket, &Request::Open(vec!["/a".into()])).unwrap();
        assert_eq!(next(&requests), Request::Open(vec!["/a".into()]));
        slow.join().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_that_sends_too_much_is_left() {
        let (dir, socket) = runtime("much");
        let (to, requests) = channel();
        listen_at(&socket, move |request| to.send(request).is_ok(), || {}).unwrap();
        let begun = Instant::now();
        let mut much = UnixStream::connect(&socket).unwrap();
        assert!(much.write_all(&vec![b'x'; 2 * LIMIT as usize]).is_err());
        assert!(begun.elapsed() < PATIENCE, "it was the time that ended it");
        // What would be cut off there is refused here, and the launch knows.
        let long = Request::Open(vec![format!("/{}", "x".repeat(LIMIT as usize)).into()]);
        assert_eq!(send_to(&socket, &long).unwrap_err().kind(), ErrorKind::InvalidInput);
        send_to(&socket, &Request::Open(vec![])).unwrap();
        assert_eq!(next(&requests), Request::Open(vec![]));
        fs::remove_dir_all(&dir).unwrap();
    }
}
