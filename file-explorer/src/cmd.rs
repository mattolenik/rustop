//! Every action is a `Cmd`: keys, menus and buttons all send them, and `App::run` does them.

use std::path::PathBuf;

use eframe::egui::{Key, Modifiers};

use crate::order::{GroupBy, SortKey};
use crate::pane::View;
use crate::place::Place;
use crate::worker::Edit;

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
    /// Shows a column of the list, by its title, or no longer.
    ToggleColumn(&'static str),
    /// What is selected.
    Open,
    /// The selected folder, in a tab of its own.
    OpenInNewTab,
    /// The selected folder, in the pane without the focus.
    OpenInOther,
    /// This place, in a tab of its own.
    OpenTab(Place),
    /// A tab at the place shown.
    NewTab,
    /// The active one. The last one closes the window.
    CloseTab,
    CloseTabAt(usize),
    ReopenTab,
    NextTab,
    PreviousTab,
    /// Shows it, counted from 0.
    Tab(usize),
    /// Puts a tab in another's place.
    MoveTab(usize, usize),
    /// Two panes, or one again: the one with the focus.
    Split,
    /// Gives the focus to the other pane.
    OtherPane,
    ToggleSidebar,
    TogglePreview,
    /// The selected folder, or the one shown, among the bookmarks.
    Bookmark,
    /// A bookmark's name becomes a text field.
    RenameBookmark(PathBuf),
    EditBookmarks(Edit),
    /// The folders in this one are to be listed, for a crumb's menu.
    ListFolders(PathBuf),
    /// Closes the window.
    Quit,
    SelectAll,
    /// What is selected is not, and the rest is.
    Invert,
    /// Asks for a pattern, and selects the names it fits.
    SelectMatching,
    /// Shows the field that filters the names.
    Filter,
    /// The menu of what is selected, or of the folder: at the focused item, for the keyboard.
    ContextMenu,
    /// Back one level: the name being typed, an item's or a bookmark's, if its field has the keyboard; then the path
    /// field, the search field, the filter, the search, a button that has the keyboard, and the selection. (An open
    /// menu closes itself.)
    Escape,
    /// Covers the window with what is selected, large.
    QuickLook,
    /// Gives the toolbar's search field the keyboard.
    Search,
    /// Looks for this text under the folder that the pane shows, in the names and, with `contents`, in the files too.
    /// Empty: back to the folder. Nothing if the pane is gone or shows another place than `from` by now.
    SearchFor { pane: u64, from: Place, text: String, contents: bool },
    GroupBy(GroupBy),
    /// The folder that the one selected thing is in, with it selected there.
    OpenContaining,
    /// Mounts UDisks2's volume of this id and shows it, in a `tab` of its own or in the pane.
    OpenVolume { id: String, tab: bool },
    /// Unmounts it, and lets go of its whole drive if that can be.
    Eject(String),
    /// Made at once in the folder shown, and put into rename.
    NewFolder,
    /// As a copy of this template, or empty.
    NewFile(Option<PathBuf>),
    /// The one selected item's name becomes a text field; of several, a sheet asks for new names.
    Rename,
    /// What was typed there, in the pane with this id, is to be its name; then the same for the item so many further on, unless 0: Tab is 1.
    Renamed(u64, isize),
    /// A copy of each selected item, beside it.
    Duplicate,
    /// A link to each selected item, beside it.
    MakeLink,
    /// What is selected, to the Trash.
    Trash,
    /// For good, once it is asked.
    Delete,
    Undo,
    Redo,
    /// What is selected, into the folder of the pane without the focus.
    CopyToOther,
    MoveToOther,
    /// What is selected, onto the clipboard.
    Cut,
    Copy,
    /// Into the one folder selected, or the one shown.
    Paste,
    /// The paths of what is selected, as text.
    CopyPath,
    /// Makes a folder, moves what is selected into it, and puts it into rename.
    NewFolderWithSelection,
    /// What is selected in the Trash, to where it was.
    Restore,
    /// All that is in the Trash, for good, once it is asked.
    EmptyTrash,
    /// Shows what is known of what is selected, or of the folder shown, with the permissions, which can be changed there.
    Properties,
    /// Asks for the name of an archive, and packs what is selected into it.
    Compress,
    /// Unpacks the archives selected, each beside itself.
    ExtractHere,
    /// Another window of the program, at the place shown.
    NewWindow,
    /// Shows the settings.
    Settings,
    /// What is selected, with this application, a desktop id.
    OpenWith(String),
    /// With one that the desktop's dialog asks for.
    OpenWithOther,
    /// In the folder shown.
    OpenTerminal,
    /// What is selected, into a folder that the desktop's dialog asks for.
    CopyTo,
    MoveTo,
    /// A new e-mail with the selected files attached.
    Email,
    /// The one selected PDF.
    Print,
    /// The selected folder. Does nothing until Task 19, which sends it.
    #[allow(dead_code)]
    OpenInNewWindow,
    /// These items are dragged out of their view, which is the Trash's if the flag says so.
    Drag(Vec<PathBuf>, bool),
    /// What the menu of a drop was answered: None gives the drop up.
    DropAs(Option<crate::dnd::Drop>),
    /// Unpacks the archives selected into a folder that the desktop's dialog asks for.
    ExtractTo,
}

