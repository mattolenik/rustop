//! Emoji search over the `emojis` crate's table (names and GitHub shortcodes).
use crate::matcher;

/// Usage key of emoji `e` in the history.
pub fn key(e: &str) -> String {
    format!("emoji:{e}")
}

pub fn name(e: &str) -> &'static str {
    emojis::get(e).map_or("", |x| x.name())
}

pub fn shortcode(e: &str) -> Option<&'static str> {
    emojis::get(e).and_then(|x| x.shortcode())
}

/// Whether `e` draws as one glyph: egui does no shaping, so a ZWJ sequence draws as pieces,
/// and a char its emoji font lacks draws as a box. Variation selectors are ignored.
pub fn drawable(e: &str, has_glyph: impl Fn(char) -> bool) -> bool {
    let chars: Vec<char> = e.chars().filter(|c| !matches!(c, '\u{fe0e}' | '\u{fe0f}')).collect();
    !chars.contains(&'\u{200d}') && chars.iter().all(|&c| has_glyph(c))
}

/// How closely `q` names emoji `e`, by its name or a shortcode: 0 is the whole of it, 1 a whole
/// word, 2 the start of a word, 3 anything looser.
pub fn distance(q: &str, e: &str) -> u8 {
    let words = |s: &str| format!(" {} ", s.trim().to_lowercase().replace(['_', '-'], " "));
    let q = words(q);
    let of = |text: &str| match words(text) {
        t if t == q => 0,
        t if t.contains(&q) => 1,
        t if t.contains(q.trim_end()) => 2,
        _ => 3,
    };
    emojis::get(e).map_or(3, |x| x.shortcodes().chain([x.name()]).map(of).min().unwrap_or(3))
}

/// Emoji matching `q` by name or shortcode, best first: by `distance`, since letters scattered
/// over a long name can outscore a whole word, then by score (ties: more used first), with the
/// matched positions in the name. Empty `q`: the used ones by use, then the table in order.
pub fn search(q: &str, usage: &dyn Fn(&str) -> u32) -> Vec<(&'static str, Vec<usize>)> {
    let q = q.trim();
    if q.is_empty() {
        let mut all: Vec<&'static emojis::Emoji> = emojis::iter().collect();
        // Stable: the table's order among the unused.
        all.sort_by_key(|e| std::cmp::Reverse(usage(&key(e.as_str()))));
        return all.into_iter().map(|e| (e.as_str(), Vec::new())).collect();
    }
    let mut hits: Vec<(i32, u32, &'static str, Vec<usize>)> = emojis::iter()
        .filter_map(|e| {
            let by_name = matcher::is_subsequence(q, e.name()).then(|| matcher::score(q, e.name())).flatten();
            let by_code = e.shortcodes().filter(|c| matcher::is_subsequence(q, c)).filter_map(|c| matcher::score(q, c)).map(|m| m.score).max();
            let best = by_name.as_ref().map(|m| m.score).max(by_code)?;
            let hl = by_name.filter(|m| m.score == best).map(|m| m.positions).unwrap_or_default();
            Some((best, usage(&key(e.as_str())), e.as_str(), hl))
        })
        .collect();
    hits.sort_by_cached_key(|(s, u, e, _)| (distance(q, e), std::cmp::Reverse(*s), std::cmp::Reverse(*u)));
    hits.into_iter().map(|(_, _, e, hl)| (e, hl)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> u32 {
        0
    }

    #[test]
    fn thumbs_finds_thumbs_up() {
        assert_eq!(search("thumbs", &none)[0].0, "👍");
    }

    #[test]
    fn shortcode_matches() {
        assert_eq!(search("tada", &none)[0].0, "🎉");
    }

    #[test]
    fn words_come_before_scattered_letters() {
        for (q, e) in [("cat", "🐱"), ("fire", "🔥"), ("cow", "🐮"), ("car", "🚗"), ("red heart", "❤️")] {
            assert_eq!(search(q, &none)[0].0, e, "{q}");
        }
        let sad = search("sad", &none)[0].0;
        assert!(distance("sad", sad) == 1, "{sad}");
        assert_eq!((distance("+1", "👍"), distance("thum", "👍"), distance("yes", "🟨")), (0, 2, 3));
    }

    #[test]
    fn name_is_highlighted() {
        let (e, hl) = &search("red heart", &none)[0];
        assert_eq!((*e, hl.as_slice()), ("❤️", &[0, 1, 2, 3, 4, 5, 6, 7, 8][..]));
    }

    #[test]
    fn used_first_on_empty() {
        let used = |k: &str| u32::from(k == "emoji:🦀") * 3 + u32::from(k == "emoji:🎉");
        let all = search("", &used);
        assert_eq!((all[0].0, all[1].0), ("🦀", "🎉"));
        assert!(all.len() > 1000, "then the whole table");
    }

    #[test]
    fn drawable_needs_one_glyph() {
        let all = |_: char| true;
        assert!(drawable("👍", all));
        assert!(drawable("❤️", all), "a variation selector is fine");
        assert!(!drawable("👨‍👩‍👧", all), "a ZWJ sequence draws as pieces");
        assert!(!drawable("🫠", |c| c != '🫠'), "missing from the font");
    }

    #[test]
    fn name_of_an_emoji() {
        assert_eq!(name("🎉"), "party popper");
    }
}
