use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device { pub index: u32, pub name: String, pub label: String, pub volume: u8, pub mute: bool, pub card: Option<String> }
#[derive(Debug, Clone, PartialEq)]
pub struct Stream { pub index: u32, pub label: String, pub icon_key: String, pub volume: u8, pub mute: bool, pub sink: u32 }
#[derive(Debug, Clone, PartialEq)]
pub struct Profile { pub name: String, pub description: String }
#[derive(Debug, Clone, PartialEq)]
pub struct Card { pub name: String, pub active: String, pub profiles: Vec<Profile> }
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub default_sink: String, pub default_source: String,
    pub sinks: Vec<Device>, pub sources: Vec<Device>, // sources exclude monitors
    pub streams: Vec<Stream>,                          // sink-inputs
    pub recordings: Vec<u32>,                          // source-output indices, minus our meter
    pub cards: Vec<Card>,                              // only output-capable profiles
}

pub const METER_APP_ID: &str = "me.olenik.volume-panel";

fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or_default().to_string() }
fn u(v: &Value, k: &str) -> u32 { v[k].as_u64().unwrap_or(0) as u32 }
fn prop<'a>(v: &'a Value, k: &str) -> Option<&'a str> { v["properties"][k].as_str() }
fn list(json: &str) -> Result<Vec<Value>, String> {
    match serde_json::from_str(json) {
        Ok(Value::Array(a)) => Ok(a),
        Ok(_) => Err("expected a JSON array".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn device(v: &Value) -> Device {
    Device {
        index: u(v, "index"),
        name: s(v, "name"),
        label: friendly_name(&s(v, "description")),
        volume: volume_percent(&v["volume"]),
        mute: v["mute"].as_bool().unwrap_or(false),
        card: prop(v, "device.name").map(String::from),
    }
}

fn stream(v: &Value) -> Stream {
    let label = ["application.name", "media.name", "application.process.binary"]
        .iter().find_map(|k| prop(v, k)).unwrap_or("Unknown");
    let icon = ["application.icon_name", "application.process.binary", "application.name"]
        .iter().find_map(|k| prop(v, k)).unwrap_or("");
    Stream {
        index: u(v, "index"),
        label: label.into(),
        icon_key: icon.into(),
        volume: volume_percent(&v["volume"]),
        mute: v["mute"].as_bool().unwrap_or(false),
        sink: u(v, "sink"),
    }
}

fn card(v: &Value) -> Card {
    let mut profiles: Vec<Profile> = v["profiles"].as_object().into_iter().flatten()
        .filter(|(name, p)| {
            p["available"].as_bool().unwrap_or(false) && p["sinks"].as_u64().unwrap_or(0) > 0
                && name.contains("output") // drops pro-audio too
        })
        .map(|(name, p)| Profile { name: name.clone(), description: s(p, "description") })
        .collect();
    profiles.sort_by(|a, b| a.name.cmp(&b.name));
    Card { name: s(v, "name"), active: s(v, "active_profile"), profiles }
}

pub fn parse_snapshot(info: &str, sinks: &str, sources: &str, sink_inputs: &str, source_outputs: &str, cards: &str) -> Result<Snapshot, String> {
    let info: Value = serde_json::from_str(info).map_err(|e| e.to_string())?;
    Ok(Snapshot {
        default_sink: s(&info, "default_sink_name"),
        default_source: s(&info, "default_source_name"),
        sinks: list(sinks)?.iter().map(device).collect(),
        sources: list(sources)?.iter().filter(|v| prop(v, "device.class") != Some("monitor")).map(device).collect(),
        streams: list(sink_inputs)?.iter().map(stream).collect(),
        recordings: list(source_outputs)?.iter().filter(|v| prop(v, "application.id") != Some(METER_APP_ID)).map(|v| u(v, "index")).collect(),
        cards: list(cards)?.iter().map(card).collect(),
    })
}

/// Loudest channel, 65536 = 100 %, rounded and clamped to 100.
pub fn volume_percent(v: &Value) -> u8 {
    let max = v.as_object().into_iter().flatten().filter_map(|(_, c)| c["value"].as_u64()).max().unwrap_or(0);
    ((max as f64 * 100.0 / 65536.0).round() as u64).min(100) as u8
}

pub fn friendly_name(description: &str) -> String {
    if let Some(p) = description.strip_suffix(" Analog Stereo") { return p.into(); }
    if let Some(p) = description.strip_suffix(" Digital Stereo (IEC958)") { return format!("{p} · S/PDIF"); }
    if let Some((p, rest)) = description.split_once(" Digital Stereo (HDMI)") {
        let x = rest.trim().trim_start_matches('[').trim_end_matches(']');
        return if x.is_empty() { p.into() } else { format!("{p} · {x}") };
    }
    description.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Snapshot {
        parse_snapshot(
            include_str!("testdata/info.json"),
            include_str!("testdata/sinks.json"),
            include_str!("testdata/sources.json"),
            include_str!("testdata/sink-inputs.json"),
            include_str!("testdata/source-outputs.json"),
            include_str!("testdata/cards.json"),
        )
        .unwrap()
    }

    #[test]
    fn devices_from_fixture() {
        let s = fixture();
        assert_eq!(s.sinks.len(), 3);
        assert!(s.sources.iter().all(|d| !d.name.ends_with(".monitor")));
        assert!(s.sinks.iter().any(|d| d.name == s.default_sink));
        assert!(s.sinks.iter().all(|d| d.card.as_deref().is_some_and(|c| c.starts_with("alsa_card."))));
    }

    #[test]
    fn profiles_are_output_only() {
        for c in fixture().cards {
            assert!(c.profiles.iter().all(|p| p.name != "off" && p.name.contains("output")));
        }
    }

    #[test]
    fn volume_percent_rounds_and_takes_loudest_channel() {
        let v = serde_json::json!({"front-left":{"value":13108},"front-right":{"value":6554}});
        assert_eq!(volume_percent(&v), 20);
        assert_eq!(volume_percent(&serde_json::json!({"mono":{"value":98304}})), 100);
        assert_eq!(volume_percent(&serde_json::json!({})), 0);
    }

    #[test]
    fn friendly_names() {
        assert_eq!(friendly_name("CalDigit TS4 Audio - Rear Analog Stereo"), "CalDigit TS4 Audio - Rear");
        assert_eq!(friendly_name("Starship/Matisse HD Audio Controller Digital Stereo (IEC958)"), "Starship/Matisse HD Audio Controller · S/PDIF");
        assert_eq!(friendly_name("Navi 10 HDMI Audio Digital Stereo (HDMI) [LC49G95T]"), "Navi 10 HDMI Audio · LC49G95T");
        assert_eq!(friendly_name("Anker PowerConf C200 Analog Stereo"), "Anker PowerConf C200");
        assert_eq!(friendly_name("Something Else"), "Something Else");
    }

    fn streams_of(props: &str) -> Vec<Stream> {
        let si = format!(r#"[{{"index":1,"sink":2,"mute":false,"volume":{{}},"properties":{props}}}]"#);
        parse_snapshot(include_str!("testdata/info.json"), "[]", "[]", &si, "[]", "[]").unwrap().streams
    }

    #[test]
    fn stream_label_fallbacks() {
        assert_eq!(streams_of(r#"{"application.name":"App","media.name":"M","application.process.binary":"bin"}"#)[0].label, "App");
        assert_eq!(streams_of(r#"{"media.name":"M","application.process.binary":"bin"}"#)[0].label, "M");
        assert_eq!(streams_of(r#"{"application.process.binary":"bin"}"#)[0].label, "bin");
        assert_eq!(streams_of("{}")[0].label, "Unknown");
        let s = &streams_of(r#"{"application.name":"App","application.process.binary":"bin"}"#)[0];
        assert_eq!((s.icon_key.as_str(), s.sink), ("bin", 2));
    }

    #[test]
    fn meter_stream_not_a_recording() {
        let so = format!(r#"[{{"index":5,"properties":{{"application.id":"{METER_APP_ID}"}}}},{{"index":6,"properties":{{}}}}]"#);
        let s = parse_snapshot(include_str!("testdata/info.json"), "[]", "[]", "[]", &so, "[]").unwrap();
        assert_eq!(s.recordings, vec![6]);
    }

    #[test]
    fn snapshot_error_on_garbage() {
        assert!(parse_snapshot("", "[]", "[]", "[]", "[]", "[]").is_err());
    }
}
