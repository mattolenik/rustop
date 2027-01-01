//! The system's fonts for what the house font and egui's own cannot draw: for a program that shows
//! any text, as a file manager any name. Only a program that calls [`system_fonts`] pays for it.

use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{Context, FallbackRequest, FontData, FontFamily, FontInsert, FontPriority, InsertFontFamily};

/// How fontconfig is asked to print a font: the file last, since a path can hold a tab.
const FORMAT: &str = "%{index}\t%{color}\t%{charset}\t%{file}\n";

/// A font file as fontconfig tells of it.
#[derive(Debug, PartialEq)]
struct Found {
    file: PathBuf,
    /// Which face of a collection.
    index: u32,
    /// The characters it has, each range with both its ends.
    ranges: Vec<(u32, u32)>,
}

/// What `fc-match -s` printed with [`FORMAT`], in its order, which is the system's order of fallbacks.
/// Without the colour fonts: egui draws their glyphs blank.
fn parse(out: &str) -> Vec<Found> {
    let font = |line: &str| {
        let mut fields = line.splitn(4, '\t');
        let (index, color, charset, file) = (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
        let range = |range: &str| {
            let (from, to) = range.split_once('-').unwrap_or((range, range));
            Some((u32::from_str_radix(from, 16).ok()?, u32::from_str_radix(to, 16).ok()?))
        };
        // A named instance of a variable font has its number in the upper half.
        let index = index.parse::<u32>().ok()? & 0xffff;
        (color != "True" && file.starts_with('/')).then(|| Found { file: file.into(), index, ranges: charset.split(' ').filter_map(range).collect() })
    };
    out.lines().filter_map(font).collect()
}

/// The first of them that has `c`.
fn choose(found: &[Found], c: char) -> Option<&Found> {
    found.iter().find(|font| font.ranges.iter().any(|(from, to)| (*from..=*to).contains(&(c as u32))))
}

/// Whether the user can write to a file of this mode and owner where it lies, or a group or everybody can: a font
/// of the user's own (`~/.local/share/fonts`, `~/.fonts`), as against the system's, which only a package replaces.
fn may_write(mode: u32, owner: u32, user: u32) -> bool {
    user == 0 || mode & 0o022 != 0 || (owner == user && mode & 0o200 != 0)
}

/// What egui reads a font from.
type Bytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A font file's bytes. One that the user cannot write to is mapped. One that can be written to where it lies is
/// read: cut short under a mapping, the next glyph read from it would end the program (SIGBUS), and a font the
/// user keeps is one the user changes.
pub(crate) fn bytes(file: &Path) -> Option<Bytes> {
    let facts = std::fs::metadata(file).ok()?;
    // SAFETY: it takes nothing and cannot fail.
    if may_write(facts.mode(), facts.uid(), unsafe { libc::geteuid() }) {
        return Some(Arc::new(std::fs::read(file).ok()?));
    }
    Some(Arc::new(Map::of(file)?))
}

/// A file in memory, of which only the pages that are read are: a font of 20 MB costs what its glyphs drawn take.
struct Map(*const u8, usize);

// The pages are only ever read.
unsafe impl Send for Map {}
unsafe impl Sync for Map {}

impl Map {
    fn of(file: &Path) -> Option<Map> {
        let file = File::open(file).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok().filter(|len| *len > 0)?;
        // SAFETY: a new private, read-only mapping of an open file; the kernel picks its place.
        let at = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
        (at != libc::MAP_FAILED).then_some(Map(at.cast(), len))
    }
}

impl AsRef<[u8]> for Map {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: mapped in `of` for this length, and until it is dropped. Only a file that the user cannot write to is
        // mapped (`bytes`): such a one is replaced by a new one under its name, never cut short where it lies, and an
        // upgrade leaves these pages as they are.
        unsafe { std::slice::from_raw_parts(self.0, self.1) }
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: the mapping made in `of`, which nothing refers to any more.
        unsafe { libc::munmap(self.0.cast_mut().cast(), self.1) };
    }
}

/// Has egui draw what its own fonts lack with the system's: asked for as a character is first met that none of them
/// has, and only then is that font's file mapped, or read if it is one of the user's own. Call it once, after [`crate::init`]. It answers at once: fontconfig
/// is asked on a thread, and what was drawn as a box before it answered is drawn again.
// shortcut: emoji that only a colour font has stay boxes; call `colour_emoji` too where they matter.
pub fn system_fonts(ctx: &Context) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        // (Long: the first time in a session fontconfig may have to read every font.)
        if let Ok(out) = crate::run(&["fc-match", "-s", "-f", FORMAT, "sans"], Duration::from_secs(60)) {
            ctx.add_font_provider(Arc::new(provider(parse(&out))));
        }
    });
}

