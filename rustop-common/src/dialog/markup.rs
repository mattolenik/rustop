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
    Some(Reader::read(text, false)?.out)
}

/// Qt's rich text as people write it: also with HTML's lists, headings and blocks, `<p>` and `<li>`
/// that have no end, attributes without quotes, and `&` and `<` that begin nothing. None if other
/// tags don't fit together.
pub fn parse_lenient(text: &str) -> Option<Vec<Span>> {
    Some(Reader::read(text, true)?.out)
}

/// Whether `parse_lenient` finds a tag: only then does Qt take a text for rich text.
pub fn has_tag(text: &str) -> bool {
    Reader::read(text, true).is_some_and(|r| r.tagged)
}

#[derive(Default)]
struct Reader {
    lenient: bool,
    out: Vec<Span>,
    style: Span,
    /// The open tags, each with the style to go back to.
    open: Vec<(String, Span)>,
    /// A block has started or ended: this many line ends go before the next text.
    gap: usize,
    /// A list's entry has started: so does a bullet.
    bullet: bool,
    /// There was a tag.
    tagged: bool,
}

/// Tags whose end can be left out.
fn loose(name: &str) -> bool {
    matches!(name, "p" | "li")
}

impl Reader {
    fn read(text: &str, lenient: bool) -> Option<Reader> {
        let mut r = Reader { lenient, style: Span { scale: 1.0, ..Default::default() }, ..Default::default() };
        let mut rest = text;
        // Whether a comment can still end: a text full of starts is searched for it once.
        let mut comments = lenient;
        while !rest.is_empty() {
            let mut end = 0;
            let mut after;
            let tag = loop {
                let Some(at) = rest[end..].find('<') else {
                    end = rest.len();
                    after = "";
                    break None;
                };
                end += at;
                after = &rest[end..];
                if comments && let Some(comment) = after.strip_prefix("<!--") {
                    if let Some((_, rest)) = comment.split_once("-->") {
                        after = rest;
                        break None;
                    }
                    comments = false;
                }
                match Tag::read(&mut after, lenient) {
                    None if lenient => end += 1, // a letter like any other
                    tag => break Some(tag?),
                }
            };
            r.text(decode(&rest[..end], lenient)?);
            rest = after;
            if let Some(tag) = tag {
                r.tag(tag)?;
            }
        }
        while lenient && r.open.last().is_some_and(|(name, _)| loose(name)) {
            r.close();
        }
        r.open.is_empty().then_some(r)
    }

    fn text(&mut self, mut chunk: String) {
        if self.gap > 0 || self.bullet {
            if self.lenient {
                // Not `trim`: a no-break space is there to be seen.
                chunk = chunk.trim_ascii_start().into();
            } else if chunk.trim().is_empty() {
                return;
            }
        }
        if !chunk.is_empty() {
            self.begin();
            self.out.push(Span { text: chunk, ..self.style.clone() });
        }
    }

    /// What goes before a text: line ends if there is text before them, and a bullet.
    fn begin(&mut self) {
        let want = std::mem::take(&mut self.gap);
        let have = self.out.iter().rev().flat_map(|s| s.text.chars().rev()).take(want).take_while(|&c| c == '\n').count();
        if have < want && !self.out.is_empty() {
            self.out.push(Span { text: "\n".repeat(want - have), ..self.style.clone() });
        }
        if std::mem::take(&mut self.bullet) {
            self.out.push(Span { text: "• ".into(), ..self.style.clone() });
        }
    }

    /// How many line ends a tag has around it.
    fn block(&self, name: &str) -> usize {
        match name {
            "p" => 2,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if self.lenient => 2,
            "ul" | "ol" | "li" | "div" | "center" if self.lenient => 1,
            _ => 0,
        }
    }

