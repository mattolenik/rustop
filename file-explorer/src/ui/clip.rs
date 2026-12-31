//! Cut, Copy, Paste and Copy path. The worker speaks to the clipboard; what it says is on it is kept here:
//! whether files can be pasted, and which of them were cut, which are drawn faint.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Event};

use super::App;
use crate::cmd::{self, Cmd};
use crate::ops::{self, Op};
use crate::place::Place;
use crate::worker::{Held, Req};

fn cut_id() -> egui::Id {
    egui::Id::unique("file-explorer cut")
}

/// The files that were cut, here or in another program, and not pasted yet: for the views, whichever draws them.
pub fn cut(ctx: &egui::Context) -> Arc<HashSet<PathBuf>> {
    ctx.data(|d| d.get_temp(cut_id())).unwrap_or_default()
}

/// A text on its way into the field that asked for it.
pub struct FieldPaste {
    nth: u64,
    field: egui::Id,
    /// Once the worker has it.
    pub(super) text: Option<String>,
}

impl App {
    /// Cut, Copy and Paste of the text field that has the keyboard, whichever it is, a sheet's too: egui's fields know
    /// them as events, which egui-winit makes only by reading the clipboard on this thread. So the text to paste is
    /// asked of the worker, and is dropped if the keyboard goes elsewhere before it comes.
    pub(super) fn field_clip(&mut self) {
        let focused = self.ctx.memory(|m| m.focused());
        let typing = self.ctx.text_edit_focused();
        // A text marked with the mouse (in the preview, say) is what Copy is for then.
        let marked = self.ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
        let mut paste = false;
        let came = self.field_paste.take_if(|paste| Some(paste.field) != focused || paste.text.is_some());
        self.ctx.input_mut(|i| {
            i.events.retain_mut(|event| {
                let Event::Key { key, pressed: true, modifiers, .. } = event else { return true };
                match cmd::for_key(*key, *modifiers) {
                    Some(Cmd::Copy) if typing || marked => *event = Event::Copy,
                    Some(Cmd::Cut) if typing => *event = Event::Cut,
                    Some(Cmd::Paste) if typing => {
                        paste = true;
                        return false;
                    }
                    _ => {}
                }
                true
            });
            if let Some(FieldPaste { field, text: Some(text), .. }) = came
                && Some(field) == focused
            {
                i.events.insert(0, Event::Paste(text));
            }
        });
        // One at a time: held down, the key waits for the one before.
        if let Some(field) = focused.filter(|_| paste && self.field_paste.is_none()) {
            self.texts_asked += 1;
            self.field_paste = Some(FieldPaste { nth: self.texts_asked, field, text: None });
            self.ask(Req::Text(self.texts_asked));
        }
    }

    /// The text for a field, unless that is no longer waited for.
    pub(super) fn text_came(&mut self, nth: u64, text: Option<String>) {
        if let Some(mut paste) = self.field_paste.take_if(|paste| paste.nth == nth) {
            paste.text = text.map(|text| text.replace("\r\n", "\n")).filter(|text| !text.is_empty());
            self.field_paste = Some(paste).filter(|paste| paste.text.is_some());
        }
    }

    /// Puts what is selected on the clipboard.
    pub(super) fn hold(&self, cut: bool) {
        let paths = self.selected_outside_trash();
        if !paths.is_empty() {
            self.ask(Req::Hold(paths, cut));
        }
    }

    /// The paths of what is selected as text, a line each.
    // shortcut: a path that is no text is copied as it is shown; offer its bytes if such paths are ever pasted.
    pub(super) fn copy_path(&self) {
        let paths: Vec<_> = self.selected_outside_trash().iter().map(|path| path.to_string_lossy().into_owned()).collect();
        if !paths.is_empty() {
            self.ask(Req::HoldText(paths.join("\n")));
        }
    }

    /// Where Paste puts things: into the one folder selected, and into the folder shown.
    fn paste_into(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        let place = self.tabs.pane().place();
        (self.chosen_folder().filter(|_| *place != Place::Trash), place.folder().map(Into::into))
    }

    pub(super) fn can_paste(&self) -> bool {
        self.pasteable && self.paste_into() != (None, None)
    }

    /// Asks what is on the clipboard, to paste it where it would go now.
    pub(super) fn paste(&self) {
        let (chosen, shown) = self.paste_into();
        if chosen.is_some() || shown.is_some() {
            self.ask(Req::Paste(chosen, shown));
        }
    }

    pub(super) fn pasted(&mut self, chosen: Option<PathBuf>, shown: Option<PathBuf>, held: Held) {
        self.held(&held);
        let Some((paths, cut)) = held else { return self.say("There are no files on the clipboard".into()) };
        // A folder still selected after it was copied is not to go into itself, but beside itself.
        let Some(folder) = chosen.filter(|folder| !paths.contains(folder)).or(shown) else { return };
        // The clipboard is only emptied once they are moved.
        if cut && self.jobs.iter().any(|row| row.cut.as_ref() == Some(&paths)) {
            return self.say("These are being moved already".into());
        }
        let pairs = ops::into(&paths, &folder);
        if pairs.is_empty() {
            return; // `/`, which has no name
        }
        let id = self.start(if cut { Op::Move(pairs) } else { Op::Copy(pairs) });
        if cut && let Some(row) = self.jobs.iter_mut().find(|row| row.job.id == id) {
            row.cut = Some(paths);
        }
    }

    /// What is on the clipboard now.
    pub(super) fn held(&mut self, held: &Held) {
        self.pasteable = held.is_some();
        let cut: HashSet<PathBuf> = held.iter().filter(|(_, cut)| *cut).flat_map(|(paths, _)| paths).cloned().collect();
        self.ctx.data_mut(|d| d.insert_temp(cut_id(), Arc::new(cut)));
    }
}
