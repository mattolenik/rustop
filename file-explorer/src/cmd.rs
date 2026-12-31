//! Every action is a `Cmd`: keys, menus and buttons all send them, and `App::run` does them.

use eframe::egui::{Key, Modifiers};

use crate::order::SortKey;
use crate::pane::View;
use crate::place::Place;

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Back,
    Forward,
    /// So many places along the history, back if negative.
    Jump(isize),
    Up,
    Home,
    Reload,
    /// The location becomes a text field.
    EditLocation,
    Go(Place),
    /// Where a typed path leads: a file's is its folder, with the file selected.
    GoTo(String),
    /// Complete the path typed so far.
    Complete(String),
    SetView(View),
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleHidden,
    /// By this key, or the other way round if it is the key already.
    SortBy(SortKey),
    /// What is selected.
    Open,
    /// Back one level: the path field, then the selection.
    Escape,
}

/// The command a key sends, if any.
pub fn for_key(key: Key, mods: Modifiers) -> Option<Cmd> {
    // Ctrl, Alt, Shift.
    const PLAIN: (bool, bool, bool) = (false, false, false);
    const CTRL: (bool, bool, bool) = (true, false, false);
    const CTRL_SHIFT: (bool, bool, bool) = (true, false, true);
    const ALT: (bool, bool, bool) = (false, true, false);
    Some(match ((mods.ctrl, mods.alt, mods.shift), key) {
        (ALT, Key::ArrowLeft) | (PLAIN, Key::Backspace) => Cmd::Back,
        (ALT, Key::ArrowRight) => Cmd::Forward,
        (ALT, Key::ArrowUp) => Cmd::Up,
        (ALT, Key::Home) => Cmd::Home,
        (PLAIN, Key::F5) => Cmd::Reload,
        (CTRL, Key::L) => Cmd::EditLocation,
        (CTRL, Key::Num1) => Cmd::SetView(View::Icons),
        (CTRL, Key::Num2) => Cmd::SetView(View::List),
        (CTRL, Key::Num3) => Cmd::SetView(View::Columns),
        // On most keyboards `+` is Shift and `=`.
        (CTRL | CTRL_SHIFT, Key::Plus | Key::Equals) => Cmd::ZoomIn,
        (CTRL, Key::Minus) => Cmd::ZoomOut,
        (CTRL, Key::Num0) => Cmd::ZoomReset,
        (CTRL, Key::H) => Cmd::ToggleHidden,
        (PLAIN, Key::Enter) => Cmd::Open,
        (PLAIN, Key::Escape) => Cmd::Escape,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys() {
        const NONE: Modifiers = Modifiers::NONE;
        const CTRL: Modifiers = Modifiers::CTRL;
        const ALT: Modifiers = Modifiers::ALT;
        for (key, mods, cmd) in [
            (Key::ArrowLeft, ALT, Cmd::Back),
            (Key::Backspace, NONE, Cmd::Back),
            (Key::ArrowRight, ALT, Cmd::Forward),
            (Key::ArrowUp, ALT, Cmd::Up),
            (Key::Home, ALT, Cmd::Home),
            (Key::F5, NONE, Cmd::Reload),
            (Key::L, CTRL, Cmd::EditLocation),
            (Key::Num1, CTRL, Cmd::SetView(View::Icons)),
            (Key::Num2, CTRL, Cmd::SetView(View::List)),
            (Key::Num3, CTRL, Cmd::SetView(View::Columns)),
            (Key::Plus, CTRL, Cmd::ZoomIn),
            (Key::Plus, CTRL | Modifiers::SHIFT, Cmd::ZoomIn), // where `+` is Shift and `=`
            (Key::Equals, CTRL, Cmd::ZoomIn),
            (Key::Minus, CTRL, Cmd::ZoomOut),
            (Key::Num0, CTRL, Cmd::ZoomReset),
            (Key::H, CTRL, Cmd::ToggleHidden),
            (Key::Enter, NONE, Cmd::Open),
            (Key::Escape, NONE, Cmd::Escape),
        ] {
            assert_eq!(for_key(key, mods), Some(cmd), "{key:?} {mods:?}");
        }
        // A bare letter is for the view, and a key with other modifiers is another key.
        for (key, mods) in [(Key::L, NONE), (Key::H, NONE), (Key::ArrowLeft, NONE), (Key::ArrowLeft, CTRL), (Key::L, CTRL | ALT), (Key::Backspace, CTRL), (Key::Enter, ALT)] {
            assert_eq!(for_key(key, mods), None, "{key:?} {mods:?}");
        }
    }
}
