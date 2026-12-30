//! Which pictures a folder holds and in what order. No egui here.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// The pictures to move through, and the one to show first.
#[derive(Debug, PartialEq)]
pub struct Listing {
    pub files: Vec<PathBuf>,
    pub index: usize,
}

/// What `rustop_common::dialog::picture` reads, by the file's name. It knows an svg only by a
/// lower-case ending.
pub fn is_picture(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else { return false };
    ext == "svg" || ["png", "jpg", "jpeg", "webp", "gif"].contains(&ext.to_ascii_lowercase().as_str())
}

/// The order of a file manager: capitals count for nothing, and a number counts as a number
/// (img2 before img10).
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let order = match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b), // the same but for capitals or leading zeros: any fixed order
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (m, n) = (number(&mut x), number(&mut y));
                m.len().cmp(&n.len()).then_with(|| m.cmp(&n))
            }
            (Some(p), Some(q)) => {
                x.next();
                y.next();
                p.to_lowercase().cmp(q.to_lowercase())
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// The digits at the front, without leading zeros: of two such, the longer is the larger number.
fn number(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let digits: String = std::iter::from_fn(|| chars.next_if(char::is_ascii_digit)).collect();
    digits.trim_start_matches('0').to_owned()
}

fn by_name(a: &Path, b: &Path) -> Ordering {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    natural(&name(a), &name(b))
}

/// The pictures of `dir` in order: no hidden files, no folders.
pub fn list(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b".") && !e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| is_picture(p))
        .collect();
    files.sort_by(|a, b| by_name(a, b));
    Ok(files)
}

/// What to show for `path`: a folder's pictures from the first, or a file among its folder's.
/// A file that is missing, hidden or not named like a picture is listed all the same, so the
/// window shows it, or why it cannot, with the folder's pictures around it.
pub fn open(path: &Path) -> Result<Listing, String> {
    if path.is_dir() {
        let files = list(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if files.is_empty() {
            return Err(format!("{}: no images in this folder", path.display()));
        }
        return Ok(Listing { files, index: 0 });
    }
    let mut files = path.parent().and_then(|dir| list(dir).ok()).unwrap_or_default();
    let index = files.iter().position(|f| f.file_name() == path.file_name()).unwrap_or_else(|| {
        let at = files.partition_point(|f| by_name(f, path) == Ordering::Less);
        files.insert(at, path.to_owned());
        at
    });
    Ok(Listing { files, index })
}

/// The picture `by` places from `index` of `len`; none past either end.
pub fn step(index: usize, len: usize, by: isize) -> Option<usize> {
    index.checked_add_signed(by).filter(|i| *i < len)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str, files: &[&str]) -> Dir {
            let dir = Dir(std::env::temp_dir().join(format!("file-preview-{name}-{}", std::process::id())));
            std::fs::create_dir_all(dir.0.join("sub.png")).unwrap(); // a folder named like a picture
            for f in files {
                std::fs::write(dir.0.join(f), "").unwrap();
            }
            dir
        }
        fn names(files: &[PathBuf]) -> Vec<String> {
            files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn pictures_are_known_by_their_ending() {
        for yes in ["a.png", "a.PNG", "a.jpg", "a.JPeG", "a.webp", "a.gif", "a.svg", "/x/.hidden.png"] {
            assert!(is_picture(Path::new(yes)), "{yes}");
        }
        for no in ["a.txt", "a", "png", ".png", "a.SVG", "a.png.bak", "a.bmp"] {
            assert!(!is_picture(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn names_sort_as_in_a_file_manager() {
        let mut names = vec!["img10.png", "b.png", "IMG2.png", "img1.png", "a2b10.png", "a2b9.png", "A.png", "img02.png", "10.png", "9.png", "img.png"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["9.png", "10.png", "A.png", "a2b9.png", "a2b10.png", "b.png", "img.png", "img1.png", "IMG2.png", "img02.png", "img10.png"]);
        // A number of any length neither overflows nor panics.
        assert_eq!(natural("a99999999999999999999999999", "a100000000000000000000000000"), Ordering::Less);
        assert_eq!(natural("é2", "É10"), Ordering::Less);
    }

    #[test]
    fn a_folder_lists_its_pictures_only() {
        let dir = Dir::new("list", &["b.png", "a.JPG", ".hidden.png", "notes.txt", "c10.gif", "c9.webp"]);
        assert_eq!(Dir::names(&list(&dir.0).unwrap()), ["a.JPG", "b.png", "c9.webp", "c10.gif"]);
        assert!(list(&dir.0.join("missing")).is_err());
    }

    #[test]
    fn a_folder_opens_at_its_first_picture_and_a_file_at_itself() {
        let dir = Dir::new("open", &["b.png", "a.png", "c.png", "notes.txt", ".hidden.png"]);
        let open = |name: &str| open(&dir.0.join(name)).map(|l| (Dir::names(&l.files), l.index));
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(open(""), Ok((names(&["a.png", "b.png", "c.png"]), 0)));
        assert_eq!(open("c.png"), Ok((names(&["a.png", "b.png", "c.png"]), 2)));
        assert_eq!(open("./b.png"), Ok((names(&["a.png", "b.png", "c.png"]), 1)));
        // Not in the listing: shown in its place by name, for the loader to say what is wrong.
        assert_eq!(open("b2.png"), Ok((names(&["a.png", "b.png", "b2.png", "c.png"]), 2)));
        assert_eq!(open("notes.txt"), Ok((names(&["a.png", "b.png", "c.png", "notes.txt"]), 3)));
        assert_eq!(open(".hidden.png"), Ok((names(&[".hidden.png", "a.png", "b.png", "c.png"]), 0)));
        assert_eq!(open("missing/x.png"), Ok((names(&["x.png"]), 0)));
        // A folder with nothing to show says so.
        assert!(open("sub.png").unwrap_err().ends_with("sub.png: no images in this folder"));
    }

    #[test]
    fn there_is_no_picture_past_either_end() {
        assert_eq!([step(0, 3, -1), step(0, 3, 1), step(1, 3, 1), step(2, 3, 1), step(2, 3, -1)], [None, Some(1), Some(2), None, Some(1)]);
        assert_eq!([step(0, 0, 1), step(0, 1, 1), step(5, 9, -9)], [None, None, None]);
    }
}
