//! Stand-in for sunsetr's event socket in off-screen runs.
//! `fake_sunsetr <file> [--close]`: binds `$XDG_RUNTIME_DIR/sunsetr-events.sock`, sends every line
//! of `<file>` to each client, then holds the connection open (or closes it with `--close`).
use std::io::Write;
use std::os::unix::net::{UnixListener, UnixStream};

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("usage: fake_sunsetr <file> [--close]");
    let close = args.next().as_deref() == Some("--close");
    let lines = std::fs::read_to_string(file)?;
    let path = brightness_panel::sunsetr::socket_path();
    // Outside a test environment this is the real sunsetr's socket: never take it over.
    if UnixStream::connect(&path).is_ok() {
        eprintln!("fake_sunsetr: something is listening on {}; not replacing it", path.display());
        std::process::exit(1);
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let mut held = Vec::new();
    for stream in listener.incoming() {
        let mut stream = stream?;
        for l in lines.lines() {
            writeln!(stream, "{l}")?;
        }
        if !close {
            held.push(stream);
        }
    }
    Ok(())
}