/// The command a key sends, if any.
pub fn for_key(key: Key, mods: Modifiers) -> Option<Cmd> {
    // Ctrl, Alt, Shift.
    const PLAIN: (bool, bool, bool) = (false, false, false);
    const SHIFT: (bool, bool, bool) = (false, false, true);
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
        (CTRL, Key::Enter) => Cmd::OpenInNewTab,
        (CTRL, Key::A) => Cmd::SelectAll,
        (CTRL_SHIFT, Key::A) => Cmd::Invert,
        (CTRL, Key::I) => Cmd::Filter,
        (PLAIN, Key::Menu) | (SHIFT, Key::F10) => Cmd::ContextMenu,
        (CTRL, Key::T) => Cmd::NewTab,
        (CTRL, Key::W) => Cmd::CloseTab,
        (CTRL_SHIFT, Key::T) => Cmd::ReopenTab,
        (CTRL, Key::Tab) => Cmd::NextTab,
        (CTRL_SHIFT, Key::Tab) => Cmd::PreviousTab,
        (ALT, digit) if (Key::Num1..=Key::Num9).contains(&digit) => Cmd::Tab(digit as usize - Key::Num1 as usize),
        (PLAIN, Key::F3) => Cmd::Split,
        (PLAIN, Key::F6) => Cmd::OtherPane,
        (PLAIN, Key::F9) => Cmd::ToggleSidebar,
        (PLAIN, Key::F11) | (ALT, Key::P) => Cmd::TogglePreview,
        (CTRL, Key::D) => Cmd::Bookmark,
        (CTRL, Key::Q) => Cmd::Quit,
        (PLAIN, Key::Escape) => Cmd::Escape,
        (PLAIN, Key::Space) => Cmd::QuickLook,
        (CTRL, Key::F) => Cmd::Search,
        (CTRL_SHIFT, Key::N) => Cmd::NewFolder,
        (PLAIN, Key::F2) => Cmd::Rename,
        (CTRL_SHIFT, Key::D) => Cmd::Duplicate,
        (PLAIN, Key::Delete) => Cmd::Trash,
        (SHIFT, Key::Delete) => Cmd::Delete,
        (CTRL, Key::Z) => Cmd::Undo,
        (CTRL_SHIFT, Key::Z) | (CTRL, Key::Y) => Cmd::Redo,
        (CTRL_SHIFT, Key::C) => Cmd::CopyPath,
        (CTRL, Key::X) | (PLAIN, Key::Cut) => Cmd::Cut,
        (CTRL, Key::C) | (PLAIN, Key::Copy) => Cmd::Copy,
        (CTRL, Key::V) | (PLAIN, Key::Paste) => Cmd::Paste,
        (ALT, Key::Enter) => Cmd::Properties,
        (CTRL, Key::N) => Cmd::NewWindow,
        (CTRL, Key::Comma) => Cmd::Settings,
        (SHIFT, Key::F4) => Cmd::OpenTerminal,
        _ => return None,
    })
}

