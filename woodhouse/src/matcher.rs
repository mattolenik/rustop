//! Case-insensitive subsequence matcher with word-start and run bonuses.

pub struct Match {
    pub score: i32,
    pub positions: Vec<usize>,
}

/// Whether every char of `q` occurs in `t` in order, ignoring case: a cheap test before `score`.
pub fn is_subsequence(q: &str, t: &str) -> bool {
    let mut t = t.chars().flat_map(char::to_lowercase);
    q.chars().flat_map(char::to_lowercase).all(|c| t.any(|x| x == c))
}

/// Best-scoring alignment (DP over query x text); texts are short names, so O(q*n^2) is fine.
pub fn score(query: &str, text: &str) -> Option<Match> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let q: Vec<char> = query.chars().map(lower).collect();
    let text: Vec<char> = text.chars().collect();
    let n = text.len();
    if q.is_empty() || q.len() > n {
        return None;
    }
    let base = |j: usize| {
        10 + if j == 0 || !text[j - 1].is_alphanumeric() { 15 } else { 0 } + if j == 0 { 10 } else { 0 }
    };
    // best[i][j]: top score with q[i] placed at text[j]; from[i][j]: where q[i-1] went.
    let mut best = vec![vec![None::<i32>; n]; q.len()];
    let mut from = vec![vec![0usize; n]; q.len()];
    for i in 0..q.len() {
        for j in 0..n {
            if lower(text[j]) != q[i] {
                continue;
            }
            if i == 0 {
                best[0][j] = Some(base(j));
                continue;
            }
            for k in 0..j {
                if let Some(prev) = best[i - 1][k] {
                    let s = prev + base(j) + if k + 1 == j { 8 } else { 0 };
                    if best[i][j].is_none_or(|b| s > b) {
                        best[i][j] = Some(s);
                        from[i][j] = k;
                    }
                }
            }
        }
    }
    let last = q.len() - 1;
    let (mut j, top) = (0..n).filter_map(|j| best[last][j].map(|s| (j, s))).max_by_key(|&(j, s)| (s, std::cmp::Reverse(j)))?;
    let mut positions = vec![j];
    for i in (1..q.len()).rev() {
        j = from[i][j];
        positions.push(j);
    }
    positions.reverse();
    // Shorter texts and earlier first hits rank higher.
    Some(Match { score: top - (n as i32).min(40) / 4 - positions[0].min(20) as i32 / 4, positions })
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
    fn word_start_alignment_wins() {
        assert_eq!(score("ed", "Profile Editor").unwrap().positions, vec![8, 9]);
        assert_eq!(score("fo", "xfx foo").unwrap().positions, vec![4, 5]);
    }

    #[test]
    fn unicode_positions() {
        assert_eq!(score("ün", "Café — Ünïcode").unwrap().positions, vec![7, 8]);
    }
}
