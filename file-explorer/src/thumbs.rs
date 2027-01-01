//! Thumbnails by the freedesktop standard: the cache that all programs share, read and written;
//! pictures scaled here, and other types drawn by the installed thumbnailers, on a thread.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufReader, Write};
use std::panic::AssertUnwindSafe;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions, load::SizedTexture};
use rustop_common::dialog::files::places::{NETWORK, mounts};
use rustop_common::icons;

use crate::entry::{Entry, Kind};
use crate::settings::Settings;
use crate::{apps, svg, volumes};

/// How long a thumbnailer may take.
const LIMIT: Duration = if cfg!(test) { Duration::from_secs(3) } else { Duration::from_secs(10) };
/// What the file that a thumbnailer is to write is called, before a number and `.png`; and how old one is that was
/// left behind: its window was closed, or the program killed, while the thumbnailer ran.
const TEMP: &str = ".rustop-file-explorer-";
const LEFT_BEHIND: Duration = Duration::from_secs(3600);
/// The most bytes that the textures take, and what one counts for beyond its pixels: a file
/// without a thumbnail is remembered too.
const MOST: usize = 96 << 20;
const SLOT: usize = 512;
/// What the picture loader reads.
pub const PICTURES: [&str; 5] = ["image/png", "image/jpeg", "image/gif", "image/webp", "image/svg+xml"];

/// A file's URI as GLib writes it, which the thumbnail's name is made of. (`places::to_uri` escapes more.)
pub fn uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,=:@/".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    Normal,
    Large,
    XLarge,
    XXLarge,
}

impl Size {
    /// The smallest that has so many pixels a side, or the largest.
    pub fn for_pixels(px: u32) -> Size {
        [Size::Normal, Size::Large, Size::XLarge].into_iter().find(|size| px <= size.pixels()).unwrap_or(Size::XXLarge)
    }

    pub fn pixels(self) -> u32 {
        match self {
            Size::Normal => 128,
            Size::Large => 256,
            Size::XLarge => 512,
            Size::XXLarge => 1024,
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Size::Normal => "normal",
            Size::Large => "large",
            Size::XLarge => "x-large",
            Size::XXLarge => "xx-large",
        }
    }
}

fn file_in(cache: &Path, folder: &str, uri: &str) -> PathBuf {
    cache.join("thumbnails").join(folder).join(format!("{:x}.png", md5::compute(uri)))
}

pub fn cache_file(cache: &Path, uri: &str, size: Size) -> PathBuf {
    file_in(cache, size.folder(), uri)
}

/// Where it is remembered that a file has no thumbnail, since making one failed.
pub fn fail_file(cache: &Path, uri: &str) -> PathBuf {
    file_in(cache, "fail/rustop-file-explorer", uri)
}

/// Which file a thumbnail is of, and as it was when.
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub uri: String,
    pub mtime: i64,
    pub size: Option<u64>,
}

/// A thumbnail in the cache; None for any other file.
pub fn read(file: &Path) -> Option<(Meta, ColorImage)> {
    let mut decoder = png::Decoder::new(BufReader::new(fs::File::open(file).ok()?));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut png = decoder.read_info().ok()?;
    let (width, height) = png.info().size();
    if width.max(height) > Size::XXLarge.pixels() {
        return None;
    }
    let mut bytes = vec![0; png.output_buffer_size()?];
    let frame = png.next_frame(&mut bytes).ok()?;
    let _ = png.finish(); // the fields may come after the picture
    let info = png.info();
    let field = |key: &str| {
        let plain = info.uncompressed_latin1_text.iter().find(|t| t.keyword == key).map(|t| t.text.clone());
        let packed = || info.compressed_latin1_text.iter().find(|t| t.keyword == key)?.get_text().ok();
        let utf8 = || info.utf8_text.iter().find(|t| t.keyword == key)?.get_text().ok();
        plain.or_else(packed).or_else(utf8)
    };
    let meta = Meta { uri: field("Thumb::URI")?, mtime: field("Thumb::MTime")?.trim().parse().ok()?, size: field("Thumb::Size").and_then(|size| size.trim().parse().ok()) };
    let pixels = match frame.color_type {
        png::ColorType::Rgba => bytes.as_chunks::<4>().0.iter().map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])).collect(),
        png::ColorType::GrayscaleAlpha => bytes.as_chunks::<2>().0.iter().map(|p| Color32::from_rgba_unmultiplied(p[0], p[0], p[0], p[1])).collect(),
        _ => return None,
    };
    Some((meta, ColorImage::new([width as usize, height as usize], pixels)))
}

/// Whether a thumbnail is of this file as it is now.
pub fn valid(meta: &Meta, uri: &str, mtime: i64, size: u64) -> bool {
    meta.uri == uri && meta.mtime == mtime && meta.size.is_none_or(|was| was == size)
}

