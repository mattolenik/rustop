use crate::forecast::Place;

#[derive(Debug, Clone, PartialEq)]
pub struct PlaceQuery {
    pub city: String,
    pub state: Option<String>,
    pub country: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub place: Place,
    /// Full country name, kept only for matching.
    pub country: String,
}

pub fn parse(text: &str) -> Result<PlaceQuery, String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if !(2..=3).contains(&parts.len()) || parts.iter().any(|p| p.is_empty()) {
        return Err("expected \"City, State, Country\"".into());
    }
    Ok(PlaceQuery {
        city: parts[0].into(),
        state: (parts.len() == 3).then(|| parts[1].into()),
        country: parts[parts.len() - 1].into(),
    })
}

pub fn normalize(text: &str) -> String {
    text.split(',')
        .map(|p| p.trim().to_lowercase())
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn choose(q: &PlaceQuery, cands: &[Candidate]) -> Result<Place, String> {
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if let Some(c) = cands.iter().find(|c| {
        eq(&c.place.name, &q.city)
            && q.state.as_deref().is_none_or(|s| eq(&c.place.admin1, s))
            && (eq(&c.place.country_code, &q.country) || eq(&c.country, &q.country))
    }) {
        return Ok(c.place.clone());
    }
    let mut msg = format!(
        "no place matches \"{}\"",
        [Some(&q.city), q.state.as_ref(), Some(&q.country)]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !cands.is_empty() {
        let list: Vec<String> = cands
            .iter()
            .take(5)
            .map(|c| {
                format!(
                    "{}, {}, {}",
                    c.place.name, c.place.admin1, c.place.country_code
                )
            })
            .collect();
        msg += &format!("; candidates: {}", list.join("; "));
    }
    Err(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openmeteo::parse_geocode;
    const PORTLAND: &str = include_str!("../tests/fixtures/geocode_portland.json");
    const SPRINGFIELD: &str = include_str!("../tests/fixtures/geocode_springfield.json");

    #[test]
    fn parse_three_and_two_parts() {
        assert_eq!(
            parse(" Portland , Oregon,US").unwrap(),
            PlaceQuery {
                city: "Portland".into(),
                state: Some("Oregon".into()),
                country: "US".into()
            }
        );
        assert_eq!(parse("Paris, France").unwrap().state, None);
        assert!(parse("Portland").is_err());
        assert!(parse("a,,b").is_err());
        assert!(parse("a,b,c,d").is_err());
    }
    #[test]
    fn normalize_ignores_case_and_space() {
        assert_eq!(normalize("Portland ,OREGON, us"), "portland, oregon, us");
    }
    #[test]
    fn choose_by_state() {
        let c = parse_geocode(PORTLAND).unwrap();
        assert_eq!(
            choose(&parse("Portland, Maine, US").unwrap(), &c)
                .unwrap()
                .admin1,
            "Maine"
        );
        assert_eq!(
            choose(&parse("portland, oregon, united states").unwrap(), &c)
                .unwrap()
                .osm,
            "geonames/5746545"
        );
    }
    #[test]
    fn abbreviation_rejected_with_candidates() {
        let e = choose(
            &parse("Portland, OR, US").unwrap(),
            &parse_geocode(PORTLAND).unwrap(),
        )
        .unwrap_err();
        assert!(e.contains("Portland, Oregon, US"));
    }
    #[test]
    fn city_name_must_match() {
        assert!(
            choose(
                &parse("Portland, Illinois, US").unwrap(),
                &parse_geocode(PORTLAND).unwrap()
            )
            .is_err()
        );
    }
    #[test]
    fn springfield_needs_state() {
        let c = parse_geocode(SPRINGFIELD).unwrap();
        assert_eq!(
            choose(&parse("Springfield, US").unwrap(), &c)
                .unwrap()
                .admin1,
            "Missouri"
        ); // most populous
        assert_eq!(
            choose(&parse("Springfield, Illinois, US").unwrap(), &c)
                .unwrap()
                .admin1,
            "Illinois"
        );
    }
}
