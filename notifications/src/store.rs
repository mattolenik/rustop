//! The notification list and every rule of the spec that isn't drawing (no egui, no D-Bus).
//! Each operation returns the D-Bus signals it causes; the caller sends them.

use std::sync::Arc;
use std::time::{Duration, Instant};

/// Most notifications kept; the oldest goes first.
pub const MAX_KEPT: usize = 100;
const LOW_TIMEOUT: Duration = Duration::from_secs(4);
const NORMAL_TIMEOUT: Duration = Duration::from_secs(8);
/// A hovered bubble past its deadline stays this much longer after the pointer leaves.
const HOLD: Duration = Duration::from_secs(2);

pub const CRITICAL: u8 = 2;

/// `NotificationClosed` reasons.
pub const EXPIRED: u32 = 1;
pub const DISMISSED: u32 = 2;
pub const CLOSED_BY_CALL: u32 = 3;
pub const UNDEFINED: u32 = 4;

/// An image as straight RGBA rows, already scaled down for display.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

/// What `Notify` carries, after parsing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Incoming {
    pub app_name: String,
    pub summary: String,
    pub body: String,
    /// (key, label) pairs.
    pub actions: Vec<(String, String)>,
    pub urgency: u8,
    pub transient: bool,
    pub resident: bool,
    /// The spec's `expire_timeout`: -1 server default, 0 never, otherwise ms.
    pub expire_ms: i32,
    pub image: Option<Arc<Image>>,
}

#[derive(Debug, Clone)]
pub struct Notification {
    pub id: u32,
    pub n: Incoming,
    /// Unix seconds when it arrived (or was last replaced).
    pub at: i64,
    /// The bubble is on screen.
    pub shown: bool,
    /// When the bubble goes; `None` while shown means it stays until clicked.
    pub until: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    Closed(u32, u32),
    Action(u32, String),
    Token(u32, String),
    State(u32, bool),
}

#[derive(Debug, Default, Clone)]
pub struct Store {
    /// Oldest first.
    pub items: Vec<Notification>,
    pub dnd: bool,
    pub panel: bool,
    last_id: u32,
}

impl Incoming {
    fn timeout(&self) -> Option<Duration> {
        match self.expire_ms {
            _ if self.urgency >= CRITICAL => None,
            0 => None,
            ms if ms > 0 => Some(Duration::from_millis(ms as u64)),
            _ if self.urgency == 0 => Some(LOW_TIMEOUT),
            _ => Some(NORMAL_TIMEOUT),
        }
    }

    pub fn default_action(&self) -> bool {
        self.actions.iter().any(|(k, _)| k == "default")
    }
}

impl Store {
    /// `Notify`: returns the id (the spec's replaces_id when that one still exists).
    pub fn notify(&mut self, n: Incoming, replaces_id: u32, now: Instant, at: i64) -> (u32, Vec<Signal>) {
        let shown = !self.panel && (!self.dnd || n.urgency >= CRITICAL);
        let until = n.timeout().map(|t| now + t);
        if let Some(old) = self.items.iter_mut().find(|x| replaces_id != 0 && x.id == replaces_id) {
            // Replaced in place, with no flicker, as the spec asks.
            *old = Notification { id: replaces_id, n, at, shown, until };
            return (replaces_id, Vec::new());
        }
        // Ids are never 0 and not reused until u32 wraps.
        self.last_id = self.last_id.checked_add(1).unwrap_or(1);
        let id = self.last_id;
        self.items.push(Notification { id, n, at, shown, until });
        let mut out = Vec::new();
        while self.items.len() > MAX_KEPT {
            out.push(Signal::Closed(self.items.remove(0).id, UNDEFINED));
        }
        (id, out)
    }

    /// Removes `id`; `None` if there is no such notification (a D-Bus error for CloseNotification).
    pub fn close(&mut self, id: u32, reason: u32) -> Option<Vec<Signal>> {
        let i = self.items.iter().position(|x| x.id == id)?;
        self.items.remove(i);
        Some(vec![Signal::Closed(id, reason)])
    }

    /// The user picked action `key`; `token` is the xdg-activation token for the click, if any.
    pub fn invoke(&mut self, id: u32, key: &str, token: Option<String>) -> Vec<Signal> {
        let Some(x) = self.items.iter().find(|x| x.id == id) else { return Vec::new() };
        let resident = x.n.resident;
        let mut out: Vec<Signal> = token.map(|t| Signal::Token(id, t)).into_iter().collect();
        out.push(Signal::Action(id, key.to_string()));
        if !resident {
            out.extend(self.close(id, DISMISSED).unwrap_or_default());
        }
        out
    }

    /// Takes the bubble off screen; the notification stays in the panel.
    pub fn hide(&mut self, id: u32) {
        if let Some(x) = self.items.iter_mut().find(|x| x.id == id) {
            x.shown = false;
        }
    }

    /// Hides bubbles whose time is up, except `held` (the hovered one), which gets `HOLD` more.
    /// Transient notifications go entirely.
    pub fn expire(&mut self, now: Instant, held: Option<u32>) -> Vec<Signal> {
        let mut gone = Vec::new();
        for x in self.items.iter_mut().filter(|x| x.shown) {
            match x.until {
                Some(t) if t <= now && held == Some(x.id) => x.until = Some(now + HOLD),
                Some(t) if t <= now => {
                    x.shown = false;
                    if x.n.transient {
                        gone.push(x.id);
                    }
                }
                _ => {}
            }
        }
        gone.into_iter().flat_map(|id| self.close(id, EXPIRED).unwrap_or_default()).collect()
    }