/// Answers egui with the first of `found` that has the character it lacks.
fn provider(found: Vec<Found>) -> impl Fn(&FallbackRequest<'_>) -> Option<FontInsert> + Send + Sync {
    // A collection's file is mapped or read once for all its faces.
    let maps: Mutex<HashMap<PathBuf, Bytes>> = Mutex::default();
    move |request| {
        let font = choose(&found, request.cluster.chars().next()?)?;
        let mut maps = maps.lock().unwrap_or_else(PoisonError::into_inner);
        let map = match maps.get(&font.file) {
            Some(map) => map.clone(),
            None => maps.entry(font.file.clone()).or_insert(bytes(&font.file)?).clone(),
        };
        let families = [FontFamily::Proportional, FontFamily::Monospace].map(|family| InsertFontFamily { family, priority: FontPriority::Lowest });
        Some(FontInsert { name: format!("{}#{}", font.file.display(), font.index), data: FontData::from_blob(map, font.index), families: families.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `fc-match -s -f FORMAT sans` prints: the fonts for Latin first, a collection's second face, a colour font.
    const OUT: &str = "0\tFalse\t20-7e a0-17f 394\t/usr/share/fonts/noto/NotoSans-Regular.ttf\n\
        0\tFalse\t20-7e a0-17f\t/usr/share/fonts/TTF/DejaVuSans-Bold.ttf\n\
        1\tFalse\t20-7e 3041-3096 4e00-9fff ac00-d7a3\t/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc\n\
        0\tTrue\t23 2a 1f389 1f600-1f64f\t/usr/share/fonts/noto/NotoColorEmoji.ttf\n\
        0\tFalse\t20 5d0-5ea\t/usr/share/fonts/noto/NotoSansHebrew-Regular.ttf\n\
        65536\tFalse\t20 600-6ff\t/usr/share/fonts/a\ttab/Arabic[wght].ttf\n\
        0\tFalse\t1f389\t/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf\n\
        nonsense\n\
        0\tFalse\t41\trelative.ttf\n";

    #[test]
    fn the_fonts_that_fontconfig_lists() {
        let found = parse(OUT);
        let files: Vec<&str> = found.iter().filter_map(|font| font.file.file_name()?.to_str()).collect();
        assert_eq!(files, ["NotoSans-Regular.ttf", "DejaVuSans-Bold.ttf", "NotoSansCJK-Regular.ttc", "NotoSansHebrew-Regular.ttf", "Arabic[wght].ttf", "NotoSansSymbols2-Regular.ttf"]);
        assert_eq!(found[0], Found { file: "/usr/share/fonts/noto/NotoSans-Regular.ttf".into(), index: 0, ranges: vec![(0x20, 0x7e), (0xa0, 0x17f), (0x394, 0x394)] });
        assert_eq!((found[2].index, found[4].index, &found[4].file), (1, 0, &PathBuf::from("/usr/share/fonts/a\ttab/Arabic[wght].ttf")));
    }

    #[test]
    fn the_first_font_that_has_a_character() {
        let found = parse(OUT);
        let file = |c: char| choose(&found, c).and_then(|font| font.file.file_name()?.to_str());
        for (c, want) in [('Δ', "NotoSans-Regular.ttf"), ('日', "NotoSansCJK-Regular.ttc"), ('の', "NotoSansCJK-Regular.ttc"), ('한', "NotoSansCJK-Regular.ttc"), ('ש', "NotoSansHebrew-Regular.ttf"), ('ع', "Arabic[wght].ttf")] {
            assert_eq!(file(c), Some(want), "{c}");
        }
        // Not from the colour font, which was listed before one that can be drawn; and none has Thai.
        assert_eq!((file('🎉'), file('😀'), file('ก')), (Some("NotoSansSymbols2-Regular.ttf"), None, None));
    }

    #[test]
    fn a_file_is_mapped_whole() {
        let file = std::env::temp_dir().join(format!("rustop-common-font-{}", std::process::id()));
        std::fs::write(&file, b"not a font, but bytes").unwrap();
        assert_eq!(Map::of(&file).unwrap().as_ref(), b"not a font, but bytes");
        std::fs::write(&file, b"").unwrap();
        assert!(Map::of(&file).is_none() && Map::of(Path::new("/nonexistent/font")).is_none());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn only_a_file_that_the_user_cannot_write_to_is_mapped() {
        // The system's fonts, as packages install them; and root's own are root's to write.
        assert!(!may_write(0o644, 0, 1000) && !may_write(0o444, 1000, 1000) && may_write(0o644, 0, 0));
        // The user's own (`~/.local/share/fonts`), and what a group or everybody may write.
        assert!(may_write(0o644, 1000, 1000) && may_write(0o600, 1000, 1000) && may_write(0o664, 0, 1000) && may_write(0o646, 0, 1000));
        // Written over where it lies, a file that was read is as it was read.
        let file = std::env::temp_dir().join(format!("rustop-common-font-own-{}", std::process::id()));
        std::fs::write(&file, b"the user's own font").unwrap();
        let held = bytes(&file).unwrap();
        std::fs::File::create(&file).unwrap();
        assert_eq!((*held).as_ref(), b"the user's own font");
        assert!(bytes(Path::new("/nonexistent/font")).is_none());
        std::fs::remove_file(&file).unwrap();
    }

    /// The computer's own fonts: run by hand.
    #[test]
    #[ignore]
    fn the_system_s_fonts_have_other_scripts() {
        let out = crate::run(&["fc-match", "-s", "-f", FORMAT, "sans"], Duration::from_secs(60)).unwrap();
        let ctx = Context::default();
        let draw = |ui: &mut egui::Ui| assert!(!ui.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), '日')), "egui's own have none of them");
        ctx.run_ui(Default::default(), draw).textures_delta.clear();
        ctx.add_font_provider(Arc::new(provider(parse(&out))));
        let names = "日本語のファイル名 中文 한국어 العربية עברית ภาษาไทย हिन्दी";
        let font = egui::FontId::proportional(14.0);
        let draw = |ui: &mut egui::Ui| {
            // (Asked whether it has one, egui looks for a font that does.)
            let missing: String = names.chars().filter(|c| !ui.fonts_mut(|f| f.has_glyph(&font, *c))).collect();
            assert_eq!(missing, "");
        };
        ctx.run_ui(Default::default(), draw).textures_delta.clear();
    }
}
