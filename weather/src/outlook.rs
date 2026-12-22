use crate::clock::{days_from_civil, parse_date};
use crate::forecast::Quarter;
use crate::wmo::status_label;
use serde::{Deserialize, Serialize};

const SLOT: i64 = 900;
const HORIZON: i64 = 43200;
/// Warn when precipitation is due within this many seconds.
pub const WARN_WITHIN: i64 = 1800;
/// Beyond this a warned spell counts as gone, so the next one warns again.
const REARM_BEYOND: i64 = 7200;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    #[serde(rename = "for")]
    For,
    #[serde(rename = "in")]
    In,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outlook {
    pub kind: Kind,
    pub status: String,
    pub at: i64,
}

/// "YYYY-MM-DDTHH:MM" place-local to unix seconds.
pub fn slot_start(time: &str, offset_secs: i32) -> Option<i64> {
    let (y, m, d) = parse_date(time)?;
    let h: i64 = time.get(11..13)?.parse().ok()?;
    let min: i64 = time.get(14..16)?.parse().ok()?;
    Some(days_from_civil(y, m, d) * 86400 + h * 3600 + min * 60 - i64::from(offset_secs))
}

pub fn compute(quarters: &[Quarter], offset_secs: i32, now: i64) -> Option<Outlook> {
    let slots: Vec<(i64, Option<&'static str>)> = quarters
        .iter()
        .filter_map(|q| Some((slot_start(&q.time, offset_secs)?, status_label(q.code))))
        .collect();
    if now >= slots.last()?.0 + SLOT {
        return None;
    }
    let cur = slots.iter().rposition(|s| s.0 <= now && now < s.0 + SLOT);
    if let Some((i, label)) = cur.and_then(|i| Some((i, slots[i].1?))) {
        let mut end = slots[i].0 + SLOT;
        for s in &slots[i + 1..] {
            if s.0 != end || s.1 != Some(label) {
                break;
            }
            end += SLOT;
        }
        let (kind, at) = (Kind::For, end.min(now + HORIZON));
        return Some(Outlook {
            kind,
            status: label.into(),
            at,
        });
    }
    slots
        .iter()
        .find(|s| s.1.is_some() && s.0 > now && s.0 < now + HORIZON)
        .map(|s| Outlook {
            kind: Kind::In,
            status: s.1.unwrap().into(),
            at: s.0,
        })
}

/// "Light rain in 20 min": minutes rounded to 5, at least 5.
pub fn warning_text(o: &Outlook, now: i64) -> String {
    let mins = ((o.at - now + 150) / 300 * 5).max(5);
    let mut c = o.status.chars();
    let head: String = c
        .next()
        .map(|f| f.to_uppercase().collect())
        .unwrap_or_default();
    format!("{head}{} in {mins} min", c.as_str())
}

/// Rule A: warn once per spell. Returns the text to send and the new `warned` flag.
pub fn next_warned(o: Option<&Outlook>, now: i64, warned: bool) -> (Option<String>, bool) {
    match o {
        Some(o) if o.kind == Kind::In => {
            if !warned && o.at - now <= WARN_WITHIN {
                (Some(warning_text(o, now)), true)
            } else if o.at - now > REARM_BEYOND {
                (None, false)
            } else {
                (None, warned)
            }
        }
        _ => (None, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_start_applies_offset_sign() {
        let utc = slot_start("2026-12-03T10:00", 0).unwrap();
        assert_eq!(slot_start("2026-12-03T10:00", -28800), Some(utc + 28800));
    }
    fn base() -> i64 {
        days_from_civil(2026, 12, 3) * 86400
    }
    fn qs(start_min: i64, codes: &[u8]) -> Vec<Quarter> {
        codes
            .iter()
            .enumerate()
            .map(|(i, &code)| {
                let m = start_min + 15 * i as i64;
                let d = 3 + m / 1440;
                Quarter {
                    time: format!("2026-12-{d:02}T{:02}:{:02}", m % 1440 / 60, m % 60),
                    code,
                    ..Default::default()
                }
            })
            .collect()
    }
    fn at(min: i64) -> i64 {
        base() + min * 60
    }
    fn o(kind: Kind, s: &str, at: i64) -> Option<Outlook> {
        Some(Outlook {
            kind,
            status: s.into(),
            at,
        })
    }
    const T10: i64 = 600;
    #[test]
    fn raining_for_45_min() {
        let q = qs(T10, &[61, 61, 61, 3]);
        assert_eq!(
            compute(&q, 0, at(T10 + 5)),
            o(Kind::For, "light rain", at(T10 + 45))
        );
    }
    #[test]
    fn intensity_change_ends_run() {
        let q = qs(T10, &[61, 61, 63]);
        assert_eq!(
            compute(&q, 0, at(T10)),
            o(Kind::For, "light rain", at(T10 + 30))
        );
    }
    #[test]
    fn dry_then_rain_in() {
        let q = qs(T10, &[3, 3, 63]);
        assert_eq!(
            compute(&q, 0, at(T10 + 10)),
            o(Kind::In, "rain", at(T10 + 30))
        );
    }
    #[test]
    fn dry_beyond_12h_is_none() {
        let mut codes = vec![3; 49];
        codes.push(61);
        assert_eq!(compute(&qs(T10, &codes), 0, at(T10)), None);
    }
    #[test]
    fn run_capped_at_12h() {
        let q = qs(T10, &[61; 60]);
        assert_eq!(
            compute(&q, 0, at(T10)),
            o(Kind::For, "light rain", at(T10) + 43200)
        );
    }
    #[test]
    fn run_until_data_ends() {
        let q = qs(T10, &[61, 61]);
        assert_eq!(
            compute(&q, 0, at(T10)),
            o(Kind::For, "light rain", at(T10 + 30))
        );
    }
    #[test]
    fn now_outside_slots() {
        let q = qs(T10, &[61, 61]);
        assert_eq!(
            compute(&q, 0, at(T10 - 20)),
            o(Kind::In, "light rain", at(T10))
        );
        assert_eq!(compute(&q, 0, at(T10 + 30)), None);
        assert_eq!(compute(&[], 0, at(T10)), None);
    }
    #[test]
    fn wire_format() {
        let j = serde_json::to_string(&Outlook {
            kind: Kind::For,
            status: "rain".into(),
            at: 5,
        });
        assert_eq!(j.unwrap(), r#"{"kind":"for","status":"rain","at":5}"#);
    }

    #[test]
    fn warning_text_rounds() {
        let w = |at| {
            warning_text(
                &Outlook {
                    kind: Kind::In,
                    status: "light rain".into(),
                    at,
                },
                1000,
            )
        };
        assert_eq!(w(1000 + 1190), "Light rain in 20 min");
        assert_eq!(w(1000 + 60), "Light rain in 5 min");
    }

    #[test]
    fn warned_once_per_spell() {
        let now = 1000;
        let o = |kind, d| Outlook {
            kind,
            status: "rain".into(),
            at: now + d,
        };
        let inn = |d| o(Kind::In, d);
        let (t, w) = next_warned(Some(&inn(1200)), now, false);
        assert_eq!((t.is_some(), w), (true, true));
        assert_eq!(next_warned(Some(&inn(1200)), now, true), (None, true));
        assert_eq!(next_warned(Some(&inn(900)), now, true), (None, true));
        assert_eq!(next_warned(Some(&inn(2400)), now, true), (None, true));
        assert_eq!(next_warned(Some(&inn(3600)), now, true), (None, true));
        assert_eq!(next_warned(Some(&inn(10800)), now, true), (None, false));
        assert_eq!(
            next_warned(Some(&o(Kind::For, 600)), now, true),
            (None, false)
        );
        assert_eq!(next_warned(None, now, true), (None, false));
        assert_eq!(next_warned(Some(&inn(2400)), now, false), (None, false));
    }
}
