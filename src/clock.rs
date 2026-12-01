#![allow(dead_code)] // consumed by Task 10

/// Local ("Mon Dec 01", "13:51"); empty strings on any libc failure.
pub fn now_strings() -> (String, String) {
    use std::sync::Once;
    static TZ: Once = Once::new();
    unsafe extern "C" {
        fn tzset(); // not exposed by the libc crate
    }
    // SAFETY: tzset has no arguments and only initialises libc's zone state.
    TZ.call_once(|| unsafe { tzset() });
    // SAFETY: time accepts a null out-pointer.
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: tm is plain-old-data; all-zero is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers reference live locals.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return (String::new(), String::new());
    }
    let fmt = |f: &std::ffi::CStr| {
        let mut buf = [0u8; 64];
        // SAFETY: buf is writable for buf.len() bytes, f is NUL-terminated, tm is initialised.
        let n = unsafe { libc::strftime(buf.as_mut_ptr().cast(), buf.len(), f.as_ptr(), &tm) };
        String::from_utf8_lossy(&buf[..n]).into_owned()
    };
    (fmt(c"%a %b %d"), fmt(c"%H:%M"))
}

pub fn secs_to_next_minute(epoch_secs: u64) -> u64 {
    60 - epoch_secs % 60
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_minute() {
        assert_eq!(secs_to_next_minute(120), 60);
        assert_eq!(secs_to_next_minute(121), 59);
        assert_eq!(secs_to_next_minute(179), 1);
    }

    #[test]
    fn format_shape() {
        let (date, time) = now_strings();
        let d: Vec<char> = date.chars().collect();
        assert_eq!(d.len(), 10, "{date:?}");
        assert!(d[0].is_ascii_uppercase() && d[1].is_ascii_lowercase() && d[2].is_ascii_lowercase());
        assert_eq!(d[3], ' ');
        assert!(d[4].is_ascii_uppercase() && d[5].is_ascii_lowercase() && d[6].is_ascii_lowercase());
        assert_eq!(d[7], ' ');
        assert!(d[8].is_ascii_digit() && d[9].is_ascii_digit());
        let t: Vec<char> = time.chars().collect();
        assert_eq!(t.len(), 5, "{time:?}");
        assert!(t[0].is_ascii_digit() && t[1].is_ascii_digit() && t[2] == ':');
        assert!(t[3].is_ascii_digit() && t[4].is_ascii_digit());
    }
}