fn make_folder(folder: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// For a temporary name: no two are written at once under one, by two threads or by a thumbnailer that was given up.
fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Puts a thumbnail in the cache, whole or not at all.
pub fn write(file: &Path, image: &ColorImage, meta: &Meta) -> io::Result<()> {
    let [width, height] = image.resolution();
    let mut bytes = Vec::new();
    let mut png = png::Encoder::new(&mut bytes, width as u32, height as u32);
    png.set_color(png::ColorType::Rgba);
    png.set_compression(png::Compression::Fast);
    png.add_text_chunk("Thumb::URI".into(), meta.uri.clone())?;
    png.add_text_chunk("Thumb::MTime".into(), meta.mtime.to_string())?;
    if let Some(size) = meta.size {
        png.add_text_chunk("Thumb::Size".into(), size.to_string())?;
    }
    png.add_text_chunk("Software".into(), "rustop file-explorer".into())?;
    let pixels: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
    let mut png = png.write_header()?;
    png.write_image_data(&pixels)?;
    png.finish()?;

    make_folder(file.parent().unwrap_or(Path::new("/")))?;
    let temp = file.with_extension(format!("{}.tmp", unique()));
    let put = || {
        fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temp)?.write_all(&bytes)?;
        fs::rename(&temp, file)
    };
    let done = put();
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    done
}

/// A program that draws thumbnails of some types.
pub struct Thumbnailer {
    pub mimes: Vec<String>,
    pub exec: String,
    pub try_exec: Option<String>,
}

/// Of the text of a `.thumbnailer` file.
pub fn parse_thumbnailer(text: &str) -> Option<Thumbnailer> {
    let group = || text.lines().map(str::trim).skip_while(|line| *line != "[Thumbnailer Entry]").skip(1).take_while(|line| !line.starts_with('['));
    let value = |key: &str| group().filter_map(|line| line.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty());
    let mimes = value("MimeType")?.split(';').map(str::trim).filter(|mime| !mime.is_empty()).map(str::to_owned).collect();
    Some(Thumbnailer { mimes, exec: value("Exec")?, try_exec: value("TryExec") })
}

/// The words of a command line; quotes keep one together.
fn words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The program and its arguments. The line is split before the names are put in, so whatever is in them stays one argument.
pub fn command(t: &Thumbnailer, input: &Path, output: &Path, px: u32) -> Vec<OsString> {
    let fill = |word: String| {
        let mut out = Vec::new();
        let mut rest = word.as_bytes();
        while let Some((&b, after)) = rest.split_first() {
            let put = match after.first().filter(|_| b == b'%') {
                Some(b'i') => input.as_os_str().as_bytes().to_vec(),
                Some(b'o') => output.as_os_str().as_bytes().to_vec(),
                Some(b'u') => uri(input).into_bytes(),
                Some(b's') => px.to_string().into_bytes(),
                Some(b'%') => vec![b'%'],
                _ => {
                    out.push(b);
                    rest = after;
                    continue;
                }
            };
            out.extend(put);
            rest = &after[1..];
        }
        OsString::from_vec(out)
    };
    words(&t.exec).into_iter().map(fill).collect()
}

/// Whether a thumbnailer's program is there, and may be run.
fn installed(t: &Thumbnailer) -> bool {
    t.try_exec.clone().or_else(|| words(&t.exec).into_iter().next()).is_some_and(|program| apps::installed(&program))
}

/// Those installed, the user's own first: in every folder that programs put their data in, Flatpak's and Nix's too.
fn thumbnailers() -> Vec<Thumbnailer> {
    thumbnailers_in(&icons::data_dirs("thumbnailers"))
}

fn thumbnailers_in(folders: &[PathBuf]) -> Vec<Thumbnailer> {
    let mut found = Vec::new();
    for folder in folders {
        let mut files: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|file| file.path()).collect();
        files.retain(|file| file.extension().is_some_and(|e| e == "thumbnailer"));
        files.sort();
        found.extend(files.iter().filter_map(|file| parse_thumbnailer(&fs::read_to_string(file).ok()?)));
    }
    found
}

/// Whether a file is on another computer, by the text of `volumes::mount_table`.
fn far(mountinfo: &str, path: &Path) -> bool {
    let mut parts = path.strip_prefix("/run/user").into_iter().flatten();
    if parts.nth(1).is_some_and(|part| part == "gvfs") {
        return true;
    }
    // The innermost mount it is on, and of several at one place the last.
    let on = mounts(mountinfo).filter(|(mount, _)| path.starts_with(mount)).max_by_key(|(mount, _)| mount.components().count());
    on.is_some_and(|(_, kind)| NETWORK.contains(&kind))
}

/// A thumbnail that is wanted.
#[derive(Clone, Debug, PartialEq)]
struct Job {
    path: PathBuf,
    size: Size,
    stamp: Stamp,
    mime: String,
}

/// The time and the size a file was listed with: with others it is another file.
type Stamp = (Option<SystemTime>, u64);

/// What the thread makes thumbnails with.
struct Maker {
    cache: PathBuf,
    /// The most bytes a file may have.
    limit: u64,
    thumbnailers: Vec<Thumbnailer>,
}

