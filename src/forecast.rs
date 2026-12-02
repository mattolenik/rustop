use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub id: u64,
    pub name: String,
    pub admin1: String,
    pub country_code: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Current {
    pub time: String,
    pub temp: f32,
    pub precip: f32,
    pub code: u8,
    pub is_day: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    pub time: String,
    pub temp: f32,
    pub precip_prob: u8,
    pub precip: f32,
    pub code: u8,
    pub is_day: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub date: String,
    pub code: u8,
    pub hi: f32,
    pub lo: f32,
    pub precip_prob: u8,
    pub precip_sum: f32,
}

/// One 15-minute weather-code slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quarter {
    pub time: String,
    pub code: u8,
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
}
