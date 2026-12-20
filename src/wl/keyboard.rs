//! Maps sctk (xkbcommon) key events to egui key and text events.

use egui::{Event, Key};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

/// A key event, plus its text on a press without Ctrl/Alt (those are shortcuts, not typing).
pub fn to_egui(ev: &KeyEvent, mods: Modifiers, pressed: bool) -> Vec<Event> {
    let modifiers = egui::Modifiers { alt: mods.alt, ctrl: mods.ctrl, shift: mods.shift, mac_cmd: false, command: mods.ctrl };
    let mut out = Vec::new();
    if let Some(key) = key(ev.keysym) {
        out.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
    if let Some(t) = ev.utf8.as_ref().filter(|t| pressed && !mods.ctrl && !mods.alt && !t.chars().any(char::is_control)) {
        out.push(Event::Text(t.clone()));
    }
    out
}

/// A held key's repeat, marked as one. Esc and Enter don't repeat: a held Esc would clear
/// the query and then close, a held Enter would launch twice.
pub fn repeat(ev: &KeyEvent, mods: Modifiers) -> Vec<Event> {
    if matches!(ev.keysym, Keysym::Escape | Keysym::Return | Keysym::KP_Enter) {
        return Vec::new();
    }
    // Ctrl+S / Ctrl+D pin and delete clipboard entries: one per press, never a burst.
    if mods.ctrl && matches!(ev.keysym, Keysym::s | Keysym::S | Keysym::d | Keysym::D) {
        return Vec::new();
    }
    let mut out = to_egui(ev, mods, true);
    for e in &mut out {
        if let Event::Key { repeat, .. } = e {
            *repeat = true;
        }
    }
    out
}

/// Ctrl+V or Shift+Insert: paste the clipboard (no Alt, and no Ctrl with Insert).
pub fn is_paste(sym: Keysym, mods: Modifiers) -> bool {
    !mods.alt && ((mods.ctrl && matches!(sym, Keysym::v | Keysym::V)) || (mods.shift && !mods.ctrl && sym == Keysym::Insert))
}

pub const MAX_PASTE_CHARS: usize = 1024;

/// `wl-paste` output for the one-line query: newlines stripped, capped.
pub fn paste_text(out: &[u8]) -> String {
    String::from_utf8_lossy(out).chars().filter(|c| !matches!(c, '\n' | '\r')).take(MAX_PASTE_CHARS).collect()
}

fn key(sym: Keysym) -> Option<Key> {
    Some(match sym {
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Insert => Key::Insert,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        Keysym::Left | Keysym::KP_Left => Key::ArrowLeft,
        Keysym::Right | Keysym::KP_Right => Key::ArrowRight,
        Keysym::Up | Keysym::KP_Up => Key::ArrowUp,
        Keysym::Down | Keysym::KP_Down => Key::ArrowDown,
        // Letters and digits, for shortcuts such as Ctrl+N and Ctrl+A.
        _ => return sym.key_char().filter(char::is_ascii_alphanumeric).and_then(|c| Key::from_name(&c.to_ascii_uppercase().to_string())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(keysym: Keysym, utf8: &str) -> KeyEvent {
        KeyEvent { time: 0, raw_code: 0, keysym, utf8: (!utf8.is_empty()).then(|| utf8.into()) }
    }

    fn key(e: &[Event]) -> Option<Key> {
        e.iter().find_map(|e| match e {
            Event::Key { key, pressed: true, .. } => Some(*key),
            _ => None,
        })
    }

    fn text(e: &[Event]) -> Option<&str> {
        e.iter().find_map(|e| match e {
            Event::Text(t) => Some(t.as_str()),
            _ => None,
        })
    }

    #[test]
    fn return_is_enter() {
        let e = to_egui(&ev(Keysym::Return, "\r"), Modifiers::default(), true);
        assert_eq!(key(&e), Some(Key::Enter));
        assert_eq!(text(&e), None);
    }

    #[test]
    fn up_is_arrow_up() {
        assert_eq!(key(&to_egui(&ev(Keysym::Up, ""), Modifiers::default(), true)), Some(Key::ArrowUp));
    }

    #[test]
    fn letter_is_text() {
        let e = to_egui(&ev(Keysym::a, "a"), Modifiers::default(), true);
        assert_eq!(text(&e), Some("a"));
        assert_eq!(key(&e), Some(Key::A));
    }

    #[test]
    fn ctrl_letter_is_no_text() {
        let e = to_egui(&ev(Keysym::a, "\u{1}"), Modifiers { ctrl: true, ..Default::default() }, true);
        assert_eq!(text(&e), None);
        assert!(matches!(e[..], [Event::Key { key: Key::A, modifiers, .. }] if modifiers.ctrl && modifiers.command));
    }

    #[test]
    fn escape_is_escape() {
        assert_eq!(key(&to_egui(&ev(Keysym::Escape, "\u{1b}"), Modifiers::default(), true)), Some(Key::Escape));
    }

    #[test]
    fn shift_tab_is_tab_with_shift() {
        let e = to_egui(&ev(Keysym::ISO_Left_Tab, ""), Modifiers { shift: true, ..Default::default() }, true);
        assert!(matches!(e[..], [Event::Key { key: Key::Tab, modifiers, .. }] if modifiers.shift));
    }

    #[test]
    fn repeats_are_marked_and_skip_esc_enter() {
        let m = Modifiers::default();
        assert!(matches!(repeat(&ev(Keysym::Down, ""), m)[..], [Event::Key { key: Key::ArrowDown, repeat: true, .. }]));
        assert!(repeat(&ev(Keysym::Escape, "\u{1b}"), m).is_empty());
        assert!(repeat(&ev(Keysym::Return, "\r"), m).is_empty());
        assert_eq!(text(&repeat(&ev(Keysym::a, "a"), m)), Some("a"));
        let ctrl = Modifiers { ctrl: true, ..m };
        assert!(repeat(&ev(Keysym::d, "d"), ctrl).is_empty(), "a held Ctrl+D would delete a burst");
        assert!(repeat(&ev(Keysym::s, "s"), ctrl).is_empty());
    }

    #[test]
    fn paste_chords() {
        let m = |ctrl, shift, alt| Modifiers { ctrl, shift, alt, ..Default::default() };
        assert!(is_paste(Keysym::v, m(true, false, false)));
        assert!(is_paste(Keysym::V, m(true, true, false)));
        assert!(is_paste(Keysym::Insert, m(false, true, false)));
        assert!(!is_paste(Keysym::v, m(false, false, false)));
        assert!(!is_paste(Keysym::v, m(true, false, true)));
        assert!(!is_paste(Keysym::Insert, m(false, false, false)));
        assert!(!is_paste(Keysym::Insert, m(true, true, false)));
    }

    #[test]
    fn pasted_text_loses_newlines() {
        assert_eq!(paste_text(b"foo\nbar\r\n"), "foobar");
    }

    #[test]
    fn pasted_text_is_capped() {
        assert_eq!(paste_text(&b"a\n".repeat(5000)).chars().count(), MAX_PASTE_CHARS);
    }

    #[test]
    fn release_has_no_text() {
        let e = to_egui(&ev(Keysym::a, ""), Modifiers::default(), false);
        assert!(matches!(e[..], [Event::Key { key: Key::A, pressed: false, .. }]));
    }
}
