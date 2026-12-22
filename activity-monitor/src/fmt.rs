//! Human-readable numbers for the UI. Units are binary (1024).

const K: f64 = 1024.0;
const M: f64 = K * 1024.0;
const G: f64 = M * 1024.0;

/// `512K`, `18M`, `4.1G`.
pub fn bytes(n: u64) -> String {
    let n = n as f64;
    if n >= G {
        format!("{:.1}G", n / G)
    } else if n >= M {
        format!("{:.0}M", n / M)
    } else {
        format!("{:.0}K", n / K)
    }
}

/// `0B/s`, `12KB/s`, `4.0MB/s`.
pub fn rate(bytes_per_sec: f64) -> String {
    if bytes_per_sec >= M {
        format!("{:.1}MB/s", bytes_per_sec / M)
    } else if bytes_per_sec >= K {
        format!("{:.0}KB/s", bytes_per_sec / K)
    } else {
        format!("{:.0}B/s", bytes_per_sec)
    }
}

/// `3d 4h`, `4h 12m`, `12m`.
pub fn uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(bytes(512 * 1024), "512K");
        assert_eq!(bytes(18 * 1024 * 1024), "18M");
        assert_eq!(bytes(4_402_341_888), "4.1G");
        assert_eq!(rate(0.0), "0B/s");
        assert_eq!(rate(4.0 * 1024.0 * 1024.0), "4.0MB/s");
        assert_eq!(uptime(3 * 86400 + 4 * 3600 + 59), "3d 4h");
        assert_eq!(uptime(4 * 3600 + 12 * 60), "4h 12m");
        assert_eq!(uptime(12 * 60), "12m");
    }
}
