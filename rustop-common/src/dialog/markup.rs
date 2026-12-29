//! The markup dialog texts come in: Pango's tags (zenity) and Qt's (kdialog, qarma).

use super::colour;
use crate::cur;
use egui::text::{LayoutJob, TextFormat};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub mono: bool,
    pub scale: f32,
    pub color: Option<[u8; 3]>,
    pub link: Option<String>,
}

/// Pango's and Qt's tags. None if the text is not well-formed markup.
pub fn parse(text: &str) -> Option<Vec<Span>> {
    let mut out = Vec::new();
    let mut style = Span { scale: 1.0, ..Default::default() };
    // The open tags, each with the style to go back to.
    let mut open: Vec<(String, Span)> = Vec::new();
    // A paragraph has started or ended: a blank line goes before the next text.
    let mut gap = false;
    let mut rest = text;
    while !rest.is_empty() {
        let lt = rest.find('<').unwrap_or(rest.len());
        let chunk = decode(&rest[..lt])?;
        rest = &rest[lt..];
        if !(chunk.is_empty() || gap && chunk.trim().is_empty()) {
            if std::mem::take(&mut gap) {
                paragraph(&mut out, &style);
            }
            out.push(Span { text: chunk, ..style.clone() });
        }
        if rest.is_empty() {
            break;
        }
        let tag = Tag::read(&mut rest)?;
        if tag.closing {
            let (name, before) = open.pop()?;
            if name != tag.name {
                return None;
            }
            style = before;
            gap |= name == "p";
        } else if tag.name == "br" {
            out.push(Span { text: "\n".into(), ..style.clone() });
        } else {
            gap |= tag.name == "p";
            let before = style.clone();
            apply(&mut style, &tag);
            if tag.empty {
                style = before;
            } else {
                open.push((tag.name, before));
            }
        }
    }
    open.is_empty().then_some(out)
}

/// `parse`, or the text as one plain span when `markup` is false or parsing fails.
pub fn spans(text: &str, markup: bool) -> Vec<Span> {
    markup
        .then(|| parse(text))
        .flatten()
        .unwrap_or_else(|| vec![Span { text: text.into(), scale: 1.0, ..Default::default() }])
}

/// Ends the text so far with exactly one blank line, if there is any text.
fn paragraph(out: &mut Vec<Span>, style: &Span) {
    if out.is_empty() {
        return;
    }
    let have = out.iter().rev().flat_map(|s| s.text.chars().rev()).take_while(|&c| c == '\n').count();
    if have < 2 {
        out.push(Span { text: "\n".repeat(2 - have), ..style.clone() });
    }
}

/// The text with its entities replaced; None at a `&` that starts none.
fn decode(mut s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    while let Some(amp) = s.find('&') {
        out.push_str(&s[..amp]);
        let (name, after) = s[amp + 1..].split_once(';')?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = name.strip_prefix('#')?;
                let (digits, radix) = number.strip_prefix('x').map_or((number, 10), |hex| (hex, 16));
                // `from_str_radix` would take a sign.
                if !digits.chars().all(|c| c.is_digit(radix)) {
                    return None;
                }
                char::from_u32(u32::from_str_radix(digits, radix).ok()?).filter(|&c| c != '\0')?
            }
        });
        s = after;
    }
    out.push_str(s);
    Some(out)
}

struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    closing: bool,
    /// `<x/>`
    empty: bool,
}