/// Whether a key is the widget's that has the keyboard, and so no command. A text field (`typing`)
/// has the keys without Ctrl or Alt, and the Ctrl keys that egui's fields edit with. A button
/// reached with Tab has only what presses it and what leaves it: Enter, Space and Tab; every other
/// key is a command or the view's, as if nothing had the keyboard. Escape and the function keys
/// are never a widget's.
pub fn for_widget(key: Key, mods: Modifiers, typing: bool) -> bool {
    use Key::*;
    if key == Escape || (F1..=F35).contains(&key) || mods.alt {
        return false;
    }
    if !typing {
        return !mods.ctrl && matches!(key, Enter | Space | Tab);
    }
    let edits = matches!(key, A | C | H | K | U | V | W | X | Y | Z | ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End | Backspace | Delete);
    !mods.ctrl || edits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_widget_s_keys() {
        const NONE: Modifiers = Modifiers::NONE;
        const CTRL: Modifiers = Modifiers::CTRL;
        const ALT: Modifiers = Modifiers::ALT;
        // (the key, a text field's own, a focused button's own)
        for (key, mods, field, button) in [
            (Key::Backspace, NONE, true, false), // Back, with a button focused
            (Key::Enter, NONE, true, true),      // presses the button
            (Key::Space, NONE, true, true),
            (Key::A, Modifiers::SHIFT, true, false), // a letter for the view
            (Key::Tab, NONE, true, true),
            (Key::Tab, Modifiers::SHIFT, true, true),
            (Key::H, CTRL, true, false), // deletes a character in a field
            (Key::A, CTRL, true, false),
            (Key::Z, CTRL | Modifiers::SHIFT, true, false),
            (Key::ArrowLeft, CTRL, true, false),
            (Key::L, CTRL, false, false),
            (Key::I, CTRL, false, false), // the filter, from the path field too
            (Key::Enter, CTRL, false, false),
            (Key::Menu, NONE, true, false),
            (Key::F10, Modifiers::SHIFT, false, false),
            (Key::ArrowDown, NONE, true, false), // the view's
            (Key::ArrowDown, Modifiers::SHIFT, true, false),
            (Key::Home, NONE, true, false),
            (Key::PageDown, NONE, true, false),
            (Key::Num0, CTRL, false, false),
            (Key::Plus, CTRL, false, false),
            (Key::ArrowLeft, ALT, false, false), // a word to egui, Back here
            (Key::Home, ALT, false, false),
            (Key::Escape, NONE, false, false),
            (Key::F5, NONE, false, false),
            (Key::F2, NONE, false, false),
            (Key::W, CTRL, true, false), // deletes a word in a field, and else closes the tab
            (Key::T, CTRL, false, false),
            (Key::T, CTRL | Modifiers::SHIFT, false, false),
            (Key::Tab, CTRL, false, false), // the next tab, and not the next widget
            (Key::Tab, CTRL | Modifiers::SHIFT, false, false),
            (Key::Num1, ALT, false, false),
            (Key::D, CTRL, false, false),
            (Key::Q, CTRL, false, false),
            (Key::F6, NONE, false, false),
            (Key::F11, NONE, false, false),
            (Key::P, ALT, false, false),
            (Key::F, CTRL, false, false), // the search, from any field
            (Key::Delete, NONE, true, false), // a character in a field, and else to the Trash
            (Key::Delete, Modifiers::SHIFT, true, false),
            (Key::Z, CTRL, true, false), // what was typed, and else what was done to files
            (Key::Y, CTRL, true, false),
            (Key::N, CTRL | Modifiers::SHIFT, false, false),
            (Key::D, CTRL | Modifiers::SHIFT, false, false),
            (Key::C, CTRL | Modifiers::SHIFT, true, false),
            (Key::X, CTRL, true, false), // a field's text, and else files
            (Key::C, CTRL, true, false),
            (Key::V, CTRL, true, false),
            (Key::Paste, NONE, true, false),
            (Key::Enter, ALT, false, false), // Properties, and does not press the button
            (Key::N, CTRL, false, false),
            (Key::Comma, CTRL, false, false),
            (Key::F4, Modifiers::SHIFT, false, false),
        ] {
            assert_eq!((for_widget(key, mods, true), for_widget(key, mods, false)), (field, button), "{key:?} {mods:?}");
        }
    }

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
            (Key::Enter, CTRL, Cmd::OpenInNewTab),
            (Key::A, CTRL, Cmd::SelectAll),
            (Key::A, CTRL | Modifiers::SHIFT, Cmd::Invert),
            (Key::I, CTRL, Cmd::Filter),
            (Key::Menu, NONE, Cmd::ContextMenu),
            (Key::F10, Modifiers::SHIFT, Cmd::ContextMenu),
            (Key::T, CTRL, Cmd::NewTab),
            (Key::W, CTRL, Cmd::CloseTab),
            (Key::T, CTRL | Modifiers::SHIFT, Cmd::ReopenTab),
            (Key::Tab, CTRL, Cmd::NextTab),
            (Key::Tab, CTRL | Modifiers::SHIFT, Cmd::PreviousTab),
            (Key::Num1, ALT, Cmd::Tab(0)),
            (Key::Num9, ALT, Cmd::Tab(8)),
            (Key::F3, NONE, Cmd::Split),
            (Key::F6, NONE, Cmd::OtherPane),
            (Key::F9, NONE, Cmd::ToggleSidebar),
            (Key::F11, NONE, Cmd::TogglePreview),
            (Key::P, ALT, Cmd::TogglePreview),
            (Key::D, CTRL, Cmd::Bookmark),
            (Key::Q, CTRL, Cmd::Quit),
            (Key::Escape, NONE, Cmd::Escape),
            (Key::Space, NONE, Cmd::QuickLook),
            (Key::F, CTRL, Cmd::Search),
            (Key::N, CTRL | Modifiers::SHIFT, Cmd::NewFolder),
            (Key::F2, NONE, Cmd::Rename),
            (Key::D, CTRL | Modifiers::SHIFT, Cmd::Duplicate),
            (Key::Delete, NONE, Cmd::Trash),
            (Key::Delete, Modifiers::SHIFT, Cmd::Delete),
            (Key::Z, CTRL, Cmd::Undo),
            (Key::Z, CTRL | Modifiers::SHIFT, Cmd::Redo),
            (Key::Y, CTRL, Cmd::Redo),
            (Key::C, CTRL | Modifiers::SHIFT, Cmd::CopyPath),
            (Key::X, CTRL, Cmd::Cut),
            (Key::C, CTRL, Cmd::Copy),
            (Key::V, CTRL, Cmd::Paste),
            (Key::Cut, NONE, Cmd::Cut),
            (Key::Copy, NONE, Cmd::Copy),
            (Key::Paste, NONE, Cmd::Paste),
            (Key::Enter, ALT, Cmd::Properties),
            (Key::N, CTRL, Cmd::NewWindow),
            (Key::Comma, CTRL, Cmd::Settings),
            (Key::F4, Modifiers::SHIFT, Cmd::OpenTerminal),
        ] {
            assert_eq!(for_key(key, mods), Some(cmd), "{key:?} {mods:?}");
        }
        // A bare letter is for the view, and a key with other modifiers is another key.
        for (key, mods) in [(Key::L, NONE), (Key::H, NONE), (Key::ArrowLeft, NONE), (Key::ArrowLeft, CTRL), (Key::L, CTRL | ALT), (Key::Backspace, CTRL), (Key::Enter, ALT | CTRL), (Key::A, NONE), (Key::I, CTRL | Modifiers::SHIFT), (Key::F10, NONE), (Key::Num0, ALT), (Key::T, NONE), (Key::ArrowDown, NONE), (Key::Space, CTRL)] {
            assert_eq!(for_key(key, mods), None, "{key:?} {mods:?}");
        }
    }
}
