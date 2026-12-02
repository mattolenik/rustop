use crate::forecast::{Current, Day, Forecast, Hour, Place, Quarter};
use crate::place::Candidate;
use serde::Deserialize;

pub const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
pub const GEOCODE_URL: &str = "https://geocoding-api.open-meteo.com/v1/search";

pub fn forecast_query(p: &Place) -> Vec<(&'static str, String)> {
    vec![
        ("latitude", p.lat.to_string()),
        ("longitude", p.lon.to_string()),
        ("current", "temperature_2m,precipitation,weather_code,is_day".into()),
        ("hourly", "temperature_2m,precipitation_probability,precipitation,weather_code,is_day".into()),
        ("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,precipitation_sum".into()),
        ("minutely_15", "weather_code".into()),
        ("forecast_minutely_15", "64".into()),
        ("temperature_unit", "fahrenheit".into()),
        ("precipitation_unit", "inch".into()),
        ("timezone", "auto".into()),
        ("forecast_days", "7".into()),
    ]
}

pub fn geocode_query(city: &str) -> Vec<(&'static str, String)> {
    vec![
        ("name", city.into()),
        ("count", "20".into()),
        ("language", "en".into()),
        ("format", "json".into()),
    ]
}

#[derive(Deserialize)]
struct RawGeocode {
    #[serde(default)]
    results: Vec<RawPlace>,
}

#[derive(Deserialize)]
struct RawPlace {
    id: u64,
    name: String,
    #[serde(default)]
    admin1: String,
    #[serde(default)]
    country_code: String,
    #[serde(default)]
    country: String,
    latitude: f64,
    longitude: f64,
}

pub fn parse_geocode(json: &str) -> Result<Vec<Candidate>, String> {
    let r: RawGeocode = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(r.results
        .into_iter()
        .map(|p| Candidate {
            place: Place {
                id: p.id,
                name: p.name,
                admin1: p.admin1,
                country_code: p.country_code,
                lat: p.latitude,
                lon: p.longitude,
            },
            country: p.country,
        })
        .collect())
}

// Open-Meteo sends numbers as floats or null; read all as Option<f32>.
type Col = Vec<Option<f32>>;

#[derive(Deserialize)]
struct Raw {
    utc_offset_seconds: i32,
    current: RawCurrent,
    hourly: RawHourly,
    daily: RawDaily,
    minutely_15: Option<RawMinutely15>,
}

#[derive(Deserialize)]
struct RawMinutely15 {
    time: Vec<String>,
    weather_code: Col,
}

#[derive(Deserialize)]
struct RawCurrent {
    time: String,
    temperature_2m: Option<f32>,
    precipitation: Option<f32>,
    weather_code: Option<f32>,
    is_day: Option<f32>,
}

#[derive(Deserialize)]
struct RawHourly {
    time: Vec<String>,
    temperature_2m: Col,
    precipitation_probability: Col,
    precipitation: Col,
    weather_code: Col,
    is_day: Col,
}

#[derive(Deserialize)]
struct RawDaily {
    time: Vec<String>,
    weather_code: Col,
    temperature_2m_max: Col,
    temperature_2m_min: Col,
    precipitation_probability_max: Col,
    precipitation_sum: Col,
}

fn n(v: Option<f32>) -> f32 {
    v.unwrap_or(0.0)
}

// `as u8` saturates, so out-of-range values cannot panic.
fn u(v: Option<f32>) -> u8 {
    n(v) as u8
}

fn at(c: &Col, i: usize) -> Option<f32> {
    c[i]
}