    /// When `expire` next has work.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.items.iter().filter(|x| x.shown).filter_map(|x| x.until).min()
    }

    /// Bubbles to draw, newest first.
    pub fn bubbles(&self) -> impl Iterator<Item = &Notification> {
        self.items.iter().rev().filter(|x| x.shown)
    }

    pub fn clear(&mut self) -> Vec<Signal> {
        self.items.drain(..).map(|x| Signal::Closed(x.id, DISMISSED)).collect()
    }

    pub fn set_panel(&mut self, open: bool) {
        self.panel = open;
        if open {
            self.items.iter_mut().for_each(|x| x.shown = false);
        }
    }

    pub fn state(&self) -> (u32, bool) {
        (self.items.len() as u32, self.dnd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inc(summary: &str) -> Incoming {
        Incoming { summary: summary.into(), expire_ms: -1, urgency: 1, ..Default::default() }
    }

    #[test]
    fn ids_start_at_one_and_replace_keeps_id() {
        let (mut s, now) = (Store::default(), Instant::now());
        let (a, _) = s.notify(inc("a"), 0, now, 0);
        let (b, _) = s.notify(inc("b"), 0, now, 0);
        assert_eq!((a, b), (1, 2));
        let (r, sig) = s.notify(inc("a2"), a, now, 0);
        assert_eq!((r, sig), (a, vec![]));
        assert_eq!(s.items[0].n.summary, "a2");
        // An unknown replaces_id makes a new notification.
        assert_eq!(s.notify(inc("c"), 99, now, 0).0, 3);
    }

    #[test]
    fn timeouts_follow_urgency_and_expire_ms() {
        let t = |urgency, expire_ms| Incoming { urgency, expire_ms, ..Default::default() }.timeout();
        assert_eq!(t(0, -1), Some(LOW_TIMEOUT));
        assert_eq!(t(1, -1), Some(NORMAL_TIMEOUT));
        assert_eq!(t(2, -1), None);
        assert_eq!(t(2, 500), None);
        assert_eq!(t(1, 0), None);
        assert_eq!(t(1, 1500), Some(Duration::from_millis(1500)));
    }

    #[test]
    fn expiry_hides_bubble_but_keeps_it_unless_transient() {
        let (mut s, now) = (Store::default(), Instant::now());
        let (a, _) = s.notify(inc("a"), 0, now, 0);
        let (b, _) = s.notify(Incoming { transient: true, ..inc("b") }, 0, now, 0);
        assert_eq!(s.next_deadline(), Some(now + NORMAL_TIMEOUT));
        let later = now + NORMAL_TIMEOUT;
        assert_eq!(s.expire(later, None), vec![Signal::Closed(b, EXPIRED)]);
        assert_eq!(s.items.len(), 1);
        assert!(!s.items[0].shown && s.items[0].id == a);
        assert_eq!(s.next_deadline(), None);
    }

    #[test]
    fn hovered_bubble_is_held() {
        let (mut s, now) = (Store::default(), Instant::now());
        let (a, _) = s.notify(inc("a"), 0, now, 0);
        let later = now + NORMAL_TIMEOUT;
        assert!(s.expire(later, Some(a)).is_empty());
        assert!(s.items[0].shown);
        assert_eq!(s.next_deadline(), Some(later + HOLD));
    }

    #[test]
    fn dnd_and_panel_suppress_bubbles_but_not_critical() {
        let (mut s, now) = (Store::default(), Instant::now());
        s.dnd = true;
        s.notify(inc("quiet"), 0, now, 0);
        s.notify(Incoming { urgency: CRITICAL, ..inc("loud") }, 0, now, 0);
        assert_eq!(s.bubbles().map(|x| x.n.summary.as_str()).collect::<Vec<_>>(), ["loud"]);
        s.set_panel(true);
        assert_eq!(s.bubbles().count(), 0);
        s.dnd = false;
        s.notify(inc("while open"), 0, now, 0);
        assert_eq!(s.bubbles().count(), 0);
    }

    #[test]
    fn invoke_sends_token_then_action_then_closes() {
        let (mut s, now) = (Store::default(), Instant::now());
        let (a, _) = s.notify(inc("a"), 0, now, 0);
        let sig = s.invoke(a, "default", Some("tok".into()));
        assert_eq!(sig, vec![Signal::Token(a, "tok".into()), Signal::Action(a, "default".into()), Signal::Closed(a, DISMISSED)]);
        assert!(s.items.is_empty());
        let (b, _) = s.notify(Incoming { resident: true, ..inc("b") }, 0, now, 0);
        assert_eq!(s.invoke(b, "x", None), vec![Signal::Action(b, "x".into())]);
        assert_eq!(s.items.len(), 1);
        assert!(s.invoke(999, "x", None).is_empty());
    }

    #[test]
    fn close_unknown_is_none_and_cap_drops_oldest() {
        let (mut s, now) = (Store::default(), Instant::now());
        assert!(s.close(5, CLOSED_BY_CALL).is_none());
        for i in 0..MAX_KEPT {
            s.notify(inc(&i.to_string()), 0, now, 0);
        }
        let (_, sig) = s.notify(inc("one more"), 0, now, 0);
        assert_eq!(sig, vec![Signal::Closed(1, UNDEFINED)]);
        assert_eq!(s.items.len(), MAX_KEPT);
        assert_eq!(s.clear().len(), MAX_KEPT);
        assert_eq!(s.state(), (0, false));
    }
}
