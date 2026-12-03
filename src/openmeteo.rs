use crate::forecast::{AqiHour, Current, Day, Forecast, Hour, Place, Quarter};
use crate::place::Candidate;
use serde::Deserialize;

pub const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
pub const GEOCODE_URL: &str = "https://geocoding-api.open-meteo.com/v1/search";

pub fn forecast_query(p: &Place) -> Vec<(&'static str, String)> {
    vec![
        ("latitude", p.lat.to_string()),
        ("longitude", p.lon.to_string()),
        ("current", "temperature_2m,precipitation,weather_code,is_day,apparent_temperature,relative_humidity_2m,wind_speed_10m,wind_gusts_10m,uv_index".into()),
        ("hourly", "temperature_2m,precipitation_probability,precipitation,weather_code,is_day,apparent_temperature,relative_humidity_2m,wind_speed_10m,wind_gusts_10m,uv_index".into()),
        ("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,precipitation_sum,sunrise,sunset,wind_speed_10m_max,wind_gusts_10m_max,uv_index_max".into()),
        ("minutely_15", "weather_code,precipitation".into()),
        ("wind_speed_unit", "mph".into()),
        ("past_days", "1".into()),
        ("forecast_minutely_15", "64".into()),
        ("temperature_unit", "fahrenheit".into()),
        ("precipitation_unit", "inch".into()),
        ("timezone", "auto".into()),
        ("forecast_days", "7".into()),
    ]
}

pub const AQI_URL: &str = "https://air-quality-api.open-meteo.com/v1/air-quality";

pub fn aqi_query(p: &Place) -> Vec<(&'static str, String)> {
    vec![
        ("latitude", p.lat.to_string()),
        ("longitude", p.lon.to_string()),
        ("current", "us_aqi".into()),
        ("hourly", "us_aqi".into()),
        ("timezone", "auto".into()),
        ("forecast_days", "5".into()),
    ]
}

#[derive(Deserialize, Default)]
struct RawAqi {
    #[serde(default)]
    current: RawAqiCurrent,
    #[serde(default)]
    hourly: RawAqiHourly,
}

#[derive(Deserialize, Default)]
struct RawAqiCurrent {
    us_aqi: Option<f64>,
}

#[derive(Deserialize, Default)]
struct RawAqiHourly {
    #[serde(default)]
    time: Vec<String>,
    #[serde(default)]
    us_aqi: Vec<Option<f64>>,
}

pub fn parse_aqi(json: &str) -> Result<(Option<u16>, Vec<AqiHour>), String> {
    let r: RawAqi = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let clamp = |v: f64| v.round().clamp(0.0, u16::MAX as f64) as u16;
    let hours = r
        .hourly
        .time
        .into_iter()
        .zip(r.hourly.us_aqi)
        .filter_map(|(time, v)| {
            v.map(|v| AqiHour {
                time,
                aqi: clamp(v),
            })
        })
        .collect();
    Ok((r.current.us_aqi.map(clamp), hours))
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
                osm: format!("geonames/{}", p.id),
                county: String::new(),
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
    #[serde(default)]
    precipitation: Col,
}

#[derive(Deserialize)]
struct RawCurrent {
    time: String,
    temperature_2m: Option<f32>,
    precipitation: Option<f32>,
    weather_code: Option<f32>,
    is_day: Option<f32>,
    #[serde(default)]
    apparent_temperature: Option<f32>,
    #[serde(default)]
    relative_humidity_2m: Option<f32>,
    #[serde(default)]
    wind_speed_10m: Option<f32>,
    #[serde(default)]
    wind_gusts_10m: Option<f32>,
    #[serde(default)]
    uv_index: Option<f32>,
}

#[derive(Deserialize)]
struct RawHourly {
    time: Vec<String>,
    temperature_2m: Col,
    precipitation_probability: Col,
    precipitation: Col,
    weather_code: Col,
    is_day: Col,
    #[serde(default)]
    apparent_temperature: Col,
    #[serde(default)]
    relative_humidity_2m: Col,
    #[serde(default)]
    wind_speed_10m: Col,
    #[serde(default)]
    wind_gusts_10m: Col,
    #[serde(default)]
    uv_index: Col,
}