    fn tag(&mut self, tag: Tag) -> Option<()> {
        self.tagged = true;
        let name = tag.name.as_str();
        match name {
            "br" if self.lenient || !tag.closing => self.out.push(Span { text: "\n".into(), ..self.style.clone() }),
            "hr" if self.lenient => self.out.push(Span { text: "\n".into(), ..self.style.clone() }),
            "img" if self.lenient => {}
            _ if tag.closing => {
                let ends = |(open, _): &(String, Span)| open == name || !(self.lenient && loose(open));
                match self.open.iter().rposition(ends) {
                    Some(at) if self.open[at].0 == name => (at..self.open.len()).for_each(|_| self.close()),
                    _ if self.lenient && loose(name) => {} // it has ended already
                    _ => return None,
                }
            }
            _ => {
                while self.lenient && loose(name) && self.open.last().is_some_and(|(open, _)| open == "p" || open == name) {
                    self.close();
                }
                if name == "li" && self.lenient {
                    if self.bullet {
                        self.begin(); // of an empty entry
                    }
                    self.gap = self.gap.max(1);
                    self.bullet = true;
                } else if !self.bullet {
                    self.gap = self.gap.max(self.block(name));
                }
                let before = self.style.clone();
                apply(&mut self.style, &tag);
                if self.lenient && matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                    self.style.bold = true;
                }
                if tag.empty {
                    self.style = before;
                } else {
                    self.open.push((tag.name, before));
                }
            }
        }
        Some(())
    }

    /// Ends the innermost open tag.
    fn close(&mut self) {
        let Some((name, before)) = self.open.pop() else { return };
        if name == "li" && self.bullet {
            self.begin();
        }
        self.gap = self.gap.max(self.block(&name));
        self.style = before;
    }
}

/// `parse`, or the text as one plain span when `markup` is false or parsing fails.
pub fn spans(text: &str, markup: bool) -> Vec<Span> {
    markup
        .then(|| parse(text))
        .flatten()
        .unwrap_or_else(|| vec![Span { text: text.into(), scale: 1.0, ..Default::default() }])
}

/// The text with its entities replaced; None at a `&` that starts none, which a lenient reading
/// leaves as it is.
pub fn decode(mut s: &str, lenient: bool) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    while let Some(amp) = s.find('&') {
        out.push_str(&s[..amp]);
        s = &s[amp + 1..];
        match entity(s, lenient) {
            Some((c, after)) => {
                out.push(c);
                s = after;
            }
            None if lenient => out.push('&'),
            None => return None,
        }
    }
    out.push_str(s);
    Some(out)
}

/// The entity at the start of `s`, which is after its `&`, and what follows it.
fn entity(s: &str, lenient: bool) -> Option<(char, &str)> {
    // Any of them is short, and a text full of `&` is not to be searched to its end for each.
    let end = if lenient { s.bytes().take(12).position(|b| b == b';') } else { s.find(';') }?;
    let name = &s[..end];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" if lenient => '\u{a0}',
        "copy" if lenient => '©',
        "reg" if lenient => '®',
        "mdash" if lenient => '—',
        "ndash" if lenient => '–',
        "hellip" if lenient => '…',
        "laquo" if lenient => '«',
        "raquo" if lenient => '»',
        "bull" if lenient => '•',
        _ => {
            let number = name.strip_prefix('#')?;
            let (digits, radix) = number.strip_prefix('x').map_or((number, 10), |hex| (hex, 16));
            // `from_str_radix` would take a sign.
            if !digits.chars().all(|c| c.is_digit(radix)) {
                return None;
            }
            char::from_u32(u32::from_str_radix(digits, radix).ok()?).filter(|&c| c != '\0')?
        }
    };
    Some((c, &s[end + 1..]))
}

struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    closing: bool,
    /// `<x/>`
    empty: bool,
}

/// The bytes and the attributes a tag can have in a lenient reading. There a text can have any
/// number of `<` that begin none, and each is read on from.
const LONGEST: usize = 4096;
const ATTRIBUTES: usize = 32;

impl Tag {
    /// Reads the tag `rest` starts with and moves past it.
    fn read(rest: &mut &str, lenient: bool) -> Option<Tag> {
        let mut s = *rest;
        if lenient {
            s = &s[..s.floor_char_boundary(LONGEST)];
            s.find('>')?; // most that are no tags have none
        }
        let length = s.len();
        s = s.strip_prefix('<')?;
        let closing = s.starts_with('/');
        s = &s[usize::from(closing)..];
        let name = word(&mut s)?;
        // As they stand until it is known to be a tag.
        let mut attrs = Vec::new();
        let empty = loop {
            s = s.trim_start();
            if let Some(after) = s.strip_prefix('>') {
                s = after;
                break false;
            }
            if closing {
                return None;
            }
            if let Some(after) = s.strip_prefix("/>") {
                s = after;
                break true;
            }
            if lenient && attrs.len() == ATTRIBUTES {
                return None;
            }
            let key = word(&mut s)?;
            let Some(value) = s.trim_start().strip_prefix('=') else {
                if !lenient {
                    return None;
                }
                attrs.push((key, ""));
                continue;
            };
            let value = value.trim_start();
            let (value, after) = match value.chars().next()? {
                quote @ ('"' | '\'') => value[1..].split_once(quote)?,
                _ if lenient => value.split_at(value.find(|c: char| c.is_ascii_whitespace() || c == '>')?),
                _ => return None,
            };
            attrs.push((key, value));
            s = after;
        };
        let own = |(key, value): (&str, &str)| Some((key.to_ascii_lowercase(), decode(value, lenient)?));
        let attrs = attrs.into_iter().map(own).collect::<Option<_>>()?;
        *rest = &rest[length - s.len()..];
        Some(Tag { name: name.to_ascii_lowercase(), attrs, closing, empty })
    }
}