impl Tag {
    /// Reads the tag `rest` starts with and moves past it.
    fn read(rest: &mut &str) -> Option<Tag> {
        let mut s = rest.strip_prefix('<')?;
        let closing = s.starts_with('/');
        s = &s[usize::from(closing)..];
        let name = word(&mut s)?;
        let mut attrs = Vec::new();
        loop {
            s = s.trim_start();
            if let Some(after) = s.strip_prefix('>') {
                *rest = after;
                return Some(Tag { name, attrs, closing, empty: false });
            }
            if closing {
                return None;
            }
            if let Some(after) = s.strip_prefix("/>") {
                *rest = after;
                return Some(Tag { name, attrs, closing, empty: true });
            }
            let key = word(&mut s)?;
            s = s.trim_start().strip_prefix('=')?.trim_start();
            let quote = s.chars().next().filter(|&c| c == '"' || c == '\'')?;
            let (value, after) = s[1..].split_once(quote)?;
            attrs.push((key, decode(value)?));
            s = after;
        }
    }
}

/// A tag's or attribute's name, in lower case.
fn word(s: &mut &str) -> Option<String> {
    if !s.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || "-_:".contains(c))).unwrap_or(s.len());
    let (name, after) = s.split_at(end);
    *s = after;
    Some(name.to_ascii_lowercase())
}

fn apply(style: &mut Span, tag: &Tag) {
    match tag.name.as_str() {
        "b" | "strong" => style.bold = true,
        "i" | "em" => style.italic = true,
        "u" => style.underline = true,
        "s" | "strike" => style.strike = true,
        "tt" | "code" => style.mono = true,
        "big" => style.scale *= 1.2,
        "small" => style.scale *= 0.85,
        _ => {}
    }
    for (key, value) in &tag.attrs {
        match (tag.name.as_str(), key.as_str(), value.as_str()) {
            ("a", "href", url) => style.link = Some(url.into()),
            ("span" | "font", "foreground" | "color", c) => style.color = colour(c).or(style.color),
            ("span" | "font", "size" | "font_size", "small") => style.scale = 0.85,
            ("span" | "font", "size" | "font_size", "large") => style.scale = 1.2,
            ("span" | "font", "size" | "font_size", "x-large") => style.scale = 1.44,
            ("span" | "font", "weight", "bold") => style.bold = true,
            ("span" | "font", "style", "italic") => style.italic = true,
            ("span" | "font", "underline", "single") => style.underline = true,
            ("span" | "font", "strikethrough", "true") => style.strike = true,
            _ => {}
        }
    }
}

fn colour(s: &str) -> Option<[u8; 3]> {
    let [r, g, b, _] = colour::parse(s)?;
    Some([r, g, b].map(colour::byte))
}

/// Bold is drawn in the strong colour: the font has no bold face.
pub fn job(spans: &[Span], size: f32, color: egui::Color32, wrap_width: f32) -> LayoutJob {
    let t = cur();
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    for s in spans {
        let ink = match s.color {
            Some([r, g, b]) => t.on(t.bg, egui::Color32::from_rgb(r, g, b)),
            None if s.link.is_some() => t.accent,
            None if s.bold => t.strong,
            None => color,
        };
        let line = |on: bool| if on { egui::Stroke::new(1.0, ink) } else { egui::Stroke::NONE };
        let size = size * s.scale;
        let font_id = if s.mono { egui::FontId::monospace(size) } else { egui::FontId::proportional(size) };
        let format = TextFormat {
            font_id,
            color: ink,
            italics: s.italic,
            underline: line(s.underline || s.link.is_some()),
            strikethrough: line(s.strike),
            ..Default::default()
        };
        job.append(&s.text, 0.0, format);
    }
    job
}

/// The link under `at` (relative to the galley laid out from `spans`).
fn link_at<'a>(spans: &'a [Span], galley: &egui::Galley, at: egui::Vec2) -> Option<&'a str> {
    let mut index = 0;
    for row in &galley.rows {
        for glyph in &row.glyphs {
            if glyph.logical_rect().translate(row.pos.to_vec2()).contains(at.to_pos2()) {
                let mut end = 0;
                let span = spans.iter().find(|s| {
                    end += s.text.chars().count();
                    index < end
                });
                return span?.link.as_deref();
            }
            index += 1;
        }
        index += usize::from(row.ends_with_newline);
    }
    None
}