#[derive(Deserialize)]
struct RawDaily {
    time: Vec<String>,
    weather_code: Col,
    temperature_2m_max: Col,
    temperature_2m_min: Col,
    precipitation_probability_max: Col,
    precipitation_sum: Col,
    #[serde(default)]
    sunrise: Vec<Option<String>>,
    #[serde(default)]
    sunset: Vec<Option<String>>,
    #[serde(default)]
    wind_speed_10m_max: Col,
    #[serde(default)]
    wind_gusts_10m_max: Col,
    #[serde(default)]
    uv_index_max: Col,
}

fn n(v: Option<f32>) -> f32 {
    v.unwrap_or(0.0)
}

// `as u8` saturates, so out-of-range values cannot panic.
fn u(v: Option<f32>) -> u8 {
    n(v) as u8
}

fn at(c: &Col, i: usize) -> Option<f32> {
    c.get(i).copied().flatten()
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
        aqi: None,
        aqi_hourly: vec![],
        place,
        fetched,
        utc_offset_seconds: r.utc_offset_seconds,
        current: Current {
            time: c.time,
            temp: n(c.temperature_2m),
            precip: n(c.precipitation),
            code: u(c.weather_code),
            is_day: c.is_day == Some(1.0),
            feels: n(c.apparent_temperature),
            humidity: u(c.relative_humidity_2m),
            wind: n(c.wind_speed_10m),
            gusts: n(c.wind_gusts_10m),
            uv: n(c.uv_index),
        },
        hourly: (0..hn)
            .map(|i| Hour {
                time: h.time[i].clone(),
                temp: n(at(&h.temperature_2m, i)),
                precip_prob: u(at(&h.precipitation_probability, i)),
                precip: n(at(&h.precipitation, i)),
                code: u(at(&h.weather_code, i)),
                is_day: at(&h.is_day, i) == Some(1.0),
                feels: n(at(&h.apparent_temperature, i)),
                humidity: u(at(&h.relative_humidity_2m, i)),
                wind: n(at(&h.wind_speed_10m, i)),
                gusts: n(at(&h.wind_gusts_10m, i)),
                uv: n(at(&h.uv_index, i)),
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
                sunrise: d.sunrise.get(i).cloned().flatten().unwrap_or_default(),
                sunset: d.sunset.get(i).cloned().flatten().unwrap_or_default(),
                wind_max: n(at(&d.wind_speed_10m_max, i)),
                gust_max: n(at(&d.wind_gusts_10m_max, i)),
                uv_max: n(at(&d.uv_index_max, i)),
            })
            .collect(),
        quarters: r
            .minutely_15
            .map(|q| {
                q.time
                    .into_iter()
                    .zip(q.weather_code)
                    .enumerate()
                    .filter_map(|(i, (time, code))| {
                        code.map(|c| Quarter {
                            time,
                            code: c as u8,
                            precip: n(at(&q.precipitation, i)),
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

    #[test]
    fn parse_aqi_reads_current_and_hourly() {
        let j = r#"{"current":{"us_aqi":42},"hourly":{"time":["2026-12-02T00:00","2026-12-02T01:00"],"us_aqi":[40,null]}}"#;
        let (c, h) = parse_aqi(j).unwrap();
        assert_eq!(c, Some(42));
        assert_eq!(
            h,
            vec![AqiHour {
                time: "2026-12-02T00:00".into(),
                aqi: 40
            }]
        );
    }

    #[test]
    fn parse_aqi_rejects_junk() {
        assert!(parse_aqi("<html>").is_err());
        assert_eq!(parse_aqi("{}"), Ok((None, vec![])));
    }

    #[test]
    fn aqi_query_fields() {
        let q = aqi_query(&portland());
        for kv in [
            ("current", "us_aqi"),
            ("hourly", "us_aqi"),
            ("forecast_days", "5"),
        ] {
            assert!(q.contains(&(kv.0, kv.1.to_string())), "{kv:?}");
        }
    }
    const FIXTURE: &str = include_str!("../tests/fixtures/forecast.json");
    fn portland() -> Place {
        Place {
            osm: "geonames/5746545".into(),
            county: String::new(),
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
        assert!(
            forecast_query(&portland())
                .iter()
                .any(|(k, _)| *k == "minutely_15")
        );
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
    #[test]
    fn query_has_new_fields() {
        let q = forecast_query(&portland());
        for kv in [
            ("wind_speed_unit", "mph"),
            ("past_days", "1"),
            ("minutely_15", "weather_code,precipitation"),
        ] {
            assert!(q.contains(&(kv.0, kv.1.into())), "{kv:?}");
        }
        let get = |k: &str| q.iter().find(|(n, _)| *n == k).unwrap().1.clone();
        assert!(get("current").contains("apparent_temperature"));
        assert!(get("hourly").contains("uv_index"));
        assert!(get("daily").contains("uv_index_max"));
        assert!(get("daily").contains("sunrise"));
    }
    #[test]
    fn parses_new_fields() {
        let mut v: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
        let c = &mut v["current"];
        c["apparent_temperature"] = 31.4.into();
        c["relative_humidity_2m"] = 89.into();
        c["wind_speed_10m"] = 12.2.into();
        c["wind_gusts_10m"] = 25.0.into();
        c["uv_index"] = 1.2.into();
        let hn = v["hourly"]["time"].as_array().unwrap().len();
        let col = |x: f64| serde_json::Value::Array(vec![x.into(); hn]);
        v["hourly"]["apparent_temperature"] = col(31.4);
        v["hourly"]["relative_humidity_2m"] = col(89.0);
        v["hourly"]["wind_speed_10m"] = col(12.2);
        v["hourly"]["wind_gusts_10m"] = col(25.0);
        v["hourly"]["uv_index"] = col(1.2);
        let dn = v["daily"]["time"].as_array().unwrap().len();
        let dcol = |x: serde_json::Value| serde_json::Value::Array(vec![x; dn]);
        v["daily"]["sunrise"] = dcol("2026-12-02T07:30".into());
        v["daily"]["sunset"] = dcol("2026-12-02T16:30".into());
        v["daily"]["wind_speed_10m_max"] = dcol(20.5.into());
        v["daily"]["wind_gusts_10m_max"] = dcol(35.5.into());
        v["daily"]["uv_index_max"] = dcol(2.5.into());
        let qn = v["minutely_15"]["time"].as_array().unwrap().len();
        v["minutely_15"]["precipitation"] = serde_json::Value::Array(vec![0.25.into(); qn]);
        let f = parse_forecast(&v.to_string(), portland(), 0).unwrap();
        assert_eq!(
            (
                f.current.feels,
                f.current.humidity,
                f.current.wind,
                f.current.gusts,
                f.current.uv
            ),
            (31.4, 89, 12.2, 25.0, 1.2)
        );
        let h = &f.hourly[0];
        assert_eq!(
            (h.feels, h.humidity, h.wind, h.gusts, h.uv),
            (31.4, 89, 12.2, 25.0, 1.2)
        );
        let d = &f.daily[0];
        assert_eq!(
            (d.sunrise.as_str(), d.sunset.as_str()),
            ("2026-12-02T07:30", "2026-12-02T16:30")
        );
        assert_eq!((d.wind_max, d.gust_max, d.uv_max), (20.5, 35.5, 2.5));
        assert_eq!(f.quarters[0].precip, 0.25);
    }
    #[test]
    fn missing_new_columns_default() {
        let f = parse_forecast(FIXTURE, portland(), 0).unwrap();
        assert_eq!(f.hourly[0].wind, 0.0);
        assert_eq!(f.daily[0].sunrise, "");
        assert_eq!(f.quarters[0].precip, 0.0);
    }
}
