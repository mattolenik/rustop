//! Pure helpers the widget uses to pick hours/day tiles, judge staleness and format labels.
use crate::clock::{local_now, short_weekday};
use crate::forecast::{Day, Forecast, Hour};
use crate::wmo::precip_kind;

pub fn hours_for<'a>(f: &'a Forecast, date: &str, from_hour: Option<u8>) -> Vec<&'a Hour> {
    f.hourly
        .iter()
        .filter(|h| h.time.starts_with(date))
        .filter(|h| match from_hour {
            None => true,
            Some(from) => h
                .time
                .get(11..13)
                .and_then(|s| s.parse::<u8>().ok())
                .is_some_and(|hr| hr >= from),
        })
        .collect()
}

pub fn tiles<'a>(f: &'a Forecast, today: &str) -> Vec<&'a Day> {
    f.daily
        .iter()
        .filter(|d| d.date.as_str() >= today)
        .take(7)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staleness {
    Fresh,
    Old,
    Gone,
}

pub fn staleness(age_secs: i64) -> Staleness {
    match age_secs {
        ..3600 => Staleness::Fresh,
        3600..21600 => Staleness::Old,
        _ => Staleness::Gone,
    }
}

pub fn updated_label(fetched: i64, offset_secs: i32, now_utc: i64) -> String {
    let at = local_now(fetched, offset_secs);
    let time = format!("{:02}:{:02}", at.hour, at.minute);
    if at.date == local_now(now_utc, offset_secs).date {
        format!("updated {time}")
    } else {
        format!("updated {} {time}", short_weekday(&at.date))
    }
}

pub fn temp(t: f32) -> String {
    let r = t.round();
    format!("{}°", if r == 0.0 { 0.0 } else { r })
}

pub fn inches(p: f32) -> String {
    format!("{p:.2} in")
}

const LAST_HOUR: f32 = 23.0;

/// Hour of day (0.0..=23.0) under `x` on a plot spanning `left..left+width`.
pub fn hour_frac_at_x(x: f32, left: f32, width: f32) -> f32 {
    if width <= 0.0 {
        return 0.0;
    }
    ((x - left) / width * LAST_HOUR).clamp(0.0, LAST_HOUR)
}

/// Inverse of `hour_frac_at_x`.
pub fn x_at_hour_frac(h: f32, left: f32, width: f32) -> f32 {
    left + h.clamp(0.0, LAST_HOUR) / LAST_HOUR * width
}

/// The forecast at a moment between hourly points.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub time: String,
    pub temp: f32,
    pub precip_prob: f32,
    pub code: u8,
    pub is_day: bool,
}

/// Chance and temperature interpolated linearly between the bracketing hours,
/// conditions from the nearest hour (the later one at exactly :30). Outside the
/// hours present, the first/last hour's values hold.
pub fn sample(hours: &[&Hour], h: f32) -> Option<Sample> {
    let pts: Vec<(f32, &Hour)> = hours
        .iter()
        .filter_map(|x| Some((x.time.get(11..13)?.parse::<u8>().ok()? as f32, *x)))
        .collect();
    let h = h.clamp(0.0, LAST_HOUR);
    let (first, last) = (pts.first()?, pts.last()?);
    let (a, b) = if h <= first.0 {
        (first, first)
    } else if h >= last.0 {
        (last, last)
    } else {
        let i = pts.iter().position(|p| p.0 > h)?;
        (&pts[i - 1], &pts[i])
    };
    let t = if b.0 > a.0 {
        (h - a.0) / (b.0 - a.0)
    } else {
        0.0
    };
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    let near = if t >= 0.5 { b.1 } else { a.1 };
    let mins = (h * 60.0).round() as u32;
    Some(Sample {
        time: format!("{:02}:{:02}", mins / 60, mins % 60),
        temp: lerp(a.1.temp, b.1.temp),
        precip_prob: lerp(f32::from(a.1.precip_prob), f32::from(b.1.precip_prob)),
        code: near.code,
        is_day: near.is_day,
    })
}

/// "Rain 16% now" for a code that forecasts precipitation; None when it's dry.
pub fn chance_text(code: u8, prob: f32, when: &str) -> Option<String> {
    precip_kind(code).map(|k| format!("{k} {:.0}% {when}", prob))
}

