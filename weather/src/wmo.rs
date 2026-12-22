/// WMO weather code -> (description, Nerd Font glyph).
pub fn describe(code: u8, is_day: bool) -> (&'static str, char) {
    let pick = |day: u32, night: u32| char::from_u32(if is_day { day } else { night }).unwrap();
    let g = |c: u32| char::from_u32(c).unwrap();
    match code {
        0 => ("Clear", pick(0xF0599, 0xF0594)),
        1 => ("Mainly clear", pick(0xF0595, 0xF0F31)),
        2 => ("Partly cloudy", pick(0xF0595, 0xF0F31)),
        3 => ("Overcast", g(0xF0590)),
        45 | 48 => ("Fog", g(0xF0591)),
        51..=57 => ("Drizzle", g(0xF0597)),
        61 | 63 | 80 | 81 => ("Rain", g(0xF0597)),
        66 => ("Freezing rain", g(0xF0597)),
        65 | 67 | 82 => ("Heavy rain", g(0xF0596)),
        71..=77 | 85 | 86 => ("Snow", g(0xF0598)),
        95..=99 => ("Thunderstorm", g(0xF067E)),
        _ => ("Unknown", g(0xF0590)),
    }
}

/// The kind of precipitation a WMO code forecasts; None for dry codes.
pub fn precip_kind(code: u8) -> Option<&'static str> {
    match code {
        51..=57 => Some("Drizzle"),
        61..=65 | 80..=82 => Some("Rain"),
        66 | 67 => Some("Freezing rain"),
        71..=77 | 85 | 86 => Some("Snow"),
        95..=99 => Some("Thunderstorm"),
        _ => None,
    }
}

/// Short status word for precipitating codes ("light rain"); None for dry codes.
pub fn status_label(code: u8) -> Option<&'static str> {
    Some(match code {
        51..=55 => "drizzle",
        56 | 57 => "freezing drizzle",
        61 => "light rain",
        63 => "rain",
        65 => "heavy rain",
        66 | 67 => "freezing rain",
        71 => "light snow",
        73 | 77 => "snow",
        75 => "heavy snow",
        80..=82 => "showers",
        85 | 86 => "snow showers",
        95..=99 => "thunderstorm",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_labels() {
        assert_eq!(status_label(51), Some("drizzle"));
        assert_eq!(status_label(57), Some("freezing drizzle"));
        assert_eq!(status_label(61), Some("light rain"));
        assert_eq!(status_label(63), Some("rain"));
        assert_eq!(status_label(65), Some("heavy rain"));
        assert_eq!(status_label(67), Some("freezing rain"));
        assert_eq!(status_label(71), Some("light snow"));
        assert_eq!(status_label(77), Some("snow"));
        assert_eq!(status_label(81), Some("showers"));
        assert_eq!(status_label(86), Some("snow showers"));
        assert_eq!(status_label(99), Some("thunderstorm"));
        assert_eq!(status_label(3), None);
        assert_eq!(status_label(45), None);
    }

    #[test]
    fn precip_kinds() {
        assert_eq!(precip_kind(55), Some("Drizzle"));
        assert_eq!(precip_kind(61), Some("Rain"));
        assert_eq!(precip_kind(81), Some("Rain"));
        assert_eq!(precip_kind(66), Some("Freezing rain"));
        assert_eq!(precip_kind(73), Some("Snow"));
        assert_eq!(precip_kind(86), Some("Snow"));
        assert_eq!(precip_kind(96), Some("Thunderstorm"));
        assert_eq!(precip_kind(0), None);
        assert_eq!(precip_kind(3), None);
        assert_eq!(precip_kind(45), None);
    }
    #[test]
    fn clear_day_and_night() {
        assert_eq!(describe(0, true), ("Clear", '\u{f0599}'));
        assert_eq!(describe(0, false), ("Clear", '\u{f0594}'));
    }
    #[test]
    fn heavy_rain_pours() {
        assert_eq!(describe(82, true).1, '\u{f0596}');
        assert_eq!(describe(61, true).1, '\u{f0597}');
    }
    #[test]
    fn overcast_same_at_night() {
        assert_eq!(describe(3, false), ("Overcast", '\u{f0590}'));
    }
    #[test]
    fn unknown_code() {
        assert_eq!(describe(200, true).0, "Unknown");
    }
}
