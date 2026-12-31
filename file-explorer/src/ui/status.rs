//! The row at the bottom: how many items there are, and how much is selected.

use eframe::egui;
use rustop_common::dialog::files::{bytes_text, items_text};

use crate::cmd::Cmd;
use crate::entry::Kind;
use crate::pane::Pane;

/// The row's height.
pub const HEIGHT: f32 = 26.0;

/// The size of the files among these entries; None if there are only folders.
pub fn files_size(pane: &Pane, chosen: &[usize]) -> Option<String> {
    let files: Vec<u64> = chosen.iter().map(|&i| &pane.entries()[i]).filter(|e| e.kind == Kind::File).map(|e| e.size).collect();
    (!files.is_empty()).then(|| bytes_text(files.iter().sum()))
}

/// "24 items", or "24 items · 3 selected, 4.1 MB": the size is the selected files', since what is
/// in a folder is not known.
pub fn text(pane: &Pane) -> String {
    if pane.loading() && !pane.searching() || pane.error().is_some() {
        return String::new();
    }
    let mut all = items_text(pane.entries().len() as u64);
    if pane.searching() {
        all = if pane.entries().is_empty() { "Searching…".into() } else { format!("Searching… {all}") };
    } else if let Some(remark) = pane.remark() {
        all = format!("{all} · {remark}");
    }
    let chosen = pane.selected();
    if chosen.is_empty() {
        return all;
    }
    let size = files_size(pane, &chosen).map(|size| format!(", {size}")).unwrap_or_default();
    format!("{all} · {} selected{size}", chosen.len())
}

/// `said` is what just happened, shown in place of the counts while it is news. With `undo` it ends in
/// "· Undo", which takes it back.
pub fn show(ui: &mut egui::Ui, pane: &Pane, said: Option<&str>, undo: bool, cmds: &mut Vec<Cmd>) {
    let t = rustop_common::cur();
    if let Some(said) = said.filter(|_| undo) {
        let row = ui.max_rect().shrink2(egui::vec2(rustop_common::MARGIN, 0.0));
        let words = |text: &str| egui::RichText::new(text).font(egui::FontId::proportional(12.0));
        let inside = egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center));
        ui.scope_builder(inside, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // What happened is cut off before the button is.
            let undo = ui.painter().layout_no_wrap(" · Undo".into(), egui::FontId::proportional(12.0), t.text).size().x;
            ui.scope(|ui| {
                ui.set_max_width((row.width() - undo).max(0.0));
                ui.add(egui::Label::new(words(said).color(t.text)).truncate());
            });
            ui.label(words(" · ").color(t.dim));
            if ui.add(egui::Link::new(words("Undo").color(t.accent))).clicked() {
                cmds.push(Cmd::Undo);
            }
        });
        return;
    }
    let at = ui.max_rect().left_center() + egui::vec2(rustop_common::MARGIN, 0.0);
    let (text, ink) = said.map_or_else(|| (text(pane), t.subtle), |said| (said.to_owned(), t.text));
    rustop_common::clipped(ui, at, ui.max_rect().width() - 2.0 * rustop_common::MARGIN, &text, 12.0, ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::Entry;
    use crate::pane::Mods;
    use crate::place::Place;

    #[test]
    fn counts_and_the_selection_s_size() {
        let place = Place::Folder("/d".into());
        let mut pane = Pane::new(place.clone());
        assert_eq!(text(&pane), ""); // not read yet
        let file = |name: &str, size| Entry { size, ..Entry::bare(format!("/d/{name}").into(), Kind::File) };
        let folder = Entry { size: 4096, ..Entry::bare("/d/a".into(), Kind::Folder) };
        pane.loaded(&place, Ok(vec![folder, file("b", 4_000_000), file("c", 100_000), file(".hidden", 1)]));
        assert_eq!(text(&pane), "3 items");
        let ctrl = Mods { ctrl: true, shift: false };
        pane.click(0, ctrl);
        assert_eq!(text(&pane), "3 items · 1 selected");
        pane.click(1, ctrl);
        pane.click(2, ctrl);
        assert_eq!(text(&pane), "3 items · 3 selected, 4.1 MB");
        pane.loaded(&place, Ok(vec![file("only", 0)]));
        assert_eq!(text(&pane), "1 item");
        pane.loaded(&place, Err("No permission".into()));
        assert_eq!(text(&pane), "");
    }
}
