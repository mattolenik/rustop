//! Reading from and writing to another program's pipe, as the Wayland clipboard and drag and drop hand
//! data over: with a cap and a time limit, since the other end may send for ever or never read. They
//! block: call them on a thread of their own.
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};

/// All of `fd` up to `cap` bytes; None past the cap, on an error, or after the other end went
/// silent for `timeout_ms`.
pub fn read_capped(fd: OwnedFd, cap: usize, timeout_ms: i32) -> Option<Vec<u8>> {
    let mut f = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd for the duration of the call.
        if unsafe { libc::poll(&mut p, 1, timeout_ms) } <= 0 {
            return None;
        }
        match f.read(&mut buf) {
            Ok(0) => return Some(out),
            Ok(n) if out.len() + n <= cap => out.extend_from_slice(&buf[..n]),
            Ok(_) => return None,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// Writes all of `data` to `fd`; errors if the reader takes nothing for `timeout_ms`.
pub fn write_timed(fd: OwnedFd, data: &[u8], timeout_ms: i32) -> std::io::Result<()> {
    let mut f = std::fs::File::from(fd);
    // SAFETY: fcntl on an fd we own; O_NONBLOCK lets a full pipe return WouldBlock to the poll.
    unsafe {
        let fl = libc::fcntl(f.as_raw_fd(), libc::F_GETFL);
        if fl < 0 || libc::fcntl(f.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK) < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    let mut rest = data;
    while !rest.is_empty() {
        let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
        // SAFETY: one valid pollfd for the duration of the call.
        match unsafe { libc::poll(&mut p, 1, timeout_ms) } {
            0 => return Err(std::io::ErrorKind::TimedOut.into()),
            n if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted => {
                return Err(std::io::Error::last_os_error())
            }
            _ => {}
        }
        match f.write(rest) {
            Ok(n) => rest = &rest[n..],
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_reader_times_out() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let t = std::time::Instant::now();
        assert!(write_timed(a.into(), &vec![0; 16 << 20], 200).is_err());
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn draining_reader_gets_every_byte() {
        let (a, mut b) = std::os::unix::net::UnixStream::pair().unwrap();
        let data: Vec<u8> = (0..4 << 20).map(|i| (i % 251) as u8).collect();
        let reader = std::thread::spawn(move || {
            let mut got = Vec::new();
            b.read_to_end(&mut got).unwrap();
            got
        });
        assert!(write_timed(a.into(), &data, 2000).is_ok());
        assert!(reader.join().unwrap() == data);
    }

    #[test]
    fn read_capped_stops_over_the_cap() {
        let (r, mut w) = std::io::pipe().unwrap();
        std::thread::spawn(move || w.write_all(&[1u8; 100]));
        assert_eq!(read_capped(r.into(), 50, 2000), None);
        let (r, mut w) = std::io::pipe().unwrap();
        std::thread::spawn(move || w.write_all(b"hi"));
        assert_eq!(read_capped(r.into(), 50, 2000), Some(b"hi".to_vec()));
    }

    #[test]
    fn a_silent_writer_times_out() {
        let (r, _w) = std::io::pipe().unwrap();
        assert_eq!(read_capped(r.into(), 50, 100), None);
    }
}