/// A wrapped, selectable label. A link shows its address under the pointer, and a click opens it
/// with `xdg-open` if it is one of the web, of mail or of a file.
// shortcut: links are reached by pointer only; make them widgets of their own if a dialog
// must be usable by keyboard through its links.
pub fn label(ui: &mut egui::Ui, spans: &[Span], size: f32, wrap: bool) -> egui::Response {
    let mode = if wrap { egui::TextWrapMode::Wrap } else { egui::TextWrapMode::Extend };
    let text = cur().text;
    let widget = egui::Label::new(job(spans, size, text, f32::INFINITY)).wrap_mode(mode).selectable(true);
    // Not `ui.add`: the galley is needed to tell which letter was clicked.
    let (pos, galley, response) = widget.layout_in_ui(ui);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text()));
    let link = response.hover_pos().and_then(|p| link_at(spans, &galley, p - pos));
    if ui.is_rect_visible(response.rect) {
        egui::text_selection::LabelSelectionState::label_text_selection(ui, &response, pos, galley, text, egui::Stroke::NONE);
    }
    // After the selection, which asks for the text cursor.
    if let Some(url) = link {
        if can_open(url) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if response.clicked() {
                open(url);
            }
        }
        // The text can call it anything: this is where it goes.
        response.clone().on_hover_text_at_pointer(url);
    }
    response
}

/// A dialog's text can come from anywhere, and `xdg-open` starts something for any scheme.
fn can_open(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| ["http", "https", "mailto", "file"].iter().any(|s| scheme.eq_ignore_ascii_case(s)))
}

