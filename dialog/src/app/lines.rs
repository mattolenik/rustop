//! A long text to read: cut into the lines that fit the width, of which only those in view are
//! laid out and drawn. egui's own `TextEdit` lays out the whole text, for 250 times its memory.

use eframe::egui::{self, FontId, Key, Rect, Vec2, pos2, vec2};
use rustop_common::cur;
use std::ops::Range;

/// The most text kept while more is added.
pub const MOST: usize = 64 << 20;
/// Letters in a line that is not wrapped.
// shortcut: a longer one is cut here all the same, or drawing it would take as long as a whole
// text; draw only the part of a line in view if anybody needs more.
const NO_WRAP: usize = 10_000;
/// As egui draws it, wherever it stands.
const TAB: usize = 4;
/// Up to here an `f32` holds a scroll offset to the pixel.
const EXACT: f32 = 16_000_000.0;

pub struct Lines {
    pub text: String,
    /// Where each line on screen begins in the text; empty until the width is known.
    starts: Vec<u32>,
    /// Letters in a line; 0 until the width is known.
    columns: usize,
    /// The letters in the longest line, or a few more.
    longest: usize,
    /// How many lines were dropped from the start: a selection stays with its lines.
    dropped: usize,
    /// How many there were in the last frame.
    shown: usize,
    /// How far it was scrolled in the last frame, and could be.
    offset: Vec2,
    end: Vec2,
    #[cfg(test)]
    drawn: Range<usize>,
}

/// Adds the starts of the lines of `text[from..]`, `from` being the first; the letters in the
/// longest. A line breaks after a space where it has one. The spaces at a break don't count.
fn wrap(text: &str, from: usize, columns: usize, starts: &mut Vec<u32>) -> usize {
    let columns = columns.max(1);
    // More than 4 GiB is not shown.
    let text = &text[..text.floor_char_boundary(u32::MAX as usize)];
    let mut longest = 0;
    let mut length = 0;
    // The place after the last space, and the length up to it.
    let mut space = None;
    starts.push(from as u32);
    for (i, c) in text[from..].char_indices() {
        let i = from + i;
        if c == '\n' {
            longest = longest.max(length);
            starts.push(i as u32 + 1);
            (length, space) = (0, None);
            continue;
        }
        let blank = c == ' ' || c == '\t';
        let width = match c {
            '\t' => TAB,
            '\r' => 0,
            _ => 1,
        };
        // Blanks run over the edge, but not for ever.
        let most = if blank { 2 * columns } else { columns };
        if length > 0 && length + width > most {
            let (at, used) = space.take().unwrap_or((i, length));
            longest = longest.max(used);
            starts.push(at as u32);
            length -= used;
        }
        length += width;
        if blank {
            space = Some((i + c.len_utf8(), length));
        }
    }
    longest.max(length)
}

/// Line `n` as it is drawn: without its end, or the blanks it was broken at.
fn line<'a>(text: &'a str, starts: &[u32], n: usize) -> &'a str {
    let start = starts[n] as usize;
    let Some(&end) = starts.get(n + 1) else { return &text[start..text.floor_char_boundary(u32::MAX as usize)] };
    let line = &text[start..end as usize];
    match line.strip_suffix('\n') {
        Some(line) => line.strip_suffix('\r').unwrap_or(line),
        None => line.trim_end_matches([' ', '\t']),
    }
}

impl Lines {
    pub fn new(text: &str) -> Lines {
        Lines {
            text: text.into(),
            starts: Vec::new(),
            columns: 0,
            longest: 0,
            dropped: 0,
            shown: 0,
            offset: Vec2::ZERO,
            end: Vec2::ZERO,
            #[cfg(test)]
            drawn: 0..0,
        }
    }

    /// Over `most` bytes, whole lines of the text go from its start: some more than needed, so
    /// that it doesn't happen at every call.
    pub fn append(&mut self, text: &str, most: Option<usize>) {
        self.text.push_str(text);
        if let Some(most) = most.filter(|most| self.text.len() > *most) {
            self.drop_start(most);
        }
        if self.columns > 0 {
            self.cut();
        }
    }

