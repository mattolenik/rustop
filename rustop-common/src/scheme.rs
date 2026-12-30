use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_ID: &str = "gruvbox-dark-medium";

/// The largest scheme file read, in bytes. An app loads the one in use while drawing waits.
const MAX_FILE: u64 = 64 << 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Scheme {
    pub id: String,
    pub name: String,
    pub author: String,
    pub base: [[u8; 3]; 16],
}

impl Scheme {
    /// base00 (background) darker than base05 (text).
    pub fn is_dark(&self) -> bool {
        let luma = |[r, g, b]: [u8; 3]| 299 * r as u32 + 587 * g as u32 + 114 * b as u32;
        luma(self.base[0]) < luma(self.base[5])
    }
}

/// Reads a base16 scheme, in either the `palette:` layout or the older flat one.
pub fn parse(id: &str, yaml: &str) -> Result<Scheme, String> {
    let (mut name, mut author) = (None, String::new());
    let mut base = [None; 16];
    for line in yaml.lines().map(str::trim) {
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        // A quoted value ends at its closing quote, so a `#` inside it is not a comment.
        let value = match value.chars().next() {
            Some(q @ ('"' | '\'')) => value[1..].split(q).next(),
            _ => value.split(" #").next(),
        }
        .unwrap_or_default()
        .trim();
        match key {
            "name" | "scheme" => name = Some(value.to_owned()),
            "author" => author = value.to_owned(),
            _ => {
                let slot = key
                    .strip_prefix("base0")
                    .filter(|d| d.len() == 1)
                    .and_then(|d| usize::from_str_radix(d, 16).ok());
                if let Some(slot) = slot {
                    base[slot] =
                        Some(rgb(value).ok_or_else(|| format!("{key}: bad colour {value:?}"))?);
                }
            }
        }
    }
    let mut colours = [[0; 3]; 16];
    for (i, slot) in base.into_iter().enumerate() {
        colours[i] = slot.ok_or_else(|| format!("base0{i:X} is missing"))?;
    }
    Ok(Scheme {
        id: id.to_owned(),
        name: name.unwrap_or_else(|| id.to_owned()),
        author,
        base: colours,
    })
}