impl Maker {
    /// The thumbnail in the cache, or else a new one, which is put there.
    fn make(&self, job: &Job) -> Option<ColorImage> {
        // Before anything asks a file system that may hang.
        let table = volumes::mount_table();
        if far(&table, &job.path) {
            return None;
        }
        let real = job.path.canonicalize().ok()?;
        let own = self.cache.join("thumbnails");
        if far(&table, &real) || real.starts_with(own.canonicalize().unwrap_or(own)) {
            return None;
        }
        let facts = fs::metadata(&real).ok()?;
        // (Opened, since one that may not be read has not failed for good.)
        if !facts.is_file() || facts.len() > self.limit || fs::File::open(&real).is_err() {
            return None;
        }
        let meta = Meta { uri: uri(&job.path), mtime: facts.mtime(), size: Some(facts.len()) };
        let cached = |file: &Path| read(file).filter(|(was, _)| valid(was, &meta.uri, meta.mtime, facts.len())).map(|(_, image)| image);
        let (file, failed) = (cache_file(&self.cache, &meta.uri, job.size), fail_file(&self.cache, &meta.uri));
        if let Some(image) = cached(&file) {
            return Some(image);
        }
        let ours = PICTURES.contains(&job.mime.as_str());
        // An SVG is the program's own to draw, in a child with limits, or nobody's: what that child was ended for is not
        // handed to a thumbnailer, which has no such limits. Nor is a packed one, which the child does not unpack.
        let svg = ["image/svg+xml", "image/svg+xml-compressed"].contains(&job.mime.as_str());
        let by = self.thumbnailers.iter().find(|t| !svg && t.mimes.contains(&job.mime) && installed(t));
        if (!ours && by.is_none()) || cached(&failed).is_some() {
            return None;
        }
        let px = job.size.pixels();
        // A picture that makes the decoder panic must not cost the others theirs.
        // (An SVG is drawn by a child, which can do worse than panic.)
        // What was not started, or was stopped while it was still at it, on a busy machine say, tells nothing of the file.
        let unsure = Cell::new(false);
        let drawn = |path: &Path| svg::load(path, px).inspect_err(|e| unsure.set(unsure.get() || e == svg::UNSURE)).ok();
        let load = |path: &Path| std::panic::catch_unwind(AssertUnwindSafe(|| drawn(path))).ok().flatten();
        let image = ours.then(|| load(&job.path)).flatten().or_else(|| self.run(by?, &job.path, px, load, &unsure));
        // If it was written to meanwhile, this is of neither.
        if fs::metadata(&real).is_ok_and(|now| (now.mtime(), now.len()) == (facts.mtime(), facts.len())) {
            // Without a cache it is made again the next time.
            let _ = match &image {
                Some(image) => write(&file, image, &meta),
                None if unsure.get() => Ok(()),
                None => write(&failed, &ColorImage::filled([1, 1], Color32::TRANSPARENT), &meta),
            };
        }
        image
    }

    fn run(&self, by: &Thumbnailer, input: &Path, px: u32, load: impl Fn(&Path) -> Option<ColorImage>, unsure: &Cell<bool>) -> Option<ColorImage> {
        let folder = self.cache.join("thumbnails");
        make_folder(&folder).ok()?;
        let output = folder.join(format!("{TEMP}{}.png", unique()));
        // (Tied to this thread: a thumbnailer whose window is gone draws for nobody.)
        let argv = command(by, input, &output, px);
        let done = rustop_common::run_tied(&argv, LIMIT);
        if let Err(why) = &done {
            // (Not started, it has the system's words, with their number, which a thumbnailer's own have not.)
            let unstarted = argv.first().is_some_and(|name| why.starts_with(&format!("{}: ", name.display()))) && why.contains("(os error ");
            unsure.set(why == "timed out" || unstarted);
        }
        let image = done.ok().and_then(|_| load(&output));
        let _ = fs::remove_file(&output);
        image
    }
}

/// Takes away the files that thumbnailers were to write for a window of this program that is long gone: plain files of
/// that name (`TEMP`) in the cache's folder, as of `now`.
fn clear_left_behind(folder: &Path, now: SystemTime) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name();
        let ours = name.as_bytes().starts_with(TEMP.as_bytes()) && name.as_bytes().ends_with(b".png");
        let old = |facts: fs::Metadata| facts.is_file() && facts.modified().is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > LEFT_BEHIND));
        if ours && file.metadata().is_ok_and(old) {
            let _ = fs::remove_file(file.path());
        }
    }
}

/// Between the window and the thread.
#[derive(Default)]
struct Queue {
    /// What is in view and has none yet.
    jobs: VecDeque<Job>,
    doing: Option<Job>,
    done: Vec<(Job, Option<ColorImage>)>,
    /// The window is gone.
    over: bool,
}

type Shared = Arc<(Mutex<Queue>, Condvar)>;

fn lock(shared: &Shared) -> MutexGuard<'_, Queue> {
    shared.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// One at a time, until the window is gone.
fn serve(shared: &Shared, ctx: &egui::Context, maker: &Maker) {
    loop {
        let mut queue = lock(shared);
        let job = loop {
            if queue.over {
                return;
            }
            match queue.jobs.pop_front() {
                Some(job) => break job,
                None => queue = shared.1.wait(queue).unwrap_or_else(|e| e.into_inner()),
            }
        };
        queue.doing = Some(job.clone());
        drop(queue);
        let image = std::panic::catch_unwind(AssertUnwindSafe(|| maker.make(&job))).unwrap_or_default();
        let mut queue = lock(shared);
        queue.jobs.retain(|other| *other != job); // two panes may show it
        queue.doing = None;
        queue.done.push((job, image));
        drop(queue);
        ctx.request_repaint();
    }
}

/// The thumbnails of what is in view, as textures.
pub struct Thumbs {
    ctx: egui::Context,
    on: bool,
    shared: Shared,
    /// Asked for since the last frame ended.
    wanted: Vec<Job>,
    known: HashMap<(PathBuf, Size), Slot>,
    /// The bytes they may take.
    most: usize,
}

struct Slot {
    stamp: Stamp,
    /// None: it has no thumbnail.
    texture: Option<TextureHandle>,
    /// The pass it was last drawn in.
    used: u64,
}

impl Slot {
    fn bytes(&self) -> usize {
        // Its mipmaps, each a quarter of the one before, are a third more, which egui does not count.
        SLOT + self.texture.as_ref().map_or(0, |texture| texture.byte_size() * 4 / 3)
    }
}