    fn drop_start(&mut self, most: usize) {
        let from = self.text.len() - most / 8 * 7;
        let next = self.text.as_bytes()[from..].iter().position(|b| *b == b'\n').map(|n| from + n + 1);
        if let Some(at) = next.filter(|at| *at < self.text.len()) {
            self.text.drain(..at);
            let gone = self.starts.partition_point(|s| (*s as usize) < at);
            self.starts.drain(..gone);
            self.starts.iter_mut().for_each(|s| *s -= at as u32);
            self.dropped += gone;
        } else {
            // The last line alone is too long.
            self.text.drain(..self.text.ceil_char_boundary(from));
            self.starts.clear();
        }
    }

    /// Cuts what was added; only the last line there was can change.
    fn cut(&mut self) {
        let from = self.starts.pop().unwrap_or(0);
        self.longest = self.longest.max(wrap(&self.text, from as usize, self.columns, &mut self.starts));
    }

    fn set_columns(&mut self, columns: usize) {
        if columns != self.columns {
            self.columns = columns;
            self.starts.clear();
            self.longest = 0;
            self.cut();
        }
    }

    /// Fills the room there is; `follow` keeps the end in view as text is added, until the user
    /// scrolls away from it. It takes the focus whenever no widget has it; then the arrow keys,
    /// Page Up and Down, Home and End scroll. True when Enter was pressed with the focus.
    pub fn show(&mut self, ui: &mut egui::Ui, font: &FontId, wrap: bool, follow: bool) -> bool {
        let room = ui.available_size();
        let letter = ui.painter().layout_no_wrap("0".repeat(100), font.clone(), cur().text).size().x / 100.0;
        let height = ui.fonts_mut(|f| f.row_height(font)).ceil().max(1.0);
        self.set_columns(if wrap { ((room.x / letter) as usize).max(1) } else { NO_WRAP });
        let count = self.starts.len();
        if count != std::mem::replace(&mut self.shown, count) {
            ui.ctx().request_repaint(); // the end is scrolled to a frame later
        }

        let id = ui.scope_id().with("text");
        let focus = ui.interact(ui.available_rect_before_wrap(), id, egui::Sense::focusable_noninteractive());
        focus.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ScrollView, true, "Text"));
        let focused = focus.has_focus();
        let mut scroll = if focused { keys(ui, height, room.y, count) } else { Vec2::ZERO };
        if scroll != Vec2::ZERO {
            scroll = (self.offset + scroll).clamp(Vec2::ZERO, self.end.max(Vec2::ZERO)) - self.offset;
        }
        if focus.ctx.memory(|m| m.focused().is_none()) {
            focus.request_focus();
            ui.ctx().request_repaint(); // it gets the keys from its next frame on
        }
        // Else egui moves the focus with the arrow keys.
        let filter = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));

        ui.spacing_mut().item_spacing.y = 0.0;
        // Sideways also in a wrapped text: a letter can be wider than the others.
        let area = egui::ScrollArea::both().auto_shrink(false).min_scrolled_height(0.0).animated(false).stick_to_bottom(follow);
        let out = area.show_rows(ui, height, count, |ui, range| {
            if scroll != Vec2::ZERO {
                ui.scroll_with_delta(-scroll);
            }
            if !wrap {
                ui.set_min_width(self.longest as f32 * letter);
            }
            self.rows(ui, font, height, range);
        });
        self.offset = out.state.clamped_offset();
        self.end = out.content_size - out.inner_rect.size();
        focused && ui.input(|i| i.key_pressed(Key::Enter))
    }

    fn rows(&mut self, ui: &mut egui::Ui, font: &FontId, height: f32, mut range: Range<usize>) {
        let (left, mut top) = ui.max_rect().left_top().into();
        let count = self.starts.len();
        if count as f32 * height > EXACT {
            // The offset is off by up to some lines: whole lines from an edge of the view instead.
            top = ui.clip_rect().top();
            if range.end + 8 > count {
                range = count.saturating_sub(range.len())..count;
                top = ui.clip_rect().bottom() - range.len() as f32 * height;
            }
        }
        #[cfg(test)]
        self.drawn.clone_from(&range);
        for (place, n) in range.enumerate() {
            let galley = ui.painter().layout_no_wrap(line(&self.text, &self.starts, n).to_owned(), font.clone(), cur().text);
            let at = pos2(left, top + place as f32 * height);
            if galley.size().x > ui.available_width() + 1.0 {
                ui.set_min_width(galley.size().x);
            }
            let rect = Rect::from_min_size(at, vec2(ui.available_width().max(galley.size().x), height));
            // As a selectable label does it.
            let sense = egui::Sense::click_and_drag() - egui::Sense::FOCUSABLE;
            let response = ui.interact(rect, ui.scope_id().with(self.dropped + n), sense);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, galley.text()));
            egui::text_selection::LabelSelectionState::label_text_selection(ui, &response, at, galley, cur().text, egui::Stroke::NONE);
        }
    }
}

