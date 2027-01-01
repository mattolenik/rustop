//! The order of names in a file manager.

use std::cmp::Ordering;

/// Capitals count for nothing, and a number counts as a number (img2 before img10). Names that
/// differ only in capitals or leading zeros still have a fixed order.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a, b);
    loop {
        let (Some(p), Some(q)) = (x.chars().next(), y.chars().next()) else {
            return x.len().cmp(&y.len()).then_with(|| a.cmp(b));
        };
        let order = if p.is_ascii_digit() && q.is_ascii_digit() {
            let ((m, after_m), (n, after_n)) = (number(x), number(y));
            (x, y) = (after_m, after_n);
            m.len().cmp(&n.len()).then_with(|| m.cmp(n))
        } else {
            (x, y) = (&x[p.len_utf8()..], &y[q.len_utf8()..]);
            if p == q { Ordering::Equal } else { p.to_lowercase().cmp(q.to_lowercase()) }
        };
        if order.is_ne() {
            return order;
        }
    }
}

/// The digits at the front, without leading zeros (of two such, the longer is the larger
/// number), and what follows them.
fn number(s: &str) -> (&str, &str) {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    (s[..end].trim_start_matches('0'), &s[end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_as_in_a_file_manager() {
        let mut names = vec!["img10.png", "b.png", "IMG2.png", "img1.png", "a2b10.png", "a2b9.png", "A.png", "img02.png", "10.png", "9.png", "img.png"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["9.png", "10.png", "A.png", "a2b9.png", "a2b10.png", "b.png", "img.png", "img1.png", "IMG2.png", "img02.png", "img10.png"]);
        // A number of any length neither overflows nor panics.
        assert_eq!(natural("a99999999999999999999999999", "a100000000000000000000000000"), Ordering::Less);
        assert_eq!(natural("é2", "É10"), Ordering::Less);
    }
}