impl Thumbs {
    /// `cache` is the folder that has `thumbnails` in it. For other settings make another one.
    pub fn new(ctx: egui::Context, cache: PathBuf, settings: &Settings) -> Thumbs {
        let shared = Shared::default();
        if settings.thumbnails {
            let (shared, ctx, limit) = (shared.clone(), ctx.clone(), settings.thumbnail_limit_mb.saturating_mul(1_000_000));
            std::thread::spawn(move || {
                clear_left_behind(&cache.join("thumbnails"), SystemTime::now());
                serve(&shared, &ctx, &Maker { cache, limit, thumbnailers: thumbnailers() })
            });
        }
        Thumbs { ctx, on: settings.thumbnails, shared, wanted: Vec::new(), known: HashMap::new(), most: MOST }
    }

    /// The thumbnail of an entry, for a place `px` pixels a side; None if it has none, or none yet.
    /// One of a file that has changed since stays until there is another.
    pub fn get(&mut self, e: &Entry, mime: &str, px: u32) -> Option<SizedTexture> {
        if !self.on || e.kind != Kind::File || e.broken {
            return None;
        }
        self.receive();
        let (size, stamp) = (Size::for_pixels(px), (e.modified, e.size));
        let slot = self.known.get_mut(&(e.path.clone(), size));
        if slot.as_ref().is_none_or(|slot| slot.stamp != stamp) {
            self.wanted.push(Job { path: e.path.clone(), size, stamp, mime: mime.into() });
        }
        let slot = slot?;
        slot.used = self.ctx.cumulative_pass_nr();
        slot.texture.as_ref().map(SizedTexture::from_handle)
    }

    /// Takes what the thread has made.
    fn receive(&mut self) {
        let done = std::mem::take(&mut lock(&self.shared).done);
        if done.is_empty() {
            return;
        }
        let used = self.ctx.cumulative_pass_nr();
        // Drawn far smaller than they are in a list.
        let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
        for (job, image) in done {
            let texture = image.map(|image| self.ctx.load_texture("thumbnail", image, options));
            self.known.insert((job.path, job.size), Slot { stamp: job.stamp, texture, used });
        }
        let mut bytes: usize = self.known.values().map(Slot::bytes).sum();
        if bytes <= self.most {
            return;
        }
        // What is in view stays, however much that is.
        let mut old: Vec<_> = self.known.iter().filter(|(_, slot)| slot.used + 1 < used).map(|(key, slot)| (slot.used, key.clone())).collect();
        old.sort_by_key(|(used, _)| *used);
        for (_, key) in old {
            if bytes <= self.most {
                break;
            }
            bytes -= self.known.remove(&key).map_or(0, |slot| slot.bytes());
        }
    }