/// How far the keys pressed scroll the text.
fn keys(ui: &egui::Ui, line: f32, view: f32, lines: usize) -> Vec2 {
    let presses = |key| ui.input_mut(|i| i.count_and_consume_key(egui::Modifiers::NONE, key)) as f32;
    let all = lines as f32 * line;
    let down = line * (presses(Key::ArrowDown) - presses(Key::ArrowUp))
        + (view - line).max(line) * (presses(Key::PageDown) - presses(Key::PageUp))
        + all * (presses(Key::End) - presses(Key::Home));
    vec2(4.0 * line * (presses(Key::ArrowRight) - presses(Key::ArrowLeft)), down)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrapped(text: &str, columns: usize) -> Vec<&str> {
        let mut starts = Vec::new();
        wrap(text, 0, columns, &mut starts);
        (0..starts.len()).map(|n| line(text, &starts, n)).collect()
    }

    #[test]
    fn a_text_is_cut_into_lines() {
        assert_eq!(wrapped("the quick brown fox", 10), ["the quick", "brown fox"]);
        assert_eq!(wrapped("hello world", 5), ["hello", "world"]);
        assert_eq!(wrapped("hello  world", 5), ["hello", "world"]);
        assert_eq!(wrapped("a abcdefghijk b", 4), ["a", "abcd", "efgh", "ijk", "b"]);
        assert_eq!(wrapped("a\n\nb\r\n", 9), ["a", "", "b", ""]);
        assert_eq!(wrapped("abcd\r\nx", 4), ["abcd", "x"]);
        assert_eq!(wrapped("", 9), [""]);
        // A tab is as wide as four letters.
        assert_eq!(wrapped("\tab c", 6), ["\tab", "c"]);
        assert_eq!(wrapped("éèê çàù ñ", 7), ["éèê çàù", "ñ"]);
        assert_eq!(wrapped("日本語日本", 2), ["日本", "語日", "本"]);
        assert_eq!(wrapped("ab", 0), ["a", "b"]);
        let long = "word ".repeat(100);
        assert_eq!(wrapped(&long, NO_WRAP), [&long]);
        assert!(wrapped(&" ".repeat(1000), 10).len() > 10);
    }

    #[test]
    fn appending_gives_the_lines_of_the_whole_text() {
        let text = "one two three\n\tfour fivesixseveneight\r\n\nnine  ten é ".repeat(5);
        for size in [1, 2, 7, 40] {
            let mut lines = Lines::new("");
            lines.set_columns(9);
            let chars: Vec<char> = text.chars().collect();
            for piece in chars.chunks(size) {
                lines.append(&String::from_iter(piece), Some(MOST));
            }
            let mut whole = Lines::new(&text);
            whole.set_columns(9);
            assert_eq!((&lines.text, &lines.starts), (&whole.text, &whole.starts), "{size}");
        }
    }

    #[test]
    fn too_much_text_loses_whole_lines_from_the_start() {
        let mut lines = Lines::new("");
        lines.set_columns(8);
        for i in 0..100 {
            lines.append(&format!("line number {i}\n"), Some(200));
            assert!(lines.text.len() <= 200);
        }
        assert!(lines.text.starts_with("line number ") && lines.text.ends_with("\nline number 99\n"));
        assert!(lines.text.len() > 100);
        let mut whole = Lines::new(&lines.text);
        whole.set_columns(8);
        assert_eq!(lines.starts, whole.starts);
        // One line longer than all that is kept.
        lines.append(&"é".repeat(300), Some(201));
        assert!(lines.text.len() <= 201 && lines.text.chars().all(|c| c == 'é'));
        whole = Lines::new(&lines.text);
        whole.set_columns(8);
        assert_eq!(lines.starts, whole.starts);
        // Without a limit nothing goes.
        lines.append(&"x\n".repeat(300), None);
        assert!(lines.text.len() > 600);
    }

    fn frame(ctx: &egui::Context, lines: &mut Lines, wrap: bool, key: Option<Key>) {
        let event = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0));
        let input = egui::RawInput { screen_rect: Some(screen), events: key.map(event).into_iter().collect(), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| {
            lines.show(ui, &FontId::monospace(13.0), wrap, true);
        });
        output.textures_delta.clear(); // epaint insists they are handled
    }

    #[test]
    fn an_appended_line_is_followed() {
        for wrap in [true, false] {
            let ctx = egui::Context::default();
            let mut lines = Lines::new(&"some words\n".repeat(1000));
            for _ in 0..3 {
                frame(&ctx, &mut lines, wrap, None);
            }
            assert_eq!(lines.drawn.end, 1001);
            assert!(lines.drawn.len() < 40);
            lines.append(&"more\n".repeat(500), Some(MOST));
            for _ in 0..2 {
                frame(&ctx, &mut lines, wrap, None);
            }
            assert_eq!(lines.drawn.end, 1501);
            // Not once the user has scrolled away.
            frame(&ctx, &mut lines, wrap, Some(Key::Home));
            frame(&ctx, &mut lines, wrap, None);
            assert_eq!(lines.drawn.start, 0);
            lines.append("more\n", Some(MOST));
            for _ in 0..2 {
                frame(&ctx, &mut lines, wrap, None);
            }
            assert_eq!(lines.drawn.start, 0);
        }
    }

    /// The scroll offset of so many lines is no longer exact to the pixel.
    #[test]
    fn the_last_of_millions_of_lines_is_reached() {
        let ctx = egui::Context::default();
        let mut lines = Lines::new(&"y\n".repeat(20_000_000));
        for _ in 0..3 {
            frame(&ctx, &mut lines, true, None);
        }
        assert_eq!(lines.drawn.end, 20_000_001);
        assert!((10..40).contains(&lines.drawn.len()));
        frame(&ctx, &mut lines, true, Some(Key::Home));
        frame(&ctx, &mut lines, true, None);
        assert_eq!(lines.drawn.start, 0);
    }

    /// `cargo test --release -p rustop-dialog measure -- --ignored --nocapture`
    #[test]
    #[ignore = "prints times and memory"]
    fn measure() {
        let memory = || std::fs::read_to_string("/proc/self/status").unwrap().lines().filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM")).collect::<Vec<_>>().join(", ");
        let ctx = egui::Context::default();
        let mut lines = Lines::new("");
        println!("start: {}", memory());
        let piece: String = (0..18_000).map(|i| format!("line of a log file with some words in it, number {i}\n")).collect();
        let (mut slowest, mut append) = (0.0_f64, 0.0_f64);
        let mut total = 0;
        while total < 50_000_000 {
            total += piece.len();
            let t = std::time::Instant::now();
            lines.append(&piece, Some(MOST));
            append = append.max(t.elapsed().as_secs_f64());
            let t = std::time::Instant::now();
            frame(&ctx, &mut lines, true, None);
            slowest = slowest.max(t.elapsed().as_secs_f64());
        }
        println!("{} pieces of {} kB, {} lines: {}", total / piece.len(), piece.len() / 1000, lines.starts.len(), memory());
        println!("slowest append {:.1} ms, slowest frame {:.1} ms", append * 1e3, slowest * 1e3);
        let t = std::time::Instant::now();
        for _ in 0..100 {
            frame(&ctx, &mut lines, true, None);
        }
        println!("a frame: {:.2} ms", t.elapsed().as_secs_f64() * 10.0);
        let t = std::time::Instant::now();
        frame(&ctx, &mut lines, false, None);
        println!("the frame after a new width: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}
