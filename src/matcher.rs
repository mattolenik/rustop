//! Case-insensitive subsequence matcher with word-start and run bonuses.

pub struct Match {
    pub score: i32,
    pub positions: Vec<usize>,
}

/// shortcut: greedy leftmost match, not the optimal alignment; upgrade if ranking feels off.
pub fn score(query: &str, text: &str) -> Option<Match> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let text: Vec<char> = text.chars().collect();
    let mut positions = Vec::new();
    let mut from = 0;
    for q in query.chars().map(lower) {
        let at = from + text[from..].iter().position(|&c| lower(c) == q)?;
        positions.push(at);
        from = at + 1;
    }
    if positions.is_empty() {
        return None;
    }
    let mut score = 0;
    for (i, &p) in positions.iter().enumerate() {
        score += 10;
        if p == 0 || !text[p - 1].is_alphanumeric() {
            score += 15;
        }
        if i > 0 && positions[i - 1] + 1 == p {
            score += 8;
        }
    }
    if positions[0] == 0 {
        score += 10;
    }
    // Shorter texts and tighter first hits rank higher.
    Some(Match { score: score - (text.len() as i32).min(40) / 4 - positions[0].min(20) as i32 / 4, positions })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(q: &str, t: &str) -> i32 {
        score(q, t).unwrap().score
    }

    #[test]
    fn subsequence_required() {
        assert!(score("ffx", "Firefox").is_some());
        assert!(score("xff", "Firefox").is_none());
        assert!(score("", "Firefox").is_none());
    }

    #[test]
    fn prefix_beats_scattered() {
        assert!(s("fi", "Firefox") > s("fi", "Profile Editor"));
    }

    #[test]
    fn word_start_beats_middle() {
        assert!(s("t", "Thunar") > s("t", "Steam"));
    }

    #[test]
    fn unicode_positions() {
        assert_eq!(score("ün", "Café — Ünïcode").unwrap().positions, vec![7, 8]);
    }
}