/// A tag's or attribute's name.
fn word<'a>(s: &mut &'a str) -> Option<&'a str> {
    if !s.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || "-_:".contains(c))).unwrap_or(s.len());
    let (name, after) = s.split_at(end);
    *s = after;
    Some(name)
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
pub fn label(ui: &mut egui::Ui, spans: &[Span], size: f32, wrap: bool) -> egui::Response {
    let (response, clicked) = clickable(ui, spans, size, wrap);
    if let Some(url) = clicked {
        open(url);
    }
    response
}

/// The same label for a caller that opens links itself: also gives the one that was clicked.
// shortcut: links are reached by pointer only; make them widgets of their own if a dialog
// must be usable by keyboard through its links.
pub fn clickable<'a>(ui: &mut egui::Ui, spans: &'a [Span], size: f32, wrap: bool) -> (egui::Response, Option<&'a str>) {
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
    let mut clicked = None;
    // After the selection, which asks for the text cursor.
    if let Some(url) = link {
        if can_open(url) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if response.clicked() {
                clicked = Some(url);
            }
        }
        // The text can call it anything: this is where it goes.
        response.clone().on_hover_text_at_pointer(url);
    }
    (response, clicked)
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
    fn qts_markup_is_read_as_it_comes() {
        for (given, want) in [
            // Entities, and what is none.
            ("a&nbsp;b&copy;&reg;&mdash;&ndash;&hellip;&laquo;&raquo;&bull;", "a\u{a0}b©®—–…«»•"),
            ("AT&T &amp; &lt;b&gt; &#65;", "AT&T & <b> A"),
            ("&&bogus; & &#xz; &", "&&bogus; & &#xz; &"),
            ("Tom &thisnameisfartoolong; &amp", "Tom &thisnameisfartoolong; &amp"),
            // A `<` that opens no tag.
            ("1 < 2 <3 a<<b>b</b> </ <", "1 < 2 <3 a<b </ <"),
            ("a <= b && c <", "a <= b && c <"),
            ("me <me@e.org>", "me <me@e.org>"),
            // Tags without an end.
            ("a<br>b<BR/>c<br clear=all>d", "a\nb\nc\nd"),
            ("a<hr>b<hr />c", "a\nb\nc"),
            ("a<img src=x.png>b<img src='y'/>c", "abc"),
            // Attributes without a value.
            ("a<hr noshade>b<hr noshade/>c<img src='a' alt>d", "a\nb\ncd"),
            ("<td nowrap>a</td><p align=center hidden >b", "a\n\nb"),
            // Comments.
            ("a<!-- <b> & -- > x -->b<br>c<!---->", "ab\nc"),
            ("<p>a</p> <!-- x --> <p>b", "a\n\nb"),
            ("a <!-- b", "a <!-- b"),
            ("a <!-- b<br>c", "a <!-- b\nc"),
            // Paragraphs and lists.
            ("<p>a<p>b", "a\n\nb"),
            ("<p>a</p></p>b", "a\n\nb"),
            ("<P align=center>a</P>  b", "a\n\nb"),
            ("<p>a</p><p>&nbsp;</p><p>b", "a\n\n\u{a0}\n\nb"),
            ("x<ul><li>a<li> b</ul>y", "x\n• a\n• b\ny"),
            ("x<ul> <li>a</li> <li>b</li> </ul> y", "x\n• a\n• b\ny"),
            ("<ol><li>a<ul><li>b</ul><li>c</ol>", "• a\n• b\n• c"),
            ("<li><p>a<li><p>b", "• a\n\n• b"),
            ("<li>a<li><li>b", "• a\n• \n• b"),
            ("<b><p>a</b>c", "a\n\nc"),
            // Blocks.
            ("a<h1>b</h1>c<h6>d</h6>", "a\n\nb\n\nc\n\nd"),
            ("a<div>b</div>c<center>d</center>e", "a\nb\nc\nd\ne"),
            ("<html><body>a</body></html>", "a"),
        ] {
            assert_eq!(parse_lenient(given).as_deref().map(text).as_deref(), Some(want), "{given}");
        }
        // As before: other tags must fit together.
        for bad in ["<b>open", "<b>x</i>", "x</b>", "<b><i>x</b></i>", "a <word> b"] {
            assert_eq!(parse_lenient(bad), None, "{bad}");
        }
    }
    #[test]
    fn qts_markup_has_its_styles() {
        let one = |m: &str| parse_lenient(m).unwrap().remove(0);
        assert_eq!(one("<font color=red>x</font>").color, Some([255, 0, 0]));
        assert_eq!(one("<a href=https://e.org/?a=1&b=2>x</a>").link.as_deref(), Some("https://e.org/?a=1&b=2"));
        assert_eq!(one("<a href='https://e.org/?a=1&amp;b=2'>x</a>").link.as_deref(), Some("https://e.org/?a=1&b=2"));
        for h in 1..=6 {
            let spans = parse_lenient(&format!("<h{h}>x</h{h}>y")).unwrap();
            assert!(spans[0].bold && !spans.last().unwrap().bold);
        }
        assert!(!one("<h7>x</h7>").bold && !parse("<h1>x</h1>").unwrap()[0].bold);
        // Styles end with their tag, also around a paragraph that has no end.
        let spans = parse_lenient("<b><p>a</b>c").unwrap();
        assert!(spans[0].bold && !spans.last().unwrap().bold);
    }
    #[test]
    fn rich_text_has_a_tag() {
        for rich in ["<b>x</b>", "a<br>b", "1 < 2<br>", "<p>x", "<sub>x</sub>", "AT&T<hr>"] {
            assert!(has_tag(rich), "{rich}");
        }
        for plain in ["", "a &amp; b", "1 < 2", "a <b", "a <!-- x --> b", "<b>open", "me <me@e.org>", "<3"] {
            assert!(!has_tag(plain), "{plain}");
        }
    }
    #[test]
    fn a_long_text_of_no_markup_is_read_at_once() {
        let start = std::time::Instant::now();
        for piece in ["&", "<", "<a b=\"", "<a b='x' ", "&#", "<p>", "<li>"] {
            let _ = parse_lenient(&piece.repeat((1 << 20) / piece.len()));
        }
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
    #[test]
    fn a_crafted_text_does_not_hold_up_the_window() {
        // Each `<` here begins what could be a tag up to the end of the text. Read that far, a
        // sixteenth of the first took 12 s, and of the second 8.
        for (start, piece) in [("<a ", "x='<a y=\"' p=\"k=z\" "), ("", "<a\u{a0}b="), ("", "<!--"), ("<a ", "x='<a y=\">' p=\"k=z\" ")] {
            let text = start.to_owned() + &piece.repeat((1 << 20) / piece.len());
            let begun = std::time::Instant::now();
            assert!(!has_tag(&text));
            let took = begun.elapsed();
            assert!(took.as_secs() < 10, "{piece}: {took:?}");
        }
    }
    #[test]
    fn a_tag_has_a_limit() {
        let tag = |length: usize| format!("<b {}>x</b>", "y".repeat(length - 4));
        assert_eq!(parse_lenient(&tag(4096)).map(|s| text(&s)).as_deref(), Some("x"));
        assert_eq!(parse_lenient(&format!("{}<br>", &tag(4097)[..4097])).map(|s| text(&s)), Some(tag(4097)[..4097].to_owned() + "\n"));
        // The limit falls inside a letter.
        assert_eq!(parse_lenient(&format!("<b y='{}", "é".repeat(4096))).map(|s| s.len()), Some(1));
        let many = |count: usize| format!("<b{}>x</b>", " y=1".repeat(count));
        assert!(has_tag(&many(32)) && !has_tag(&many(33)));
        // Pango's reader has none.
        assert!(parse(&"<b y='1'>x</b>".replace(" y='1'", &" y='1'".repeat(33))).is_some());
        assert!(parse(&format!("<span foreground='{}'>x</span>", "y".repeat(5000))).is_some());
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
