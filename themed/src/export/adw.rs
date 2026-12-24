//! libadwaita's named colours.

use crate::export::{on_fill, surfaces};
use egui::Color32;
use rustop_common::Palette;

define_colors! { p,
    "window_bg_color" => surfaces(p).window,
    "window_fg_color" => on_fill(p, surfaces(p).window),
    "view_bg_color" => surfaces(p).view,
    "view_fg_color" => on_fill(p, surfaces(p).view),
    "headerbar_bg_color" => surfaces(p).header,
    "headerbar_fg_color" => on_fill(p, surfaces(p).header),
    "sidebar_bg_color" => p.surface,
    "sidebar_fg_color" => on_fill(p, p.surface),
    "secondary_sidebar_bg_color" => p.surface,
    "secondary_sidebar_fg_color" => on_fill(p, p.surface),
    "card_bg_color" => p.surface,
    "card_fg_color" => on_fill(p, p.surface),
    "dialog_bg_color" => p.surface,
    "dialog_fg_color" => on_fill(p, p.surface),
    "popover_bg_color" => p.surface,
    "popover_fg_color" => on_fill(p, p.surface),
    "accent_bg_color" => surfaces(p).selection,
    "accent_fg_color" => on_fill(p, surfaces(p).selection),
    "destructive_bg_color" => p.error,
    "destructive_fg_color" => on_fill(p, p.error),
    "error_bg_color" => p.error,
    "error_fg_color" => on_fill(p, p.error),
    "warning_bg_color" => p.warn,
    "warning_fg_color" => on_fill(p, p.warn),
    "success_bg_color" => p.ok,
    "success_fg_color" => on_fill(p, p.ok),
    "accent_color" => p.accent,
    "destructive_color" => p.error,
    "error_color" => p.error,
    "warning_color" => p.warn,
    "success_color" => p.ok,
    "headerbar_backdrop_color" => p.bg,
    "headerbar_border_color" => p.raised,
    "sidebar_backdrop_color" => p.bg,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::testing::{builtins, define_colors};

    #[test]
    fn every_name_is_defined_once() {
        let pairs = [
            "window",
            "view",
            "headerbar",
            "sidebar",
            "secondary_sidebar",
            "card",
            "dialog",
            "popover",
            "accent",
            "destructive",
            "error",
            "warning",
            "success",
        ];
        let singles = [
            "accent_color",
            "destructive_color",
            "error_color",
            "warning_color",
            "success_color",
            "headerbar_backdrop_color",
            "headerbar_border_color",
            "sidebar_backdrop_color",
        ];
        let mut expected: Vec<String> = pairs
            .iter()
            .flat_map(|n| [format!("{n}_bg_color"), format!("{n}_fg_color")])
            .chain(singles.map(String::from))
            .collect();
        expected.sort();
        assert_eq!(expected.len(), 34);
        for (id, p) in builtins() {
            let text = css(&p);
            let mut defined: Vec<String> = define_colors(&text).into_iter().map(|d| d.0).collect();
            defined.sort();
            assert_eq!(defined, expected, "{id}");
        }
    }
}