pub fn parse_forecast(json: &str, place: Place, fetched: i64) -> Result<Forecast, String> {
    let r: Raw = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let (c, h, d) = (r.current, r.hourly, r.daily);
    let hn = [
        h.time.len(),
        h.temperature_2m.len(),
        h.precipitation_probability.len(),
        h.precipitation.len(),
        h.weather_code.len(),
        h.is_day.len(),
    ]
    .into_iter()
    .min()
    .unwrap_or(0);
    let dn = [
        d.time.len(),
        d.weather_code.len(),
        d.temperature_2m_max.len(),
        d.temperature_2m_min.len(),
        d.precipitation_probability_max.len(),
        d.precipitation_sum.len(),
    ]
    .into_iter()
    .min()
    .unwrap_or(0);
    Ok(Forecast {
        place,
        fetched,
        utc_offset_seconds: r.utc_offset_seconds,
        current: Current {
            time: c.time,
            temp: n(c.temperature_2m),
            precip: n(c.precipitation),
            code: u(c.weather_code),
            is_day: c.is_day == Some(1.0),
        },
        hourly: (0..hn)
            .map(|i| Hour {
                time: h.time[i].clone(),
                temp: n(at(&h.temperature_2m, i)),
                precip_prob: u(at(&h.precipitation_probability, i)),
                precip: n(at(&h.precipitation, i)),
                code: u(at(&h.weather_code, i)),
                is_day: at(&h.is_day, i) == Some(1.0),
            })
            .collect(),
        daily: (0..dn)
            .map(|i| Day {
                date: d.time[i].clone(),
                code: u(at(&d.weather_code, i)),
                hi: n(at(&d.temperature_2m_max, i)),
                lo: n(at(&d.temperature_2m_min, i)),
                precip_prob: u(at(&d.precipitation_probability_max, i)),
                precip_sum: n(at(&d.precipitation_sum, i)),
            })
            .collect(),
        quarters: r
            .minutely_15
            .map(|q| {
                q.time
                    .into_iter()
                    .zip(q.weather_code)
                    .filter_map(|(time, code)| {
                        code.map(|c| Quarter {
                            time,
                            code: c as u8,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &str = include_str!("../tests/fixtures/forecast.json");
    fn portland() -> Place {
        Place {
            id: 5746545,
            name: "Portland".into(),
            admin1: "Oregon".into(),
            country_code: "US".into(),
            lat: 45.52345,
            lon: -122.67621,
        }
    }
    #[test]
    fn parses_fixture() {
        let f = parse_forecast(FIXTURE, portland(), 1_000).unwrap();
        assert_eq!((f.hourly.len(), f.daily.len(), f.fetched), (168, 7, 1_000));
        assert_eq!(f.utc_offset_seconds % 3600, 0);
        assert!(f.daily.iter().all(|d| d.hi >= d.lo));
        assert_eq!(f.hourly[0].time.len(), 16); // "YYYY-MM-DDTHH:MM"
    }
    #[test]
    fn nulls_become_zero() {
        let json = r#"{"utc_offset_seconds":0,"current":{"time":"2026-12-02T00:00","temperature_2m":null,"precipitation":null,"weather_code":3,"is_day":0},
          "hourly":{"time":["2026-12-02T00:00"],"temperature_2m":[1.0],"precipitation_probability":[null],"precipitation":[null],"weather_code":[3],"is_day":[0]},
          "daily":{"time":["2026-12-02"],"weather_code":[3],"temperature_2m_max":[2.0],"temperature_2m_min":[1.0],"precipitation_probability_max":[null],"precipitation_sum":[null]}}"#;
        let f = parse_forecast(json, portland(), 0).unwrap();
        assert_eq!(
            (
                f.hourly[0].precip_prob,
                f.daily[0].precip_prob,
                f.current.temp
            ),
            (0, 0, 0.0)
        );
    }
    #[test]
    fn parses_quarters() {
        let f = parse_forecast(FIXTURE, portland(), 0).unwrap();
        assert_eq!(f.quarters.len(), 64);
        assert_eq!(f.quarters[0].time.len(), 16);
    }
    #[test]
    fn missing_minutely_is_empty() {
        let json = r#"{"utc_offset_seconds":0,"current":{"time":"2026-12-02T00:00","temperature_2m":1.0,"precipitation":0.0,"weather_code":3,"is_day":0},
          "hourly":{"time":[],"temperature_2m":[],"precipitation_probability":[],"precipitation":[],"weather_code":[],"is_day":[]},
          "daily":{"time":[],"weather_code":[],"temperature_2m_max":[],"temperature_2m_min":[],"precipitation_probability_max":[],"precipitation_sum":[]}}"#;
        assert!(
            parse_forecast(json, portland(), 0)
                .unwrap()
                .quarters
                .is_empty()
        );
    }
    #[test]
    fn forecast_without_quarters_deserializes() {
        let f = parse_forecast(FIXTURE, portland(), 0).unwrap();
        let mut v = serde_json::to_value(&f).unwrap();
        v.as_object_mut().unwrap().remove("quarters");
        let g: Forecast = serde_json::from_value(v).unwrap();
        assert!(g.quarters.is_empty());
    }
    #[test]
    fn query_has_minutely() {
        assert!(forecast_query(&portland()).contains(&("minutely_15", "weather_code".into())));
    }
    #[test]
    fn garbage_is_err() {
        assert!(parse_forecast("{}", portland(), 0).is_err());
        assert!(parse_forecast("<html>", portland(), 0).is_err());
    }
    #[test]
    fn missing_admin1_is_empty() {
        let c = parse_geocode(r#"{"results":[{"id":1,"name":"X","country_code":"SG","country":"Singapore","latitude":1.0,"longitude":2.0}]}"#).unwrap();
        assert_eq!(c[0].place.admin1, "");
    }
    #[test]
    fn no_results_is_empty() {
        assert!(
            parse_geocode(r#"{"generationtime_ms":0.1}"#)
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn query_has_units() {
        let q = forecast_query(&portland());
        assert!(q.contains(&("temperature_unit", "fahrenheit".into())));
        assert!(q.contains(&("forecast_days", "7".into())));
    }
}