fn open(url: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    match Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        // Not `eprintln!`, which panics if nobody reads stderr.
        Err(e) => drop(writeln!(std::io::stderr(), "xdg-open: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|x| x.text.as_str()).collect()
    }

    #[test]
    fn tags_become_spans() {
        let s = parse("a <b>b</b> <span foreground=\"#ff0000\">c</span>").unwrap();
        assert_eq!(s.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["a ", "b", " ", "c"]);
        assert!(s[1].bold && !s[0].bold);
        assert_eq!(s[3].color, Some([255, 0, 0]));
    }
    #[test]
    fn qt_tags_and_entities() {
        let s = parse("x<br>y &amp; <font color='blue'>z</font>").unwrap();
        assert_eq!(s.iter().map(|x| x.text.as_str()).collect::<String>(), "x\ny & z");
        assert_eq!(parse("<a href=\"https://e.org\">e</a>").unwrap()[0].link.as_deref(), Some("https://e.org"));
    }
    #[test]
    fn unknown_tags_keep_their_text() {
        assert_eq!(parse("<sub>x</sub>y").unwrap().iter().map(|x| x.text.as_str()).collect::<String>(), "xy");
    }
    #[test]
    fn bad_markup_is_shown_as_it_is() {
        for bad in ["Tom & Jerry", "a < b", "<b>open", "<b>x</i>"] {
            assert_eq!(parse(bad), None, "{bad}");
            assert_eq!(spans(bad, true), vec![Span { text: bad.into(), scale: 1.0, ..Default::default() }]);
        }
        assert_eq!(spans("<b>x</b>", false)[0].text, "<b>x</b>");
    }
    #[test]
    fn every_tag_and_attribute_sets_its_style() {
        let one = |m: &str| parse(m).unwrap().remove(0);
        assert!(one("<strong>x</strong>").bold && one("<i>x</i>").italic && one("<em>x</em>").italic);
        assert!(one("<u>x</u>").underline && one("<s>x</s>").strike && one("<strike>x</strike>").strike);
        assert!(one("<tt>x</tt>").mono && one("<code>x</code>").mono);
        assert_eq!((one("<big>x</big>").scale, one("<small>x</small>").scale), (1.2, 0.85));
        let s = one("<span size='x-large' weight='bold' style='italic' underline='single' strikethrough='true' color='#0f8'>x</span>");
        assert!(s.bold && s.italic && s.underline && s.strike);
        assert_eq!((s.scale, s.color), (1.44, Some([0, 255, 136])));
        assert_eq!(one("<font size='7' color='#é€'>x</font>"), Span { text: "x".into(), scale: 1.0, ..Default::default() });
        assert_eq!(text(&parse("&lt;&gt;&quot;&apos;&#65;&#x42;<br/>").unwrap()), "<>\"'AB\n");
        for bad in ["&#0;", "&#x110000;", "&nbsp;", "&#+65;", "<a href=x>y</a>", "</b>", "<b", "<>"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
    #[test]
    fn colours_have_all_of_csss_names() {
        let colour = |c: &str| parse(&format!("<span foreground=\"{c}\">x</span>")).unwrap().remove(0).color;
        for (given, want) in [
            ("darkorange", Some([255, 140, 0])),
            ("Dark Orange", Some([255, 140, 0])),
            ("purple", Some([128, 0, 128])),
            ("#ffff88880000", Some([255, 136, 0])),
            ("nonsense", None),
        ] {
            assert_eq!(colour(given), want, "{given}");
        }
    }
    #[test]
    fn paragraphs_are_a_blank_line_apart() {
        assert_eq!(text(&parse("<p>a</p>\n<p>b</p>c").unwrap()), "a\n\nb\n\nc");
        assert_eq!(text(&parse("a\n<p>b</p>").unwrap()), "a\n\nb");
    }
    #[test]
    fn only_some_links_are_opened() {
        for url in ["https://e.org", "HTTP://e.org/a?b=c", "mailto:a@b.c", "file:///home/a%20b"] {
            assert!(can_open(url), "{url}");
        }
        for url in ["", "e.org", "/etc/passwd", "--help", "javascript:x", "steam://run/1", "smb://h/x", " https://e.org", "https", "ftp://https://x"] {
            assert!(!can_open(url), "{url}");
        }
    }
    #[test]
    fn a_link_shows_where_it_goes() {
        let s = parse("<a href='https://e.org/x'>here</a> and more").unwrap();
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut texts = |at: egui::Pos2| {
            let mut last = Vec::new();
            for frame in 0..6 {
                time += 1.0;
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0));
                let input = egui::RawInput { screen_rect: Some(screen), time: Some(time), events: (frame == 0).then_some(egui::Event::PointerMoved(at)).into_iter().collect(), ..Default::default() };
                let mut output = ctx.run_ui(input, |ui| drop(label(ui, &s, 14.0, true)));
                output.textures_delta.clear(); // epaint insists they are handled
                last = output.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some(t.galley.text().to_owned()) } else { None }).collect();
            }
            last
        };
        assert!(texts(egui::pos2(10.0, 8.0)).contains(&"https://e.org/x".to_owned()));
        assert_eq!(texts(egui::pos2(80.0, 8.0)), ["here and more"]);
    }
    #[test]
    fn a_link_is_hit_only_on_its_own_letters() {
        let s = parse("é\n<a href='u'>bc</a>").unwrap();
        let ctx = egui::Context::default();
        let mut hits = Vec::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let galley = ui.fonts_mut(|f| f.layout_job(job(&s, 14.0, egui::Color32::WHITE, f32::INFINITY)));
            let row = &galley.rows[1];
            let y = row.rect().center().y;
            for x in [row.rect().left() + 1.0, row.rect().right() - 1.0, row.rect().right() + 20.0] {
                hits.push(link_at(&s, &galley, egui::vec2(x, y)).map(str::to_owned));
            }
            hits.push(link_at(&s, &galley, galley.rows[0].rect().center().to_vec2()).map(str::to_owned));
        });
        output.textures_delta.clear(); // epaint insists they are handled
        assert_eq!(hits, [Some("u".into()), Some("u".into()), None, None]);
    }
}
