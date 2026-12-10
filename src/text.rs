//! Body markup to plain text, and notification times.

/// Drops the spec's markup tags (`<b>`, `<i>`, `<u>`, `<a>`, `<img>`) and decodes entities.
/// A `<` that doesn't start a tag (`a < b`, from clients that send plain text anyway) stays.
pub fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let tag_start = rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        if tag_start && let Some(end) = rest.find('>') {
            let name = rest[1..end].trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
            if name.eq_ignore_ascii_case("br") {
                out.push('\n');
            }
            rest = &rest[end + 1..];
        } else if rest.starts_with('&') && let Some((c, len)) = entity(rest) {
            out.push(c);
            rest = &rest[len..];
        } else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The entity at the start of `s` and its length in bytes.
fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.find(';').filter(|&e| e <= 10)?;
    let c = match &s[1..end] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        n if n.starts_with("#x") || n.starts_with("#X") => char::from_u32(u32::from_str_radix(&n[2..], 16).ok()?)?,
        n if n.starts_with('#') => char::from_u32(n[1..].parse().ok()?)?,
        _ => return None,
    };
    Some((c, end + 1))
}

/// `%H:%M` for today, `%b %d %H:%M` before today (local time); empty on a libc failure.
pub fn when(at: i64, now: i64) -> String {
    let (Some(a), Some(n)) = (local(at), local(now)) else { return String::new() };
    let fmt = if (a.tm_year, a.tm_yday) == (n.tm_year, n.tm_yday) { c"%H:%M" } else { c"%b %d %H:%M" };
    let mut buf = [0u8; 64];
    // SAFETY: buf is writable for buf.len() bytes, fmt is NUL-terminated, a is initialised.
    let len = unsafe { libc::strftime(buf.as_mut_ptr().cast(), buf.len(), fmt.as_ptr(), &a) };
    String::from_utf8_lossy(&buf[..len]).into_owned()
}

fn local(t: i64) -> Option<libc::tm> {
    use std::sync::Once;
    static TZ: Once = Once::new();
    unsafe extern "C" {
        fn tzset(); // not exposed by the libc crate
    }
    // SAFETY: tzset has no arguments and only initialises libc's zone state.
    TZ.call_once(|| unsafe { tzset() });
    // SAFETY: tm is plain-old-data; all-zero is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = t as libc::time_t;
    // SAFETY: both pointers reference live locals.
    (!unsafe { libc::localtime_r(&t, &mut tm) }.is_null()).then_some(tm)
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tags_and_decodes_entities() {
        assert_eq!(strip_markup("<b>Hi</b> <a href=\"x\">there</a>"), "Hi there");
        assert_eq!(strip_markup("a &lt; b &amp;&amp; c &#62; d &#x41;"), "a < b && c > d A");
        assert_eq!(strip_markup("line<br/>next<img src=\"/x.png\" alt=\"pic\"/>"), "line\nnext");
    }

    #[test]
    fn leaves_plain_text_alone() {
        assert_eq!(strip_markup("a < b & c > d"), "a < b & c > d");
        assert_eq!(strip_markup("x <3 &unknown; <"), "x <3 &unknown; <");
        assert_eq!(strip_markup("ünïcode <i>ok</i>"), "ünïcode ok");
    }

    #[test]
    fn when_shows_date_only_before_today() {
        let now = unix_now();
        assert_eq!(when(now, now).len(), 5); // HH:MM
        assert!(when(now - 3 * 86_400, now).len() > 5);
    }
}
