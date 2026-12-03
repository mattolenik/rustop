use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub osm: String,
    pub name: String,
    pub admin1: String,
    pub country_code: String,
    pub lat: f64,
    pub lon: f64,
    /// Only for telling same-named places apart in the picker list.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub county: String,
}

impl Place {
    pub fn label(&self) -> String {
        [&self.name, &self.admin1, &self.country_code]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Current {
    pub time: String,
    pub temp: f32,
    pub precip: f32,
    pub code: u8,
    pub is_day: bool,
    #[serde(default)]
    pub feels: f32,
    #[serde(default)]
    pub humidity: u8,
    #[serde(default)]
    pub wind: f32,
    #[serde(default)]
    pub gusts: f32,
    #[serde(default)]
    pub uv: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    pub time: String,
    pub temp: f32,
    pub precip_prob: u8,
    pub precip: f32,
    pub code: u8,
    pub is_day: bool,
    #[serde(default)]
    pub feels: f32,
    #[serde(default)]
    pub humidity: u8,
    #[serde(default)]
    pub wind: f32,
    #[serde(default)]
    pub gusts: f32,
    #[serde(default)]
    pub uv: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub date: String,
    pub code: u8,
    pub hi: f32,
    pub lo: f32,
    pub precip_prob: u8,
    pub precip_sum: f32,
    /// "YYYY-MM-DDTHH:MM" or "" when unknown.
    #[serde(default)]
    pub sunrise: String,
    #[serde(default)]
    pub sunset: String,
    #[serde(default)]
    pub wind_max: f32,
    #[serde(default)]
    pub gust_max: f32,
    #[serde(default)]
    pub uv_max: f32,
}

/// One 15-minute weather-code slot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Quarter {
    pub time: String,
    pub code: u8,
    /// Inches in this 15-minute slot.
    #[serde(default)]
    pub precip: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AqiHour {
    pub time: String,
    pub aqi: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    pub place: Place,
    pub fetched: i64,
    pub utc_offset_seconds: i32,
    pub current: Current,
    pub hourly: Vec<Hour>,
    pub daily: Vec<Day>,
    #[serde(default)]
    pub quarters: Vec<Quarter>,
    #[serde(default)]
    pub aqi: Option<u16>,
    #[serde(default)]
    pub aqi_hourly: Vec<AqiHour>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn place_json_round_trip_without_county() {
        let mut p = Place {
            osm: "node/1".into(),
            name: "X".into(),
            admin1: String::new(),
            country_code: "US".into(),
            lat: 0.0,
            lon: 0.0,
            county: String::new(),
        };
        let j = serde_json::to_string(&p).unwrap();
        assert!(!j.contains("county"));
        assert_eq!(serde_json::from_str::<Place>(&j).unwrap(), p);
        p.county = "K".into();
        assert!(
            serde_json::to_string(&p)
                .unwrap()
                .contains("\"county\":\"K\"")
        );
    }
    #[test]
    fn old_forecast_json_parses() {
        let fx = include_str!("../tests/fixtures/forecast.json");
        let place = Place {
            osm: "node/1".into(),
            county: String::new(),
            name: "X".into(),
            admin1: String::new(),
            country_code: "US".into(),
            lat: 0.0,
            lon: 0.0,
        };
        let f = crate::openmeteo::parse_forecast(fx, place, 0).unwrap();
        let mut v = serde_json::to_value(&f).unwrap();
        let strip = |o: &mut serde_json::Value, keys: &[&str]| {
            for k in keys {
                o.as_object_mut().unwrap().remove(*k);
            }
        };
        let hc = ["feels", "humidity", "wind", "gusts", "uv"];
        strip(&mut v["current"], &hc);
        for h in v["hourly"].as_array_mut().unwrap() {
            strip(h, &hc);
        }
        for d in v["daily"].as_array_mut().unwrap() {
            strip(d, &["sunrise", "sunset", "wind_max", "gust_max", "uv_max"]);
        }
        for q in v["quarters"].as_array_mut().unwrap() {
            strip(q, &["precip"]);
        }
        strip(&mut v, &["aqi", "aqi_hourly"]);
        assert!(serde_json::from_value::<Forecast>(v).is_ok());
    }
}
