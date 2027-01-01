//! The web links in a message's text: found, drawn with `dialog::markup`, and opened by the
//! desktop's portal.

use crate::dialog::markup::Span;
use crate::portal::{request, session};
use egui::Color32;
use std::collections::HashMap;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// `text` in spans for `dialog::markup::clickable`, its links in `ink`.
pub fn spans(text: &str, ink: Color32) -> Vec<Span> {
    let plain = |s: &str| Span { text: s.into(), scale: 1.0, ..Default::default() };
    let mut out = Vec::new();
    let mut rest = text;
    while let Some((start, end)) = find(rest) {
        if start > 0 {
            out.push(plain(&rest[..start]));
        }
        let shown = &rest[start..end];
        let url = if starts(shown, "www.") { format!("https://{shown}") } else { shown.into() };
        out.push(Span { link: Some(url), color: Some([ink.r(), ink.g(), ink.b()]), ..plain(shown) });
        rest = &rest[end..];
    }
    if !rest.is_empty() {
        out.push(plain(rest));
    }
    out
}

fn starts(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

/// Where the first link begins and ends. One has its scheme or `www.` written out.
fn find(text: &str) -> Option<(usize, usize)> {
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        let prefix = ["https://", "http://", "www."].into_iter().find(|p| !before.is_alphanumeric() && starts(&text[at..], p));
        before = c;
        let Some(prefix) = prefix else { continue };
        let rest = &text[at..];
        let end = rest.find(|c: char| c.is_whitespace() || c.is_control() || "<>\"“”«»".contains(c)).unwrap_or(rest.len());
        let url = trim(&rest[..end]);
        if url[prefix.len().min(url.len())..].starts_with(|c: char| c.is_alphanumeric() || c == '[') {
            return Some((at, at + url.len()));
        }
    }
    None
}

/// Without the sentence's punctuation after it, and a bracket that was opened before it.
fn trim(mut url: &str) -> &str {
    while let Some(last) = url.chars().next_back() {
        let unopened = |open: char| url.matches(last).count() > url.matches(open).count();
        let drop = match last {
            ')' => unopened('('),
            ']' => unopened('['),
            '}' => unopened('{'),
            _ => ".,;:!?'’*…".contains(last),
        };
        if !drop {
            break;
        }
        url = &url[..url.len() - last.len_utf8()];
    }
    url
}

/// Has the desktop's portal open `url`, and waits until it has: as long as a person takes if it
/// asks with which program. Call it on a thread of its own, and keep the program running
/// meanwhile, since the portal drops the question of a caller that is gone.
pub fn open(url: &str) -> Result<(), String> {
    session().and_then(|bus| open_on(&bus, url)).map_err(|e| format!("Can't open the link: {e}"))
}

fn open_on(bus: &Connection, url: &str) -> Result<(), String> {
    let body = |token: &str| ("", url, HashMap::from([("handle_token", Value::from(token.to_owned()))]));
    match request(bus, "org.freedesktop.portal.OpenURI", "OpenURI", body)?.0 {
        // 1 is a question that was cancelled.
        0 | 1 => Ok(()),
        _ => Err("the desktop could not do that".into()),
    }
}

#[cfg(test)]
#[allow(clippy::duplicate_mod)] // the portal's tests have it too
#[path = "../tests/bus/mod.rs"]
mod bus;

#[cfg(test)]
mod tests {
    use super::bus::Bus;
    use super::*;
    use crate::portal::{NAME, PATH};
    use std::sync::{Arc, Mutex};
    use zbus::blocking::connection::Builder;
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};

    fn links(text: &str) -> Vec<String> {
        let spans = spans(text, Color32::RED);
        assert_eq!(spans.iter().map(|s| s.text.as_str()).collect::<String>(), text, "the text stays as it is");
        spans.into_iter().filter_map(|s| s.link).collect()
    }

    #[test]
    fn links_are_found_in_a_text() {
        for (text, want) in [
            ("", &[][..]),
            ("no link: a.b, http://, www. and https://.", &[]),
            ("xhttps://e.org awww.e.org", &[]),
            ("javascript:alert(1) file:///etc/passwd", &[]),
            ("https://e.org", &["https://e.org"]),
            ("é HTTPS://E.org/a?b=c&d#e, then\nhttp://f.org.", &["HTTPS://E.org/a?b=c&d#e", "http://f.org"]),
            ("see www.e.org/x!", &["https://www.e.org/x"]),
            ("(https://e.org/a_(b)) [http://e.org/c]", &["https://e.org/a_(b)", "http://e.org/c"]),
            ("<https://e.org> “https://é.org/ü”…", &["https://e.org", "https://é.org/ü"]),
            ("http://[::1]:80/ http://localhost:3000", &["http://[::1]:80/", "http://localhost:3000"]),
        ] {
            assert_eq!(links(text), want, "{text}");
        }
    }

    /// Stands in for xdg-desktop-portal: answers with `code` and keeps the addresses.
    struct Portal(u32, Arc<Mutex<Vec<String>>>);

    #[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
    impl Portal {
        #[zbus(name = "OpenURI")]
        async fn open_uri(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] bus: &zbus::Connection,
            _parent: &str,
            uri: &str,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            let caller = header.sender().unwrap().trim_start_matches(':').replace('.', "_");
            let token = String::try_from(options["handle_token"].try_clone().unwrap()).unwrap();
            let path = ObjectPath::try_from(format!("{PATH}/request/{caller}/{token}")).unwrap();
            self.1.lock().unwrap().push(uri.to_owned());
            bus.emit_signal(None::<&str>, &path, "org.freedesktop.portal.Request", "Response", &(self.0, HashMap::<&str, Value>::new())).await?;
            Ok(path.into())
        }
    }

    #[test]
    fn the_portal_is_asked_to_open_it() {
        for (code, opened) in [(0, true), (1, true), (2, false)] {
            let (bus, seen) = (Bus::new(), Arc::default());
            let portal = Portal(code, Arc::clone(&seen));
            let _portal = Builder::address(bus.1.as_str()).unwrap().name(NAME).unwrap().serve_at(PATH, portal).unwrap().build().unwrap();
            assert_eq!(open_on(&bus.connect(), "https://e.org/a?b").is_ok(), opened, "{code}");
            assert_eq!(*seen.lock().unwrap(), ["https://e.org/a?b"]);
        }
        assert!(open_on(&Bus::new().connect(), "https://e.org").is_err(), "no portal");
    }
}
