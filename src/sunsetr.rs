//! sunsetr as seen from outside: its event lines, config file and paths. No I/O beyond env vars.
use serde_json::Value;
use std::ops::RangeInclusive;
use std::path::PathBuf;

/// The night-light state from one `state_applied` event.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// Active preset; "default" when none.
    pub preset: String,
    pub period: String,
    pub temp: u32,
    pub target: Option<u32>,
    /// RFC 3339 time of the next period; absent in static mode.
    pub next: Option<String>,
}

pub fn parse_event(line: &str) -> Option<State> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v["event_type"] != "state_applied" {
        return None;
    }
    let kelvin = |k: &str| v[k].as_u64().and_then(|n| u32::try_from(n).ok());
    Some(State {
        preset: v["active_preset"].as_str()?.into(),
        period: v["period"].as_str()?.into(),
        temp: kelvin("current_temp")?,
        target: kelvin("target_temp"),
        next: v["next_period"].as_str().map(str::to_string),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Auto,
    On,
    Off,
}

impl Mode {
    /// The sunsetr preset behind the mode ("off" and "auto" are reserved names there).
    pub fn preset(self) -> &'static str {
        match self {
            Mode::Auto => "default",
            Mode::On => "warm",
            Mode::Off => "day",
        }
    }
}

pub fn mode(preset: &str) -> Option<Mode> {
    [Mode::Auto, Mode::On, Mode::Off].into_iter().find(|m| m.preset() == preset)
}

/// "HH:MM" out of an RFC 3339 time.
// shortcut: trusts sunsetr to print next_period in local time, parse the offset if it ever differs
fn hhmm(t: &str) -> Option<&str> {
    let b = t.as_bytes();
    let ok = b.len() >= 16
        && b[10] == b'T'
        && b[13] == b':'
        && [11, 12, 14, 15].iter().all(|&i| b[i].is_ascii_digit());
    ok.then(|| &t[11..16])
}

pub fn status_line(s: &State) -> String {
    let temp = format!("{} K", s.temp);
    match mode(&s.preset) {
        Some(Mode::Off) => "Off".into(),
        Some(Mode::On) => format!("On · {temp}"),
        None => format!("{} · {temp}", s.preset),
        Some(Mode::Auto) => {
            let mut parts = Vec::new();
            let mut cs = s.period.chars();
            if let Some(first) = cs.next() {
                parts.push(first.to_uppercase().chain(cs).collect::<String>());
            }
            match s.target.filter(|t| *t != s.temp) {
                Some(t) => parts.push(format!("{temp} → {t} K")),
                None => {
                    parts.push(temp);
                    if let Some(t) = s.next.as_deref().and_then(hhmm) {
                        parts.push(format!("until {t}"));
                    }
                }
            }
            parts.join(" · ")
        }
    }
}

/// The number on a `key = 123  # comment` line.
// shortcut: ignores geo.toml and TOML tables, which this setup never writes
pub fn toml_number(text: &str, key: &str) -> Option<f64> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.split('#').next()?.trim().parse().ok())?
    })
}

/// `(lat, lon)` from weatherd's saved place.
pub fn place(json: &str) -> Option<(f64, f64)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let (lat, lon) = (v["lat"].as_f64()?, v["lon"].as_f64()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

/// More than 0.01° apart on either axis.
pub fn differs(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() > 0.01 || (a.1 - b.1).abs() > 0.01
}

/// The Warmth slider's range in kelvin.
pub const WARMTH: RangeInclusive<u32> = 2500..=6000;

/// A config value as the slider shows it: inside the range, on a 100 K step.
pub fn clamp_warmth(k: f64) -> u32 {
    if !k.is_finite() {
        return 3300;
    }
    let k = k.clamp(*WARMTH.start() as f64, *WARMTH.end() as f64);
    ((k / 100.0).round() * 100.0) as u32
}

pub(crate) fn env_dir(var: &str, home_default: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| {
        if home_default.starts_with('/') {
            return PathBuf::from(home_default);
        }
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(home_default)
    })
}

pub fn socket_path() -> PathBuf {
    env_dir("XDG_RUNTIME_DIR", "/tmp").join("sunsetr-events.sock")
}

pub fn config_path() -> PathBuf {
    env_dir("XDG_CONFIG_HOME", ".config").join("sunsetr/sunsetr.toml")
}

