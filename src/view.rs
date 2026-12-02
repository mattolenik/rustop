//! Pure helpers the widget uses to pick hours/day tiles, judge staleness and format labels.
use crate::clock::{local_now, short_weekday};
use crate::forecast::{Day, Forecast, Hour};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{civil_from_days, days_from_civil};
    use crate::forecast::{Current, Place};

    fn fc() -> Forecast {
        let base = days_from_civil(2026, 12, 2);
        let date = |i: i64| {
            let (y, m, d) = civil_from_days(base + i);
            format!("{y:04}-{m:02}-{d:02}")
        };
        Forecast {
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
            },
            hourly: (0..168)
                .map(|i| Hour {
                    time: format!("{}T{:02}:00", date(i / 24), i % 24),
                    temp: 0.0,
                    precip_prob: 0,
                    precip: 0.0,
                    code: 0,
                    is_day: true,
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
                })
                .collect(),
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
}