fn rgb(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#').unwrap_or(value);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// The two schemes compiled in: a program has colours, and themed its default picks, where no
/// scheme file is installed.
const EMBEDDED: [(&str, &str); 2] = [
    (
        DEFAULT_ID,
        include_str!("../schemes/gruvbox-dark-medium.yaml"),
    ),
    (
        crate::DEFAULT_LIGHT_ID,
        include_str!("../schemes/gruvbox-light-medium.yaml"),
    ),
];

/// The default scheme, as compiled in.
pub fn default_scheme() -> Scheme {
    parse(DEFAULT_ID, EMBEDDED[0].1).expect("the default scheme parses")
}

/// Every scheme file of this checkout, as (id, file contents), sorted by id: for tests. No
/// program uses it, so none carries it: they read the files in [`scheme_dirs`].
pub const BUILTIN: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/builtin.rs"));

/// The scheme files of this checkout, which `make install` copies.
#[cfg(test)]
pub(crate) const SOURCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/schemes");

/// Where scheme files are: those `make install` puts there, then the user's own.
pub fn scheme_dirs() -> [PathBuf; 2] {
    [
        crate::data_dir().join("rustop/themes"),
        crate::config_dir().join("rustop/themes"),
    ]
}

/// The two compiled in, then the `*.yaml` files in `dirs`, a later folder's winning on id;
/// sorted by name.
pub fn schemes_in(dirs: &[PathBuf]) -> Vec<Scheme> {
    let mut all: BTreeMap<String, Scheme> = EMBEDDED
        .iter()
        .filter_map(|(id, text)| Some((id.to_string(), parse(id, text).ok()?)))
        .collect();
    let files = dirs
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten());
    for path in files.map(|e| e.path()) {
        if path.extension().is_none_or(|x| x != "yaml") {
            continue;
        }
        match from_file(&path) {
            Ok(s) => _ = all.insert(s.id.clone(), s),
            Err(why) => eprintln!("rustop-common: skipping {}: {why}", path.display()),
        }
    }
    let mut all: Vec<Scheme> = all.into_values().collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// The file [`schemes_in`] took the scheme `id` from; `None` for one that is only compiled in.
pub fn scheme_file(dirs: &[PathBuf], id: &str) -> Option<PathBuf> {
    dirs.iter()
        .rev()
        .map(|dir| dir.join(format!("{id}.yaml")))
        .find(|file| from_file(file).is_ok())
}

/// The scheme in the file `path`, whose name without `.yaml` is its id.
pub(crate) fn from_file(path: &Path) -> Result<Scheme, String> {
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("name is not UTF-8")?;
    let meta = path.metadata().map_err(|e| e.to_string())?;
    // Reading a FIFO would block the app.
    if !meta.is_file() {
        return Err("not a file".into());
    }
    if meta.len() > MAX_FILE {
        return Err(format!("larger than {} KiB", MAX_FILE >> 10));
    }
    parse(
        id,
        &std::fs::read_to_string(path).map_err(|e| e.to_string())?,
    )
}

pub fn schemes() -> Vec<Scheme> {
    schemes_in(&scheme_dirs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = "system: \"base16\"\nname: \"Demo\"\nauthor: \"A (http://x)\"\nvariant: \"dark\"\npalette:\n  base00: \"#101010\"\n  base01: \"#202020\"\n  base02: \"#303030\"\n  base03: \"#404040\"\n  base04: \"#b0b0b0\"\n  base05: \"#d0d0d0\"\n  base06: \"#e0e0e0\"\n  base07: \"#ffffff\"\n  base08: \"#ff0000\"\n  base09: \"#ff8000\"\n  base0A: \"#ffff00\"\n  base0B: \"#00ff00\"\n  base0C: \"#00ffff\"\n  base0D: \"#0000ff\"\n  base0E: \"#ff00ff\"\n  base0F: \"#804000\"\n";

    const OLD: &str = "# old layout\nscheme: \"Demo\"\nauthor: \"A\"\n\nbase00: \"101010\" # bg\nbase01: 202020\nbase02: \"303030\"\nbase03: 404040 # comment\nbase04: \"b0b0b0\"\nbase05: \"d0d0d0\"\nbase06: \"e0e0e0\"\nbase07: ffffff\nbase08: \"ff0000\"\nbase09: \"ff8000\"\nbase0a: \"ffff00\"\nbase0b: \"00ff00\"\nbase0C: \"00ffff\"\nbase0D: \"0000ff\"\nbase0E: \"ff00ff\"\nbase0F: \"804000\"\n";

    #[test]
    fn parses_new_layout() {
        let s = parse("demo", NEW).unwrap();
        assert_eq!((s.id.as_str(), s.name.as_str()), ("demo", "Demo"));
        assert_eq!(s.author, "A (http://x)");
        assert_eq!(s.base[0], [0x10; 3]);
        assert_eq!(s.base[15], [0x80, 0x40, 0x00]);
        assert!(s.is_dark());
    }

    #[test]
    fn parses_old_layout() {
        let s = parse("demo", OLD).unwrap();
        assert_eq!(s.name, "Demo");
        assert_eq!(s.base, parse("demo", NEW).unwrap().base);
    }

    #[test]
    fn missing_slot_is_rejected() {
        assert!(parse("demo", &NEW.replace("  base0F: \"#804000\"\n", "")).is_err());
    }

    #[test]
    fn bad_hex_is_rejected() {
        for bad in ["#10101", "#1010100", "#+01010", "#1é101"] {
            assert!(
                parse("demo", &NEW.replace("#101010", bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn every_file_of_the_checkout_parses() {
        assert_eq!(BUILTIN.len(), 374);
        assert!(BUILTIN.is_sorted_by_key(|b| b.0));
        for (id, text) in BUILTIN {
            parse(id, text).unwrap_or_else(|why| panic!("{id}: {why}"));
        }
        assert_eq!(schemes_in(&[SOURCE.into()]).len(), BUILTIN.len());
    }

    #[test]
    fn the_defaults_are_there_without_any_file() {
        let all = schemes_in(&["/nonexistent/rustop-common".into()]);
        let ids: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, [DEFAULT_ID, crate::DEFAULT_LIGHT_ID]);
        assert_eq!(all[0], default_scheme());
        let nord = Some(Path::new(SOURCE).join("nord.yaml"));
        assert_eq!(scheme_file(&[SOURCE.into()], "nord"), nord);
        assert_eq!(scheme_file(&[SOURCE.into()], "no-such"), None);
        assert_eq!(scheme_file(&[], DEFAULT_ID), None);
    }

    #[test]
    fn default_is_builtin_and_dark() {
        assert!(default_scheme().is_dark());
    }

    #[test]
    fn light_scheme_is_light() {
        let text = BUILTIN.iter().find(|b| b.0 == "solarized-light").unwrap().1;
        assert!(!parse("s", text).unwrap().is_dark());
    }

    #[test]
    fn user_file_wins_and_junk_is_skipped() {
        let dir = std::env::temp_dir().join(format!("rustop-common-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dir.yaml")).unwrap();
        let write = |name: &str, data: &[u8]| std::fs::write(dir.join(name), data).unwrap();
        write("gruvbox-dark-medium.yaml", NEW.as_bytes());
        write("mine.yaml", NEW.as_bytes());
        write("bin.yaml", &[0xff, 0xfe, 0x00]);
        write(
            "short.yaml",
            NEW.replace("  base0F: \"#804000\"\n", "").as_bytes(),
        );
        write("notes.txt", NEW.as_bytes());
        write(
            "big.yaml",
            (NEW.to_owned() + &"#".repeat(100 << 10)).as_bytes(),
        );

        let dirs = [SOURCE.into(), dir.clone()];
        let all = schemes_in(&dirs);
        let file = scheme_file(&dirs, "gruvbox-dark-medium");
        assert_eq!(file, Some(dir.join("gruvbox-dark-medium.yaml")));
        // A user file that cannot be read leaves the installed one in use.
        std::fs::write(dir.join("nord.yaml"), "junk").unwrap();
        let nord = Some(Path::new(SOURCE).join("nord.yaml"));
        assert_eq!(scheme_file(&dirs, "nord"), nord);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(all.len(), BUILTIN.len() + 1);
        assert_eq!(
            all.iter()
                .find(|s| s.id == "gruvbox-dark-medium")
                .unwrap()
                .name,
            "Demo"
        );
        assert!(all.iter().any(|s| s.id == "mine"));
        assert!(
            !all.iter()
                .any(|s| ["bin", "short", "dir", "notes", "big"].contains(&s.id.as_str()))
        );
        assert!(all.is_sorted_by(|a, b| a.name <= b.name));
    }
}