    /// The frame is drawn: what it asked for is what is still to be made.
    pub fn frame_done(&mut self) {
        let mut wanted = std::mem::take(&mut self.wanted);
        let mut queue = lock(&self.shared);
        let Queue { jobs, doing, done, .. } = &mut *queue;
        wanted.retain(|job| doing.as_ref() != Some(job) && !done.iter().any(|(other, _)| other == job));
        *jobs = wanted.into();
        if !jobs.is_empty() {
            self.shared.1.notify_one();
        }
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        lock(&self.shared).over = true;
        self.shared.1.notify_one();
        // A test takes its window's folder away next: the thumbnail that is still being made would be written into it
        // after that, and leave it behind. (No other is begun: the window is gone. And none takes longer than this.)
        #[cfg(test)]
        for _ in 0..5000 {
            if lock(&self.shared).doing.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Dir;
    use crate::entry::Kind;
    use egui::Color32;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::PermissionsExt;

    /// A folder of this module's tests.
    fn dir(tag: &str) -> Dir {
        Dir::new(&format!("thumbs-{tag}"))
    }

    fn meta(uri: &str) -> Meta {
        Meta { uri: uri.into(), mtime: 1_700_000_000, size: Some(1234) }
    }

    #[test]
    fn the_standards_example() {
        let uri = "file:///home/jens/photos/me.png";
        assert_eq!(cache_file("/c".as_ref(), uri, Size::Normal), Path::new("/c/thumbnails/normal/c6ee772d9e49320e97ec29a7eb5b1697.png"));
        assert_eq!(cache_file("/c".as_ref(), uri, Size::XXLarge), Path::new("/c/thumbnails/xx-large/c6ee772d9e49320e97ec29a7eb5b1697.png"));
        assert_eq!(fail_file("/c".as_ref(), uri), Path::new("/c/thumbnails/fail/rustop-file-explorer/c6ee772d9e49320e97ec29a7eb5b1697.png"));
    }

    #[test]
    fn uris_as_glib_writes_them() {
        assert_eq!(uri("/a b/(1)+x,y.png".as_ref()), "file:///a%20b/(1)+x,y.png");
        assert_eq!(uri("/ü#?".as_ref()), "file:///%C3%BC%23%3F");
        assert_eq!(uri("/!$&'()*+,;=:@-._~/[%]\"\n".as_ref()), "file:///!$&'()*+,%3B=:@-._~/%5B%25%5D%22%0A");
        assert_eq!(uri(&PathBuf::from(OsString::from_vec(b"/\xff\xfe".to_vec()))), "file:///%FF%FE");
    }

    #[test]
    fn a_round_trip_through_the_cache() {
        let t = dir("round");
        let file = cache_file(&t.0, "file:///x", Size::Large);
        let mut image = ColorImage::filled([5, 3], Color32::from_rgb(200, 100, 50));
        image.pixels_mut()[4] = Color32::TRANSPARENT;
        write(&file, &image, &meta("file:///x")).unwrap();
        let (was, read) = read(&file).unwrap();
        assert_eq!(was, meta("file:///x"));
        assert_eq!(read, image);
        // Nobody else's to read, and no other file is left beside it.
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&file), mode(file.parent().unwrap()), mode(&t.0.join("thumbnails"))), (0o600, 0o700, 0o700));
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn the_fields_of_other_programs() {
        let t = dir("fields");
        let file = t.0.join("x.png");
        type Add = fn(&mut png::Encoder<'_, fs::File>, &str, &str);
        let kinds: [Add; 3] = [
            |png, key, value| png.add_text_chunk(key.into(), value.into()).unwrap(),
            |png, key, value| png.add_ztxt_chunk(key.into(), value.into()).unwrap(),
            |png, key, value| png.add_itxt_chunk(key.into(), value.into()).unwrap(),
        ];
        for add in kinds {
            // In grey, without a size.
            let mut png = png::Encoder::new(fs::File::create(&file).unwrap(), 2, 1);
            png.set_color(png::ColorType::Grayscale);
            add(&mut png, "Thumb::URI", "file:///x");
            add(&mut png, "Thumb::MTime", "7");
            png.write_header().unwrap().write_image_data(&[0, 255]).unwrap();
            let (meta, image) = read(&file).unwrap();
            assert_eq!(meta, Meta { uri: "file:///x".into(), mtime: 7, size: None });
            assert_eq!(image.pixels(), [Color32::BLACK, Color32::WHITE]);
        }
        // More than a thumbnail can be.
        write(&file, &ColorImage::filled([1025, 1], Color32::RED), &meta("file:///x")).unwrap();
        assert!(read(&file).is_none());
    }

    #[test]
    fn valid_only_for_the_same_file() {
        let m = meta("file:///x");
        assert!(valid(&m, "file:///x", 1_700_000_000, 1234));
        assert!(!valid(&m, "file:///x", 1_700_000_001, 1234));
        assert!(!valid(&m, "file:///x", 1_700_000_000, 1235));
        assert!(!valid(&m, "file:///y", 1_700_000_000, 1234));
        assert!(valid(&Meta { size: None, ..m }, "file:///x", 1_700_000_000, 1235));
    }

    #[test]
    fn a_png_without_fields_is_no_thumbnail() {
        let t = dir("plain");
        let file = t.0.join("x.png");
        let mut png = png::Encoder::new(fs::File::create(&file).unwrap(), 1, 1);
        png.set_color(png::ColorType::Rgb);
        png.write_header().unwrap().write_image_data(&[1, 2, 3]).unwrap();
        assert!(read(&file).is_none());
        fs::write(&file, "no picture").unwrap();
        assert!(read(&file).is_none() && read(&t.0.join("missing")).is_none());
    }

    #[test]
    fn thumbnailer_entries() {
        let text = "[Thumbnailer Entry]\nTryExec=ffmpegthumbnailer\nExec=ffmpegthumbnailer -i %i -o %o -s %s -f\nMimeType=video/mp4;video/x-matroska;\n[Other]\nExec=other\n";
        let t = parse_thumbnailer(text).unwrap();
        assert_eq!((t.mimes.join(" "), t.try_exec.as_deref()), ("video/mp4 video/x-matroska".into(), Some("ffmpegthumbnailer")));
        let line = |exec: &str, input: &str| {
            let t = Thumbnailer { mimes: Vec::new(), exec: exec.into(), try_exec: None };
            command(&t, input.as_ref(), "/o.png".as_ref(), 256).into_iter().map(|arg| arg.into_string().unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(line(&t.exec, "/a b/%s \"c\".mp4"), ["ffmpegthumbnailer", "-i", "/a b/%s \"c\".mp4", "-o", "/o.png", "-s", "256", "-f"]);
        assert_eq!(line("t --in=%u  '%i x' \"a  b\" '' 100%% %x %", "/a b"), ["t", "--in=file:///a%20b", "/a b x", "a  b", "", "100%", "%x", "%"]);
        let odd = PathBuf::from(OsString::from_vec(b"/\xff".to_vec()));
        assert_eq!(command(&t, &odd, "/o".as_ref(), 1)[2], odd);
        for none in ["", "Exec=x\nMimeType=a/b", "[Thumbnailer Entry]\nExec=x", "[Thumbnailer Entry]\nMimeType=a/b", "[Thumbnailer Entry]\nExec= \nMimeType=a/b"] {
            assert!(parse_thumbnailer(none).is_none(), "{none}");
        }
    }

    #[test]
    fn sizes() {
        assert_eq!([96, 128, 129, 200, 512, 600, 5000].map(Size::for_pixels), [Size::Normal, Size::Normal, Size::Large, Size::Large, Size::XLarge, Size::XXLarge, Size::XXLarge]);
        assert_eq!([Size::Normal, Size::Large, Size::XLarge, Size::XXLarge].map(Size::pixels), [128, 256, 512, 1024]);
    }

    #[test]
    fn another_computer_s_files() {
        let table = "1 0 0:1 / / rw - btrfs /dev/x rw\n2 1 0:2 / /srv/nas rw - cifs //nas rw\n3 2 0:3 / /srv/nas/disk rw - ext4 /dev/y rw\n4 1 0:4 / /srv/my\\040ssh rw - fuse.sshfs h: rw\n5 1 0:5 / /srv/cloud rw - fuse.rclone r: rw\n";
        let far = |path: &str| far(table, path.as_ref());
        assert!(far("/srv/nas/a") && far("/srv/my ssh/a") && far("/run/user/1000/gvfs/smb/a") && far("/srv/cloud/a"));
        assert!(!far("/srv/nasty/a") && !far("/srv/nas/disk/a") && !far("/run/user/1000/a") && !far("/a"));
    }

    fn picture(path: &Path, side: usize, ink: Color32) {
        write(path, &ColorImage::filled([side, side / 2], ink), &meta("")).unwrap();
    }

    fn job(path: PathBuf, mime: &str) -> Job {
        Job { path, size: Size::Normal, stamp: (None, 0), mime: mime.into() }
    }

    #[test]
    fn a_picture_is_made_once_and_then_read() {
        let t = dir("made");
        let maker = Maker { cache: t.0.join("cache"), limit: 1 << 20, thumbnailers: Vec::new() };
        let odd = t.0.join(OsString::from_vec(b"-\xff\n%.png".to_vec()));
        picture(&odd, 400, Color32::RED);
        assert_eq!(maker.make(&job(odd.clone(), "image/png")).unwrap().resolution(), [128, 64]);
        // Whatever is in the cache for it counts, as long as it is for the file as it is.
        let file = cache_file(&maker.cache, &uri(&odd), Size::Normal);
        let (fields, _) = read(&file).unwrap();
        write(&file, &ColorImage::filled([9, 9], Color32::BLUE), &fields).unwrap();
        assert_eq!(maker.make(&job(odd.clone(), "image/png")).unwrap().resolution(), [9, 9]);
        picture(&odd, 200, Color32::RED);
        assert_eq!(maker.make(&job(odd, "image/png")).unwrap().resolution(), [128, 64]);

        // Never: a folder's, one of the cache's own, one through a link to it, one over the limit.
        fs::create_dir(t.0.join("d.png")).unwrap();
        std::os::unix::fs::symlink(&file, t.0.join("link.png")).unwrap();
        for never in [t.0.join("d.png"), file, t.0.join("link.png"), t.0.join("missing.png")] {
            assert!(maker.make(&job(never, "image/png")).is_none());
        }
        picture(&t.0.join("big.png"), 300, Color32::RED);
        assert!(Maker { limit: 10, ..maker }.make(&job(t.0.join("big.png"), "image/png")).is_none());
        assert!(!t.0.join("cache/thumbnails/fail").exists(), "none of these is a failure");
    }

    #[test]
    fn an_svg_is_drawn_by_a_child_and_one_without_end_costs_the_next_nothing() {
        let t = dir("svg");
        // A thumbnailer for SVG is installed, as gdk-pixbuf's is: what the program itself would not draw is not handed
        // on to it, which has none of the child's limits.
        picture(&t.0.join("drawn.png"), 300, Color32::GREEN);
        let script = t.0.join("draws");
        fs::write(&script, format!("#!/bin/sh\necho ran >>'{0}/ran'\ncp '{0}/drawn.png' \"$2\"\n", t.0.display())).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let theirs = Thumbnailer { mimes: vec!["image/svg+xml".into(), "image/svg+xml-compressed".into()], exec: format!("'{}' %i %o %s", script.display()), try_exec: None };
        let maker = Maker { cache: t.0.join("cache"), limit: 1 << 20, thumbnailers: vec![theirs] };
        let svg = |inside: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32">{inside}</svg>"#);
        // 237 bytes of work without end, as a review found it; and a picture.
        let never = t.file("never.svg", &svg(r#"<filter id="f"><feTurbulence baseFrequency="0.05" numOctaves="2000000000"/></filter><rect width="64" height="32" filter="url(#f)"/>"#));
        let good = t.file("good.svg", &svg(r#"<rect width="64" height="32" fill="red"/>"#));
        let begun = std::time::Instant::now();
        assert!(maker.make(&job(never.clone(), "image/svg+xml")).is_none());
        assert!(begun.elapsed() < svg::LIMIT + Duration::from_secs(5), "{:?}", begun.elapsed());
        // It is remembered, and not drawn again for as long as it is that file.
        let again = std::time::Instant::now();
        assert!(fail_file(&maker.cache, &uri(&never)).exists() && maker.make(&job(never, "image/svg+xml")).is_none());
        assert!(again.elapsed() < Duration::from_secs(2), "{:?}", again.elapsed());
        // The next one has its thumbnail, which is what the program itself would have drawn.
        let image = maker.make(&job(good.clone(), "image/svg+xml")).unwrap();
        assert!(image == icons::load(&good, 128).unwrap() && image[(64, 64)] == Color32::RED);
        // One whose name ends in capitals is an SVG as much, and is drawn here as well.
        let logo = t.file("LOGO.SVG", &svg(r#"<rect width="64" height="32" fill="red"/>"#));
        assert_eq!(maker.make(&job(logo, "image/svg+xml")).map(|image| image[(64, 64)]), Some(Color32::RED));
        // A packed one has its own type: it is not drawn here (it could unpack to any size), nor handed on.
        let packed = t.file("packed.svgz", "\u{1f}");
        assert!(maker.make(&job(packed, "image/svg+xml-compressed")).is_none());
        assert!(installed(&maker.thumbnailers[0]) && !t.0.join("ran").exists(), "the thumbnailer was asked");
    }

    #[test]
    fn what_was_not_tried_to_its_end_is_tried_again() {
        let t = dir("unsure");
        let program = |name: &str, text: &str| {
            let path = t.0.join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Thumbnailer { mimes: vec![format!("x/{name}")], exec: format!("'{}' %i %o", path.display()), try_exec: None }
        };
        // One that is stopped for its time, one that the system does not start, and one that has a word of its own to say.
        let thumbnailers = vec![program("late", "#!/bin/sh\nexec sleep 30\n"), program("unstarted", "#!/no/such/interpreter\n"), program("says", "#!/bin/sh\necho \"$0: no picture in it\" >&2\nexit 1\n")];
        let maker = Maker { cache: t.0.join("cache"), limit: 1 << 20, thumbnailers };
        for (kind, failed) in [("late", false), ("unstarted", false), ("says", true)] {
            let file = t.file(format!("a.{kind}"), "x");
            assert!(maker.make(&job(file.clone(), &format!("x/{kind}"))).is_none());
            assert_eq!(fail_file(&maker.cache, &uri(&file)).exists(), failed, "{kind}");
        }
    }

    #[test]
    fn a_thumbnailer_runs_once_whether_it_fails_or_not() {
        let t = dir("runs");
        picture(&t.0.join("made.png"), 300, Color32::GREEN);
        let script = |name: &str, last: &str| {
            let path = t.0.join(name);
            fs::write(&path, format!("#!/bin/sh\necho \"$3\" >>'{}/ran'\n{last}\n", t.0.display())).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Thumbnailer { mimes: vec![format!("x/{name}")], exec: format!("'{}' %i %o %s", path.display()), try_exec: None }
        };
        let gone = Thumbnailer { mimes: vec!["x/good".into()], exec: "x %i".into(), try_exec: Some("/no/such/program".into()) };
        let thumbnailers = vec![gone, script("good", &format!("cp '{}/made.png' \"$2\"", t.0.display())), script("bad", "exit 1")];
        let maker = Maker { cache: t.0.join("cache"), limit: 1 << 20, thumbnailers };
        let ran = || fs::read_to_string(t.0.join("ran")).unwrap_or_default();
        let file = t.0.join("a b");
        fs::write(&file, "x").unwrap();
        for _ in 0..2 {
            assert_eq!(maker.make(&job(file.clone(), "x/good")).unwrap().resolution(), [128, 64], "scaled down to what was asked for");
        }
        assert_eq!(ran(), "128\n");
        // A type nobody knows is no failure.
        let other = t.0.join("c");
        fs::write(&other, "x").unwrap();
        assert!(maker.make(&job(other.clone(), "x/unknown")).is_none());
        assert!(!fail_file(&maker.cache, &uri(&other)).exists());
        for _ in 0..2 {
            assert!(maker.make(&job(other.clone(), "x/bad")).is_none());
        }
        assert_eq!(ran(), "128\n128\n");
        // Tried again once the file is another.
        fs::write(&other, "xy").unwrap();
        assert!(maker.make(&job(other, "x/bad")).is_none());
        assert_eq!(ran(), "128\n128\n128\n");
        let left = fs::read_dir(t.0.join("cache/thumbnails")).unwrap().filter(|e| e.as_ref().unwrap().file_type().unwrap().is_file()).count();
        assert_eq!(left, 0, "no temporary file is left");
        // A program that may not be run is not there, as one that is missing is not.
        assert!(installed(&maker.thumbnailers[1]) && !installed(&maker.thumbnailers[0]));
        fs::set_permissions(t.0.join("good"), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!installed(&maker.thumbnailers[1]));
    }

    #[test]
    fn thumbnailers_are_found_in_every_folder_the_first_s_first() {
        let t = dir("folders");
        let entry = |folder: &str, name: &str, mime: &str| {
            fs::create_dir_all(t.0.join(folder)).unwrap();
            fs::write(t.0.join(folder).join(name), format!("[Thumbnailer Entry]\nExec=x %i %o\nMimeType={mime};\n")).unwrap();
        };
        entry("own", "b.thumbnailer", "x/own-b");
        entry("own", "a.thumbnailer", "x/own-a");
        entry("own", "not-one.desktop", "x/other");
        entry("flatpak", "a.thumbnailer", "x/flatpak");
        entry("usr", "a.thumbnailer", "x/usr");
        let found = thumbnailers_in(&["own", "missing", "flatpak", "usr"].map(|folder| t.0.join(folder)));
        assert_eq!(found.iter().map(|t| t.mimes.join(" ")).collect::<Vec<_>>(), ["x/own-a", "x/own-b", "x/flatpak", "x/usr"]);
    }

    #[test]
    fn what_a_thumbnailer_left_behind_long_ago_is_cleared() {
        let t = dir("left");
        let now = SystemTime::now();
        let file = |name: &str, age: u64| {
            fs::write(t.0.join(name), "").unwrap();
            fs::File::options().write(true).open(t.0.join(name)).unwrap().set_modified(now - Duration::from_secs(age)).unwrap();
        };
        // Its own of two hours ago goes; one that may still be written, another program's, and a thumbnail stay.
        file(".rustop-file-explorer-1-2.png", 7200);
        file(".rustop-file-explorer-3-4.png", 60);
        file(".other-1.png", 7200);
        file("0123.png", 7200);
        fs::create_dir(t.0.join(".rustop-file-explorer-5.png")).unwrap();
        clear_left_behind(&t.0, now);
        let mut left: Vec<_> = fs::read_dir(&t.0).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [".other-1.png", ".rustop-file-explorer-3-4.png", ".rustop-file-explorer-5.png", "0123.png"]);
    }

    #[test]
    fn two_thumbnailers_at_once_do_not_mix_their_pictures() {
        let t = dir("both");
        // Each writes its own file's picture, and takes a moment before it is read.
        let path = t.0.join("slow");
        fs::write(&path, "#!/bin/sh\ncp \"$1\" \"$2\"\nsleep 0.2\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let slow = || Thumbnailer { mimes: vec!["x/slow".into()], exec: format!("'{}' %i %o", path.display()), try_exec: None };
        let made = |name: &str, color, wait| {
            let (file, maker) = (t.0.join(name), Maker { cache: t.0.join("cache"), limit: 1 << 20, thumbnailers: vec![slow()] });
            picture(&file, 100, color);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(wait));
                maker.make(&job(file, "x/slow")).unwrap().pixels()[0]
            })
        };
        let both = [made("a", Color32::RED, 0), made("b", Color32::GREEN, 100)];
        assert_eq!(both.map(|thread| thread.join().unwrap()), [Color32::RED, Color32::GREEN]);
    }

    /// A frame in which these are drawn. What it had for each.
    fn frame(ctx: &egui::Context, thumbs: &mut Thumbs, drawn: &[&Entry]) -> Vec<bool> {
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        let had = drawn.iter().map(|e| thumbs.get(e, "image/png", 100).is_some()).collect();
        thumbs.frame_done();
        had
    }

    #[test]
    fn what_is_in_view_is_made_and_the_least_recent_goes() {
        let t = dir("view");
        let entry = |name: &str| {
            picture(&t.0.join(name), 256, Color32::RED);
            crate::entry::read(&t.0.join(name)).unwrap()
        };
        let (a, b, c) = (entry("a.png"), entry("b.png"), entry("c.png"));
        let ctx = egui::Context::default();
        let mut thumbs = Thumbs::new(ctx.clone(), t.0.join("cache"), &Settings::default());
        let until = |thumbs: &mut Thumbs, drawn: &[&Entry]| {
            for _ in 0..1000 {
                if frame(&ctx, thumbs, drawn).iter().all(|had| *had) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no thumbnail");
        };
        until(&mut thumbs, &[&a, &b]);
        assert_eq!(thumbs.get(&a, "image/png", 100).unwrap().size, egui::vec2(128.0, 64.0));
        // Room for two of them, with their mipmaps: the one that was drawn longest ago goes.
        thumbs.most = 2 * (128 * 64 * 4 * 4 / 3 + SLOT);
        frame(&ctx, &mut thumbs, &[&a]);
        frame(&ctx, &mut thumbs, &[&a]);
        until(&mut thumbs, &[&c]);
        assert_eq!(thumbs.known.keys().filter(|(path, _)| *path == b.path).count(), 0);
        assert_eq!(thumbs.known.len(), 2);
        // Those drawn now stay, even if there is no room for them.
        thumbs.most = 0;
        until(&mut thumbs, &[&a, &b, &c]);
        // A file that changed keeps its picture until there is another.
        picture(&a.path, 100, Color32::BLUE);
        let changed = crate::entry::read(&a.path).unwrap();
        assert_eq!(frame(&ctx, &mut thumbs, &[&changed]), [true]);
        for _ in 0..1000 {
            if thumbs.get(&changed, "image/png", 100).unwrap().size.x == 100.0 {
                break;
            }
            frame(&ctx, &mut thumbs, &[&changed]);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(thumbs.get(&changed, "image/png", 100).unwrap().size.x, 100.0);
        // Nothing is asked for a folder, or when they are turned off.
        assert!(thumbs.get(&Entry::bare("/d.png".into(), Kind::Folder), "image/png", 100).is_none() && thumbs.wanted.is_empty());
        let mut off = Thumbs::new(ctx.clone(), t.0.join("cache"), &Settings { thumbnails: false, ..Settings::default() });
        assert!(off.get(&a, "image/png", 100).is_none() && off.wanted.is_empty());
    }

    #[test]
    fn what_left_the_view_leaves_the_queue() {
        let t = dir("queue");
        let entries: Vec<Entry> = (0..3).map(|n| Entry::bare(t.0.join(format!("{n}.png")), Kind::File)).collect();
        let ctx = egui::Context::default();
        let mut thumbs = Thumbs::new(ctx, t.0.join("cache"), &Settings::default());
        // As while the thread is busy with the first.
        thumbs.shared = Default::default();
        let paths = |thumbs: &Thumbs| thumbs.shared.0.lock().unwrap().jobs.iter().map(|job| job.path.clone()).collect::<Vec<_>>();
        for e in &entries {
            thumbs.get(e, "image/png", 100);
        }
        thumbs.shared.0.lock().unwrap().doing = Some(thumbs.wanted[0].clone());
        thumbs.frame_done();
        assert_eq!(paths(&thumbs), [entries[1].path.clone(), entries[2].path.clone()]);
        thumbs.get(&entries[2], "image/png", 100);
        thumbs.frame_done();
        assert_eq!(paths(&thumbs), [entries[2].path.clone()]);
        thumbs.shared.0.lock().unwrap().doing = None; // (nothing is: it is not waited for)
    }
}
