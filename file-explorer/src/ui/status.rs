//! The row at the bottom: how many items there are, and how much is selected.

use eframe::egui;
use rustop_common::dialog::files::bytes_text;

use crate::cmd::Cmd;
use crate::names::{count, items as items_text};
use crate::pane::Pane;

/// The row's height.
pub const HEIGHT: f32 = 26.0;

/// "24 items", or "24 items · 3 selected, 4.1 MB": the size is the selected files', since what is
/// in a folder is not known. Under a filter "9 of 24 items".
pub fn text(pane: &Pane) -> String {
    if pane.loading() && !pane.searching() || pane.error().is_some() {
        return String::new();
    }
    let mut all = items_text(pane.entries().len() as u64);
    // What the filter leaves of how many: nothing else says that the names listed are not all there are.
    if !pane.filter().is_empty() {
        all = format!("{} of {}", count(pane.entries().len() as u64), items_text(pane.unfiltered() as u64));
    }
    if pane.searching() {
        all = if pane.entries().is_empty() { "Searching…".into() } else { format!("Searching… {all}") };
    } else if let Some(remark) = pane.remark() {
        all = format!("{all} · {remark}");
    }
    if pane.sorting() {
        all.push_str(" · Sorting…");
    }
    let chosen = pane.selected();
    if chosen.is_empty() {
        return all;
    }
    let size = pane.selected_bytes().map(|size| format!(", {}", bytes_text(size))).unwrap_or_default();
    format!("{all} · {} selected{size}", count(chosen.len() as u64))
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
    use crate::entry::{Entry, Kind};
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
        // Under a filter: how many of those there are without it. Hidden ones are not among them, unless they are shown.
        pane.set_filter("b");
        assert_eq!(text(&pane), "1 of 3 items · 1 selected, 4.0 MB");
        pane.set_filter("zz");
        assert_eq!(text(&pane), "0 of 3 items");
        pane.set_hidden(true);
        pane.set_filter("h");
        assert_eq!(text(&pane), "1 of 4 items");
        pane.set_hidden(false);
        pane.set_filter("");
        pane.loaded(&place, Ok(vec![file("only", 0)]));
        assert_eq!(text(&pane), "1 item");
        pane.loaded(&place, Err("No permission".into()));
        assert_eq!(text(&pane), "");
        // So many are put in order by a thread, and that is said until what it did is taken.
        pane.loaded(&place, Ok((0..6000).map(|i| file(&i.to_string(), 0)).collect()));
        pane.keep_ordered(&|| {});
        assert_eq!(text(&pane), "6000 items · Sorting…");
        // From ten thousand up a count has its digits in threes.
        pane.loaded(&place, Ok((0..12_345).map(|i| file(&i.to_string(), 0)).collect()));
        pane.select_all();
        assert_eq!(text(&pane), "12,345 items · 12,345 selected, 0 B");
    }
}
