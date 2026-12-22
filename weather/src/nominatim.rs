//! Nominatim place search: request fields and response parsing.
use crate::forecast::Place;
use serde::Deserialize;
use std::collections::HashSet;

pub const URL: &str = "https://nominatim.openstreetmap.org/search";

pub fn query(q: &str) -> Vec<(&'static str, String)> {
    vec![
        ("q", q.to_string()),
        ("format", "jsonv2".into()),
        ("addressdetails", "1".into()),
        ("featureType", "city".into()),
        ("accept-language", "en".into()),
        ("limit", "5".into()),
    ]
}

#[derive(Deserialize)]
struct Raw {
    osm_type: String,
    osm_id: u64,
    lat: String,
    lon: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    address: Address,
}

#[derive(Deserialize, Default)]
struct Address {
    city: Option<String>,
    town: Option<String>,
    village: Option<String>,
    hamlet: Option<String>,
    municipality: Option<String>,
    state: Option<String>,
    province: Option<String>,
    region: Option<String>,
    county: Option<String>,
    #[serde(default)]
    country_code: String,
}

pub fn parse(json: &str) -> Result<Vec<Place>, String> {
    let raw: Vec<Raw> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut seen = HashSet::new();
    Ok(raw
        .into_iter()
        .filter_map(|r| {
            let osm = format!("{}/{}", r.osm_type, r.osm_id);
            let (lat, lon) = (r.lat.parse().ok()?, r.lon.parse().ok()?);
            if !seen.insert(osm.clone()) {
                return None;
            }
            let a = r.address;
            let name = [a.city, a.town, a.village, a.hamlet, a.municipality]
                .into_iter()
                .flatten()
                .find(|s| !s.is_empty())
                .unwrap_or(r.name);
            let admin1 = [a.state, a.province, a.region]
                .into_iter()
                .flatten()
                .find(|s| !s.is_empty())
                .unwrap_or_default();
            Some(Place {
                osm,
                name,
                admin1,
                country_code: a.country_code.to_uppercase(),
                lat,
                lon,
                county: a.county.unwrap_or_default(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_seattle() {
        let p = parse(include_str!("../tests/fixtures/nominatim_seattle.json")).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].osm, "relation/237385");
        assert_eq!(p[0].label(), "Seattle, Washington, US");
        assert_eq!(p[0].county, "King County");
        assert!((p[0].lat - 47.6038).abs() < 1e-3 && (p[0].lon + 122.3301).abs() < 1e-3);
    }
    #[test]
    fn parse_falls_back() {
        let p = parse(r#"[{"osm_type":"relation","osm_id":536780,"lat":"1.29","lon":"103.85","name":"Singapore","address":{"country_code":"sg"}}]"#).unwrap();
        assert_eq!(p[0].label(), "Singapore, SG");
        let p = parse(r#"[{"osm_type":"node","osm_id":1,"lat":"0","lon":"0","name":"X","address":{"town":"Sequim","province":"P","country_code":"us"}}]"#).unwrap();
        assert_eq!(p[0].label(), "Sequim, P, US");
    }
    #[test]
    fn parse_drops_repeated_osm() {
        let e = |id, n| {
            format!(
                r#"{{"osm_type":"node","osm_id":{id},"lat":"0","lon":"0","name":"{n}","address":{{}}}}"#
            )
        };
        let j = format!("[{},{},{}]", e(7, "A"), e(7, "B"), e(8, "C"));
        let p = parse(&j).unwrap();
        let ids: Vec<_> = p.iter().map(|p| p.osm.as_str()).collect();
        assert_eq!(ids, ["node/7", "node/8"]);
        assert_eq!(p[0].name, "A");
    }
    #[test]
    fn parse_empty_and_junk() {
        assert_eq!(parse("[]").unwrap(), vec![]);
        assert!(parse("<html>").is_err());
        assert!(parse(r#"{"error":"x"}"#).is_err());
    }
    #[test]
    fn query_fields() {
        let q = query("seattle wa");
        for (k, v) in [
            ("q", "seattle wa"),
            ("format", "jsonv2"),
            ("addressdetails", "1"),
            ("featureType", "city"),
            ("accept-language", "en"),
            ("limit", "5"),
        ] {
            assert!(q.contains(&(k, v.to_string())), "{k}");
        }
    }
}