/// The hour with the highest chance among hours that forecast precipitation
/// (the earliest on ties); None if the day is dry.
pub fn peak<'a>(hours: &[&'a Hour]) -> Option<&'a Hour> {
    hours
        .iter()
        .copied()
        .filter(|h| precip_kind(h.code).is_some())
        .fold(None, |best: Option<&Hour>, h| match best {
            Some(b) if b.precip_prob >= h.precip_prob => Some(b),
            _ => Some(h),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{civil_from_days, days_from_civil};
    use crate::forecast::{Current, Place};

    fn hr(hour: u8, temp: f32, prob: u8, code: u8) -> Hour {
        Hour {
            time: format!("2026-12-03T{hour:02}:00"),
            temp,
            precip_prob: prob,
            precip: 0.0,
            code,
            is_day: true,
            ..Default::default()
        }
    }

    #[test]
    fn chance_text_only_for_precipitation() {
        assert_eq!(
            chance_text(61, 15.6, "now").as_deref(),
            Some("Rain 16% now")
        );
        assert_eq!(
            chance_text(71, 40.0, "at 12:34").as_deref(),
            Some("Snow 40% at 12:34")
        );
        assert_eq!(chance_text(3, 40.0, "now"), None);
    }

    #[test]
    fn peak_is_wettest_precip_hour() {
        let (a, b, c, d) = (
            hr(1, 0.0, 90, 3),
            hr(2, 0.0, 40, 61),
            hr(3, 0.0, 70, 61),
            hr(4, 0.0, 70, 63),
        );
        assert_eq!(
            peak(&[&a, &b, &c, &d]).map(|h| h.time.as_str()),
            Some("2026-12-03T03:00")
        );
        assert_eq!(peak(&[&a]), None);
        assert_eq!(peak(&[]), None);
    }

    #[test]
    fn x_maps_clamp() {
        assert_eq!(hour_frac_at_x(100.0, 100.0, 460.0), 0.0);
        assert_eq!(hour_frac_at_x(560.0, 100.0, 460.0), 23.0);
        assert_eq!(hour_frac_at_x(-5.0, 100.0, 460.0), 0.0);
        assert_eq!(hour_frac_at_x(999.0, 100.0, 460.0), 23.0);
        assert_eq!(hour_frac_at_x(300.0, 100.0, 0.0), 0.0);
        assert!((x_at_hour_frac(11.5, 100.0, 460.0) - 330.0).abs() < 1e-3);
        assert!((x_at_hour_frac(40.0, 100.0, 460.0) - 560.0).abs() < 1e-3);
    }

    #[test]
    fn sample_interpolates() {
        let (a, b) = (hr(14, 40.0, 20, 3), hr(15, 50.0, 60, 61));
        let hs = [&a, &b];
        let s = sample(&hs, 14.25).unwrap();
        assert_eq!(s.time, "14:15");
        assert!((s.temp - 42.5).abs() < 1e-3);
        assert!((s.precip_prob - 30.0).abs() < 1e-3);
        assert_eq!(s.code, 3);
        assert_eq!(sample(&hs, 14.5).unwrap().code, 61);
    }

    #[test]
    fn sample_partial_day() {
        let (a, b, c) = (hr(10, 30.0, 5, 1), hr(11, 31.0, 6, 2), hr(12, 32.0, 7, 3));
        let hs = [&a, &b, &c];
        let early = sample(&hs, 2.0).unwrap();
        assert_eq!(
            (
                early.time.as_str(),
                early.temp,
                early.precip_prob,
                early.code
            ),
            ("02:00", 30.0, 5.0, 1)
        );
        let late = sample(&hs, 20.0).unwrap();
        assert_eq!(
            (late.time.as_str(), late.temp, late.precip_prob, late.code),
            ("20:00", 32.0, 7.0, 3)
        );
    }

    #[test]
    fn sample_skips_malformed_and_empty() {
        assert_eq!(sample(&[], 5.0), None);
        let bad = Hour {
            time: "junk".into(),
            ..hr(0, 0.0, 0, 0)
        };
        assert_eq!(sample(&[&bad], 5.0), None);
        let ok = hr(9, 1.0, 2, 3);
        assert_eq!(sample(&[&bad, &ok], 9.0).unwrap().temp, 1.0);
    }

    #[test]
    fn sample_time_rounds_to_minute() {
        let (a, b) = (hr(22, 0.0, 0, 0), hr(23, 0.0, 0, 0));
        assert_eq!(sample(&[&a, &b], 22.9999).unwrap().time, "23:00");
        assert_eq!(sample(&[&a, &b], 23.0).unwrap().time, "23:00");
    }

    fn fc() -> Forecast {
        let base = days_from_civil(2026, 12, 2);
        let date = |i: i64| {
            let (y, m, d) = civil_from_days(base + i);
            format!("{y:04}-{m:02}-{d:02}")
        };
        Forecast {
            aqi: None,
            aqi_hourly: vec![],
            place: Place {
                id: 1,
                name: "X".into(),
                admin1: "Y".into(),
                country_code: "US".into(),
                lat: 0.0,
                lon: 0.0,
            },
            fetched: 0,
            utc_offset_seconds: 0,
            current: Current {
                time: String::new(),
                temp: 0.0,
                precip: 0.0,
                code: 0,
                is_day: true,
                ..Default::default()
            },
            hourly: (0..168)
                .map(|i| Hour {
                    time: format!("{}T{:02}:00", date(i / 24), i % 24),
                    temp: 0.0,
                    precip_prob: 0,
                    precip: 0.0,
                    code: 0,
                    is_day: true,
                    ..Default::default()
                })
                .collect(),
            daily: (0..7)
                .map(|i| Day {
                    date: date(i),
                    code: 0,
                    hi: 0.0,
                    lo: 0.0,
                    precip_prob: 0,
                    precip_sum: 0.0,
                    ..Default::default()
                })
                .collect(),
            quarters: vec![],
        }
    }

    #[test]
    fn rest_of_today() {
        let f = fc();
        let h = hours_for(&f, "2026-12-02", Some(22));
        assert_eq!(
            h.iter().map(|h| &h.time[11..13]).collect::<Vec<_>>(),
            ["22", "23"]
        );
    }
    #[test]
    fn whole_day() {
        assert_eq!(hours_for(&fc(), "2026-12-03", None).len(), 24);
    }
    #[test]
    fn short_time_is_skipped() {
        let mut f = fc();
        f.hourly[0].time = "2026-12-02".into();
        assert_eq!(hours_for(&f, "2026-12-02", Some(0)).len(), 23);
    }
    #[test]
    fn tiles_skip_past_days() {
        let f = fc();
        let t = tiles(&f, "2026-12-04");
        assert_eq!(t[0].date, "2026-12-04");
        assert_eq!(t.len(), 5);
    }
    #[test]
    fn staleness_thresholds() {
        assert!(matches!(staleness(3599), Staleness::Fresh));
        assert!(matches!(staleness(3600), Staleness::Old));
        assert!(matches!(staleness(21600), Staleness::Gone));
        assert!(matches!(staleness(-5), Staleness::Fresh));
    }
    #[test]
    fn updated_label_same_and_other_day() {
        let fetched = days_from_civil(2026, 12, 2) * 86400 + 7 * 3600 + 15 * 60;
        assert_eq!(
            updated_label(fetched, -8 * 3600, fetched + 60),
            "updated 23:15"
        );
        assert_eq!(
            updated_label(fetched, -8 * 3600, fetched + 86400),
            "updated Tue 23:15"
        );
    }
    #[test]
    fn temp_rounding() {
        assert_eq!(temp(40.6), "41°");
        assert_eq!(temp(-0.4), "0°");
    }
    #[test]
    fn inches_two_decimals() {
        assert_eq!(inches(0.02), "0.02 in");
    }

    #[test]
    fn past_day_ignored_by_tiles_and_hours() {
        let mut f = fc();
        f.daily.insert(
            0,
            Day {
                date: "2026-12-01".into(),
                ..Default::default()
            },
        );
        f.hourly.insert(
            0,
            Hour {
                time: "2026-12-01T23:00".into(),
                ..Default::default()
            },
        );
        assert_eq!(tiles(&f, "2026-12-02")[0].date, "2026-12-02");
        assert!(
            hours_for(&f, "2026-12-02", None)
                .iter()
                .all(|h| !h.time.starts_with("2026-12-01"))
        );
    }
}