/// weatherd's saved place (same rule as its `proto::state_file`).
pub fn place_path() -> PathBuf {
    env_dir("XDG_STATE_HOME", ".local/state").join("weather/location")
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const NIGHT: &str = r#"{"event_type":"state_applied","active_preset":"default","period":"night","state":"stable","current_temp":3300,"current_gamma":100.0,"target_temp":3300,"target_gamma":100.0,"next_period":"2026-12-21T07:55:10.000679991-08:00"}"#;
    const FADING: &str = r#"{"event_type":"state_applied","active_preset":"default","period":"sunset","state":"transitioning","progress":0.46,"current_temp":5470,"current_gamma":100.0,"target_temp":3300,"target_gamma":100.0,"next_period":"2026-12-20T16:49:25-08:00"}"#;
    const STATIC: &str = r#"{"event_type":"state_applied","active_preset":"warm","period":"static","state":"static","current_temp":3300,"current_gamma":100.0}"#;
    fn st(s: &str) -> State {
        parse_event(s).unwrap()
    }

    #[test]
    fn parse_event_reads_state_applied() {
        assert_eq!(
            st(NIGHT),
            State {
                preset: "default".into(),
                period: "night".into(),
                temp: 3300,
                target: Some(3300),
                next: Some("2026-12-21T07:55:10.000679991-08:00".into())
            }
        );
        assert_eq!(st(STATIC).next, None);
    }

    #[test]
    fn parse_event_ignores_everything_else() {
        assert_eq!(parse_event(r#"{"event_type":"config_changed","target_temp":3300}"#), None);
        assert_eq!(parse_event(r#"{"event_type":"state_applied","active_pre"#), None);
        assert_eq!(parse_event(""), None);
        assert_eq!(parse_event(r#"{"event_type":"state_applied","period":"night"}"#), None); // no temp
    }

    #[test]
    fn mode_from_preset() {
        assert_eq!(mode("default"), Some(Mode::Auto));
        assert_eq!(mode("warm"), Some(Mode::On));
        assert_eq!(mode("day"), Some(Mode::Off));
        assert_eq!(mode("gaming"), None);
        assert_eq!(Mode::On.preset(), "warm");
    }

    #[test]
    fn status_line_wording() {
        assert_eq!(status_line(&st(NIGHT)), "Night · 3300 K · until 07:55");
        assert_eq!(status_line(&st(FADING)), "Sunset · 5470 K → 3300 K");
        assert_eq!(status_line(&st(STATIC)), "On · 3300 K");
        assert_eq!(status_line(&State { preset: "day".into(), ..st(STATIC) }), "Off");
        assert_eq!(status_line(&State { preset: "gaming".into(), temp: 4700, ..st(STATIC) }), "gaming · 4700 K");
        assert_eq!(status_line(&State { next: None, ..st(NIGHT) }), "Night · 3300 K");
        assert_eq!(status_line(&State { next: Some("soon".into()), ..st(NIGHT) }), "Night · 3300 K");
        assert_eq!(status_line(&State { period: String::new(), ..st(NIGHT) }), "3300 K · until 07:55");
    }

    #[test]
    fn toml_number_reads_plain_lines() {
        let t = "night_temp = 3300   # warm\nlatitude = 47.6038321\nlongitude=-122.330062\nsunset = \"19:00:00\"\n#day_temp = 1\n";
        assert_eq!(toml_number(t, "night_temp"), Some(3300.0));
        assert_eq!(toml_number(t, "longitude"), Some(-122.330062));
        assert_eq!(toml_number(t, "sunset"), None);
        assert_eq!(toml_number(t, "day_temp"), None);
        assert_eq!(toml_number(t, "temp"), None); // whole key only
    }

    #[test]
    fn clamp_warmth_to_slider() {
        assert_eq!(clamp_warmth(3300.0), 3300);
        assert_eq!(clamp_warmth(2000.0), 2500);
        assert_eq!(clamp_warmth(6500.0), 6000);
        assert_eq!(clamp_warmth(3349.0), 3300);
        assert_eq!(clamp_warmth(f64::NAN), 3300);
    }

    #[test]
    fn place_and_differs() {
        assert_eq!(
            place(r#"{"osm":"relation/237385","name":"Seattle","lat":47.6038321,"lon":-122.330062}"#),
            Some((47.6038321, -122.330062))
        );
        assert_eq!(place(r#"{"name":"x"}"#), None);
        assert_eq!(place(r#"{"lat":91.0,"lon":0.0}"#), None); // out of range
        assert_eq!(place("not json"), None);
        assert!(!differs((47.6038, -122.3301), (47.6, -122.33)));
        assert!(differs((47.6, -122.33), (45.52, -122.68)));
    }
}
