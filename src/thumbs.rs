//! Thumbnail sizing and capture scheduling: which window to capture next, hidden or shown.
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Widest a thumbnail is drawn: the launcher preview.
pub const PREVIEW_W: u32 = 420;
/// Least time between two focus-loss captures of one window.
pub const ONESHOT_GAP: Duration = Duration::from_secs(2);
/// How long a live tile whose window wasn't changing sits out of the round robin.
pub const LIVE_REST: Duration = Duration::from_secs(1);

/// Thumbnail size of a `w`x`h` window: at most PREVIEW_W wide and a quarter of the window,
/// aspect kept, at least 1x1.
pub fn fit(w: u32, h: u32) -> (u32, u32) {
    let (w, h) = (w as u64, h as u64);
    // Scale by the tighter limit, in integers: PREVIEW_W / w once the window is 4x wider than it.
    let (num, den) = if w >= 4 * PREVIEW_W as u64 { (PREVIEW_W as u64, w) } else { (1, 4) };
    ((w * num / den).max(1) as u32, (h * num / den).max(1) as u32)
}

#[derive(Default)]
pub struct Sched {
    oneshot: VecDeque<i64>,
    last: HashMap<i64, Instant>,
    /// Live windows still to capture in this round.
    cycle: VecDeque<i64>,
    /// Live windows sitting out until then (they weren't changing).
    resting: HashMap<i64, Instant>,
    /// One-shots to retry, and how often each was deferred.
    deferred: Vec<i64>,
    tries: HashMap<i64, u8>,
}

impl Sched {
    /// Queues every window once (daemon start).
    pub fn seed(&mut self, cons: &[i64]) {
        for &c in cons {
            if !self.oneshot.contains(&c) {
                self.oneshot.push_back(c);
            }
        }
    }

    /// Queues `con` unless it was captured within ONESHOT_GAP.
    pub fn focus_lost(&mut self, con: i64, now: Instant) {
        if self.last.get(&con).is_none_or(|t| now.duration_since(*t) >= ONESHOT_GAP) {
            self.seed(&[con]);
        }
    }

    pub fn captured(&mut self, con: i64, now: Instant) {
        self.last.insert(con, now);
        self.resting.remove(&con);
        self.tries.remove(&con);
    }

    pub fn next_oneshot(&mut self) -> Option<i64> {
        self.oneshot.pop_front()
    }

    /// Round robin over `visible`, `selected` first in each round; tiles resting after
    /// `unchanged` sit out (the selected one never does). `None`: all are resting.
    pub fn next_live(&mut self, visible: &[i64], selected: Option<i64>, now: Instant) -> Option<i64> {
        self.cycle.retain(|c| visible.contains(c));
        let rests = |c: &i64| Some(*c) != selected && self.resting.get(c).is_some_and(|t| now < *t);
        for _ in 0..2 {
            if self.cycle.is_empty() {
                let sel = selected.filter(|s| visible.contains(s));
                self.cycle.extend(sel.into_iter().chain(visible.iter().copied().filter(|c| Some(*c) != sel)));
            }
            while let Some(c) = self.cycle.pop_front() {
                if !rests(&c) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// `con`'s live request saw no change: rest it for LIVE_REST.
    pub fn unchanged(&mut self, con: i64, now: Instant) {
        self.resting.insert(con, now + LIVE_REST);
    }

    /// `con` couldn't be captured yet (sway hasn't listed its toplevel): retry later, up to 3 times.
    pub fn defer(&mut self, con: i64) {
        let n = self.tries.entry(con).or_default();
        *n += 1;
        if *n <= 3 {
            self.deferred.push(con);
        }
    }

    /// Queues the deferred windows again (on each sway snapshot).
    pub fn retry_deferred(&mut self) {
        let d = std::mem::take(&mut self.deferred);
        self.seed(&d);
    }

    pub fn forget(&mut self, con: i64) {
        self.oneshot.retain(|c| *c != con);
        self.cycle.retain(|c| *c != con);
        self.last.remove(&con);
        self.resting.remove(&con);
        self.deferred.retain(|c| *c != con);
        self.tries.remove(&con);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_caps_width_and_quarter() {
        assert_eq!(fit(5120, 1440), (420, 118));
        assert_eq!(fit(1000, 800), (250, 200));
        assert_eq!(fit(300, 200), (75, 50));
        assert_eq!(fit(0, 0), (1, 1));
    }

    #[test]
    fn fit_is_at_most_a_quarter() {
        for w in (1..4000).step_by(97) {
            for h in (1..4000).step_by(97) {
                let (fw, fh) = fit(w, h);
                assert!(fw <= (w / 4).max(1) && fh <= (h / 4).max(1), "{w}x{h} -> {fw}x{fh}");
            }
        }
    }

    #[test]
    fn oneshot_rate_limited() {
        let t = Instant::now();
        let mut s = Sched::default();
        s.focus_lost(1, t);
        assert_eq!(s.next_oneshot(), Some(1));
        s.captured(1, t);
        s.focus_lost(1, t + Duration::from_secs(1));
        assert_eq!(s.next_oneshot(), None);
        s.focus_lost(1, t + Duration::from_secs(3));
        assert_eq!(s.next_oneshot(), Some(1));
    }

    #[test]
    fn seed_queues_all_once() {
        let mut s = Sched::default();
        s.seed(&[1, 2, 1]);
        assert_eq!([s.next_oneshot(), s.next_oneshot(), s.next_oneshot()], [Some(1), Some(2), None]);
    }

    #[test]
    fn live_round_robin_selected_first() {
        let (mut s, t) = (Sched::default(), Instant::now());
        let got: Vec<_> = (0..6).map(|_| s.next_live(&[1, 2, 3], Some(2), t).unwrap()).collect();
        assert_eq!(got, [2, 1, 3, 2, 1, 3]);
        assert_eq!(s.next_live(&[], None, t), None);
    }

    #[test]
    fn unchanged_tiles_rest() {
        let (mut s, t) = (Sched::default(), Instant::now());
        s.unchanged(3, t);
        s.unchanged(2, t); // the selected tile keeps its turn
        let got: Vec<_> = (0..4).map(|_| s.next_live(&[1, 2, 3], Some(2), t).unwrap()).collect();
        assert_eq!(got, [2, 1, 2, 1]);
        s.unchanged(1, t);
        assert_eq!([s.next_live(&[1, 3], None, t), s.next_live(&[1, 3], None, t + LIVE_REST)], [None, Some(1)]);
        s.captured(3, t); // it changed after all
        assert_eq!(s.next_live(&[1, 3], None, t), Some(3));
    }

    #[test]
    fn deferred_retried_on_snapshots_up_to_three_times() {
        let mut s = Sched::default();
        for _ in 0..3 {
            s.defer(7);
            s.retry_deferred();
            assert_eq!(s.next_oneshot(), Some(7));
        }
        s.defer(7);
        s.retry_deferred();
        assert_eq!(s.next_oneshot(), None);
        s.defer(8);
        s.forget(8);
        s.retry_deferred();
        assert_eq!(s.next_oneshot(), None);
    }

    #[test]
    fn forget_drops_queued() {
        let mut s = Sched::default();
        s.seed(&[1, 2]);
        s.forget(1);
        assert_eq!([s.next_oneshot(), s.next_oneshot()], [Some(2), None]);
    }
}
