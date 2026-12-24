use std::collections::BTreeMap;
use std::path::Path;

use crate::{Scheme, schemes_in, user_dir};

pub const DEFAULT_LIGHT_ID: &str = "gruvbox-light-medium";

/// A light and a dark scheme that belong together, or one of them alone.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub light: Option<Scheme>,
    pub dark: Option<Scheme>,
}

/// The words that tell the two halves of a theme apart, in ids and in names.
const MODE_WORDS: [&str; 3] = ["dark", "light", "night"];

/// Pairs schemes whose ids differ only by mode words, when that is one light and one dark;
/// sorted by name.
pub fn group(schemes: Vec<Scheme>) -> Vec<Theme> {
    let mut by_key: BTreeMap<String, Vec<Scheme>> = BTreeMap::new();
    for s in schemes {
        let key: Vec<&str> =
            s.id.split('-')
                .filter(|t| !MODE_WORDS.contains(t))
                .collect();
        by_key.entry(key.join("-")).or_default().push(s);
    }
    let mut themes = Vec::new();
    for (key, mut members) in by_key {
        match &members[..] {
            [a, b] if a.is_dark() != b.is_dark() => {
                members.sort_by_key(Scheme::is_dark);
                let [light, dark] = [members.remove(0), members.remove(0)];
                themes.push(Theme {
                    name: pair_name(&dark.name, &key),
                    light: Some(light),
                    dark: Some(dark),
                });
            }
            _ => themes.extend(members.into_iter().map(|s| {
                let name = s.name.clone();
                let (dark, light) = if s.is_dark() {
                    (Some(s), None)
                } else {
                    (None, Some(s))
                };
                Theme { name, light, dark }
            })),
        }
    }
    themes.sort_by_cached_key(|t| t.name.to_lowercase());
    themes
}

/// `dark_name` without its mode words; `key`, or the name as it is, if nothing is left.
fn pair_name(dark_name: &str, key: &str) -> String {
    let words: Vec<String> = dark_name
        .split_whitespace()
        .map(|word| {
            let core = word.trim_matches(|c: char| !c.is_alphanumeric());
            if MODE_WORDS.iter().any(|m| core.eq_ignore_ascii_case(m)) {
                word.replacen(core, "", 1)
            } else {
                word.to_owned()
            }
        })
        .filter(|word| !word.is_empty())
        .collect();
    let name = words.join(" ").replace(" ,", ",");
    let name = name.trim_matches([',', ' ']);
    [name, key, dark_name]
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// The themes of the built-ins and the scheme files in `user`.
pub fn themes_in(user: &Path) -> Vec<Theme> {
    group(schemes_in(user))
}

pub fn themes() -> Vec<Theme> {
    themes_in(&user_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BUILTIN, DEFAULT_ID, parse};

    fn builtins() -> Vec<Theme> {
        group(
            BUILTIN
                .iter()
                .map(|(id, text)| parse(id, text).unwrap())
                .collect(),
        )
    }

    fn scheme(id: &str, name: &str, dark: bool) -> Scheme {
        let mut base = [[0; 3]; 16];
        base[if dark { 5 } else { 0 }] = [255; 3];
        Scheme {
            id: id.into(),
            name: name.into(),
            author: String::new(),
            base,
        }
    }

    fn ids(t: &Theme) -> (Option<&str>, Option<&str>) {
        (
            t.light.as_ref().map(|s| s.id.as_str()),
            t.dark.as_ref().map(|s| s.id.as_str()),
        )
    }

    fn names(themes: &[Theme]) -> Vec<&str> {
        themes.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn builtins_give_eighteen_themes() {
        let all = builtins();
        assert_eq!(all.len(), 18);
        let both: Vec<&str> = all
            .iter()
            .filter(|t| t.light.is_some() && t.dark.is_some())
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(
            both,
            [
                "Atelier Cave",
                "Atelier Dune",
                "Atelier Estuary",
                "Atelier Forest",
                "Atelier Heath",
                "Atelier Lakeside",
                "Atelier Plateau",
                "Atelier Savanna",
                "Atelier Seaside",
                "Atelier Sulphurpool",
                "Gruvbox, hard",
                "Gruvbox, medium",
                "Gruvbox, soft",
                "Solarized",
                "Tomorrow",
            ]
        );
        let dark_only: Vec<&str> = all
            .iter()
            .filter(|t| t.light.is_none())
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(
            dark_only,
            ["Gruvbox dark, pale", "Tomorrow Night Eighties", "Twilight"]
        );
        assert!(all.iter().all(|t| t.dark.is_some()));
    }

    #[test]
    fn pairs_and_names() {
        let all = builtins();
        for (name, light, dark) in [
            ("Gruvbox, medium", DEFAULT_LIGHT_ID, DEFAULT_ID),
            ("Atelier Cave", "atelier-cave-light", "atelier-cave"),
            ("Solarized", "solarized-light", "solarized-dark"),
            ("Tomorrow", "tomorrow", "tomorrow-night"),
        ] {
            let t = all.iter().find(|t| t.name == name).unwrap();
            assert_eq!(ids(t), (Some(light), Some(dark)), "{name}");
        }
    }

    #[test]
    fn sorted_by_name() {
        let all = group(vec![
            scheme("c", "cherry", true),
            scheme("b", "Banana", false),
            scheme("a", "apple", true),
        ]);
        assert_eq!(names(&all), ["apple", "Banana", "cherry"]);
        assert!(builtins().is_sorted_by_key(|t| t.name.to_lowercase()));
    }

    #[test]
    fn same_kind_does_not_pair() {
        let all = group(vec![
            scheme("x-dark", "X Dark", true),
            scheme("x-night", "X Night", true),
        ]);
        assert_eq!(names(&all), ["X Dark", "X Night"]);
        assert!(all.iter().all(|t| t.light.is_none() && t.dark.is_some()));
    }

    #[test]
    fn three_do_not_pair() {
        let all = group(vec![
            scheme("y", "Y", true),
            scheme("y-light", "Y Light", false),
            scheme("y-dark", "Y Dark", true),
        ]);
        assert_eq!(names(&all), ["Y", "Y Dark", "Y Light"]);
        assert!(all.iter().all(|t| t.light.is_some() != t.dark.is_some()));
    }

    #[test]
    fn user_pair() {
        let all = group(vec![
            scheme("mine-light", "Mine Light", false),
            scheme("mine-dark", "My DARK , own", true),
        ]);
        assert_eq!(names(&all), ["My, own"]);
        assert_eq!(ids(&all[0]), (Some("mine-light"), Some("mine-dark")));
    }

    #[test]
    fn a_name_that_is_only_the_mode_word_keeps_something() {
        let all = group(vec![
            scheme("mine-light", "Light", false),
            scheme("mine-dark", "Dark", true),
        ]);
        assert_eq!(names(&all), ["mine"]);
        // Ids that are only mode words leave no key either.
        let all = group(vec![
            scheme("light", "Light", false),
            scheme("dark", "Dark", true),
        ]);
        assert_eq!(names(&all), ["Dark"]);
    }

    #[test]
    fn themes_in_reads_the_user_folder() {
        let dir = std::env::temp_dir().join(format!("rustop-common-themes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A light override of a dark built-in breaks its pair.
        let light = BUILTIN.iter().find(|b| b.0 == DEFAULT_LIGHT_ID).unwrap().1;
        std::fs::write(dir.join(format!("{DEFAULT_ID}.yaml")), light).unwrap();
        let all = themes_in(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(all.len(), 19);
    }
}
