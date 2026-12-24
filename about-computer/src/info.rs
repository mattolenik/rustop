//! What the window shows, read from fastfetch's plain output.

/// One call gives every line. `--pipe` leaves out the colours, `--logo none` the picture.
/// No Shell line: started from the bar, fastfetch would name this program.
pub const FASTFETCH: &[&str] = &[
    "fastfetch", "--logo", "none", "--pipe",
    "--structure", "Title:OS:Host:Kernel:Uptime:Packages:Display:WM:CPU:GPU:Memory:Swap:Disk",
];

#[derive(Debug, Default, PartialEq)]
pub struct Info {
    /// `user@host`.
    pub title: String,
    /// What fastfetch found, in its order: ("CPU", "AMD Ryzen 5 3600X (12) @ 4.41 GHz").
    pub rows: Vec<(String, String)>,
}

/// Reads fastfetch's lines: `Key: value`, and the title, the one line without a key. What
/// fastfetch could not find it leaves out, so a missing line is not an error.
pub fn parse(out: &str) -> Info {
    let mut info = Info::default();
    for line in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match line.split_once(": ") {
            Some((key, value)) => info.rows.push((key.to_owned(), value.trim().to_owned())),
            None if info.title.is_empty() => info.title = line.to_owned(),
            None => {}
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keys_values_and_the_title() {
        let out = "matt@cachyos\nOS: CachyOS x86_64\nKernel: Linux 7.3.9-1-cachyos\n\nDisplay (LC49G95T): 5120x1440 in 49\", 60 Hz [External]\nDisk (/): 205.46 GiB / 234.46 GiB (88%) - btrfs\n";
        let info = parse(out);
        assert_eq!(info.title, "matt@cachyos");
        assert_eq!(info.rows.len(), 4);
        assert_eq!(info.rows[0], ("OS".into(), "CachyOS x86_64".into()));
        // Only the first ": " divides: a key may hold a colon-free bracket, a value anything.
        assert_eq!(info.rows[2].0, "Display (LC49G95T)");
        assert_eq!(info.rows[3], ("Disk (/)".into(), "205.46 GiB / 234.46 GiB (88%) - btrfs".into()));
    }

    #[test]
    fn odd_output_never_panics() {
        assert_eq!(parse(""), Info::default());
        let info = parse("no key here\nnor here\nA: 1: 2");
        assert_eq!((info.title.as_str(), info.rows.as_slice()), ("no key here", &[("A".to_string(), "1: 2".to_string())][..]));
    }

    /// The real tool gives the lines the window is built around. Run by hand: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn fastfetch_answers() {
        let out = rustop_common::run(FASTFETCH, std::time::Duration::from_secs(5)).unwrap();
        let info = parse(&out);
        assert!(info.title.contains('@'), "{info:?}");
        for key in ["OS", "Kernel", "CPU", "Memory"] {
            assert!(info.rows.iter().any(|(k, _)| k == key), "no {key} in {info:?}");
        }
    }
}
