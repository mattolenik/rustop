//! Breeze GTK's colour names, written to `colors.css` for GTK 3 and GTK 4.

use crate::export::{disabled, muted, on_fill, surfaces};
use egui::Color32;
use rustop_common::{FLOOR, Palette, contrast};

/// The fill of a selected list row in an unfocused window. 23% is the most accent on which `subtle`
/// stays readable in every built-in scheme but `tomorrow`, where `unfocused_text` moves it.
fn unfocused_row(p: &Palette) -> Color32 {
    // Less accent in a scheme so low in contrast that nothing could be read on 23% (Vulcan).
    [0.23, 0.15, 0.08]
        .into_iter()
        .map(|share| p.bg.lerp_to_gamma(p.accent, share))
        .find(|&row| contrast(p.strong, row) >= FLOOR)
        .unwrap_or(p.bg)
}

/// Breeze paints this on `bg` and, in a selected row, on `unfocused_row`.
fn unfocused_text(p: &Palette) -> Color32 {
    muted(p, unfocused_row(p))
}

define_colors! { p,
    "borders_breeze" => p.raised,
    "content_view_bg_breeze" => surfaces(p).view,
    "error_color_breeze" => p.error,
    "error_color_backdrop_breeze" => p.error,
    "error_color_insensitive_breeze" => p.dim,
    "error_color_insensitive_backdrop_breeze" => p.dim,
    "insensitive_base_color_breeze" => p.bg,
    "insensitive_base_fg_color_breeze" => disabled(p, p.bg),
    "insensitive_bg_color_breeze" => p.bg,
    "insensitive_borders_breeze" => p.surface,
    "insensitive_fg_color_breeze" => disabled(p, p.bg),
    "insensitive_selected_bg_color_breeze" => p.raised,
    "insensitive_selected_fg_color_breeze" => on_fill(p, surfaces(p).selection),
    "insensitive_unfocused_bg_color_breeze" => p.bg,
    "insensitive_unfocused_fg_color_breeze" => disabled(p, p.bg),
    "insensitive_unfocused_selected_bg_color_breeze" => p.raised,
    "insensitive_unfocused_selected_fg_color_breeze" => on_fill(p, p.accent),
    "link_color_breeze" => p.blue,
    "link_visited_color_breeze" => p.purple,
    "print_paper_backdrop_breeze" => p.bg,
    "success_color_breeze" => p.ok,
    "success_color_backdrop_breeze" => p.ok,
    "success_color_insensitive_breeze" => p.dim,
    "success_color_insensitive_backdrop_breeze" => p.dim,
    "theme_base_color_breeze" => surfaces(p).view,
    "theme_bg_color_breeze" => surfaces(p).window,
    "theme_button_background_backdrop_breeze" => p.bg,
    "theme_button_background_backdrop_insensitive_breeze" => p.bg,
    "theme_button_background_insensitive_breeze" => p.bg,
    "theme_button_background_normal_breeze" => p.surface,
    "theme_button_decoration_focus_backdrop_breeze" => p.accent,
    "theme_button_decoration_focus_backdrop_insensitive_breeze" => p.dim,
    "theme_button_decoration_focus_breeze" => p.accent,
    "theme_button_decoration_focus_insensitive_breeze" => p.dim,
    "theme_button_decoration_hover_backdrop_breeze" => p.accent,
    "theme_button_decoration_hover_backdrop_insensitive_breeze" => p.dim,
    "theme_button_decoration_hover_breeze" => p.accent,
    "theme_button_decoration_hover_insensitive_breeze" => p.dim,
    "theme_button_foreground_active_backdrop_breeze" => muted(p, p.bg),
    "theme_button_foreground_active_backdrop_insensitive_breeze" => disabled(p, p.bg),
    "theme_button_foreground_active_breeze" => on_fill(p, p.accent),
    "theme_button_foreground_active_insensitive_breeze" => disabled(p, p.bg),
    "theme_button_foreground_backdrop_breeze" => muted(p, p.bg),
    "theme_button_foreground_backdrop_insensitive_breeze" => disabled(p, p.bg),
    "theme_button_foreground_insensitive_breeze" => disabled(p, p.bg),
    "theme_button_foreground_normal_breeze" => on_fill(p, p.surface),
    "theme_fg_color_breeze" => surfaces(p).text,
    "theme_header_background_backdrop_breeze" => p.bg,
    "theme_header_background_breeze" => surfaces(p).header,
    "theme_header_background_light_breeze" => p.bg,
    "theme_header_foreground_backdrop_breeze" => muted(p, p.bg),
    "theme_header_foreground_breeze" => on_fill(p, surfaces(p).header),
    "theme_header_foreground_insensitive_backdrop_breeze" => disabled(p, p.bg),
    "theme_header_foreground_insensitive_breeze" => disabled(p, surfaces(p).header),
    "theme_hovering_selected_bg_color_breeze" => p.raised,
    "theme_selected_bg_color_breeze" => surfaces(p).selection,
    "theme_selected_fg_color_breeze" => on_fill(p, surfaces(p).selection),
    "theme_text_color_breeze" => surfaces(p).text,
    "theme_titlebar_background_backdrop_breeze" => p.bg,
    "theme_titlebar_background_breeze" => surfaces(p).header,
    "theme_titlebar_background_light_breeze" => p.bg,
    "theme_titlebar_foreground_backdrop_breeze" => muted(p, p.bg),
    "theme_titlebar_foreground_breeze" => on_fill(p, surfaces(p).header),
    "theme_titlebar_foreground_insensitive_backdrop_breeze" => disabled(p, p.bg),
    "theme_titlebar_foreground_insensitive_breeze" => disabled(p, surfaces(p).header),
    "theme_unfocused_base_color_breeze" => p.bg,
    "theme_unfocused_bg_color_breeze" => p.bg,
    "theme_unfocused_fg_color_breeze" => unfocused_text(p),
    "theme_unfocused_selected_bg_color_alt_breeze" => unfocused_row(p),
    // Not `unfocused_row`: tree views write on this in `theme_selected_fg_color`, which is made for
    // the accent, and links in unfocused windows are written in it.
    "theme_unfocused_selected_bg_color_breeze" => p.accent,
    // Breeze writes this on both fills: the row's in lists, the accent in entries.
    "theme_unfocused_selected_fg_color_breeze" => p.on(p.accent, p.on(unfocused_row(p), p.text)),
    "theme_unfocused_text_color_breeze" => unfocused_text(p),
    "theme_unfocused_view_bg_color_breeze" => p.bg,
    "theme_unfocused_view_text_color_breeze" => muted(p, p.bg),
    "theme_view_active_decoration_color_breeze" => p.accent,
    "theme_view_hover_decoration_color_breeze" => p.accent,
    "tooltip_background_breeze" => p.surface,
    "tooltip_border_breeze" => p.raised,
    "tooltip_text_breeze" => on_fill(p, p.surface),
    "unfocused_borders_breeze" => p.surface,
    "unfocused_insensitive_borders_breeze" => p.surface,
    "unfocused_insensitive_color_breeze" => disabled(p, p.bg),
    "warning_color_breeze" => p.warn,
    "warning_color_backdrop_breeze" => p.warn,
    "warning_color_insensitive_breeze" => p.dim,
    "warning_color_insensitive_backdrop_breeze" => p.dim,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::testing::{builtins, define_colors};
    use std::collections::HashSet;

    /// The names Breeze GTK reads, without `_breeze`.
    const READ: [&str; 69] = [
        "theme_bg_color",
        "theme_fg_color",
        "theme_base_color",
        "theme_text_color",
        "theme_selected_bg_color",
        "theme_selected_fg_color",
        "theme_hovering_selected_bg_color",
        "content_view_bg",
        "theme_view_active_decoration_color",
        "theme_view_hover_decoration_color",
        "link_color",
        "link_visited_color",
        "print_paper_backdrop",
        "theme_unfocused_bg_color",
        "theme_unfocused_fg_color",
        "theme_unfocused_base_color",
        "theme_unfocused_text_color",
        "theme_unfocused_selected_bg_color",
        "theme_unfocused_selected_bg_color_alt",
        "theme_unfocused_selected_fg_color",
        "theme_unfocused_view_bg_color",
        "theme_unfocused_view_text_color",
        "unfocused_insensitive_color",
        "borders",
        "unfocused_borders",
        "insensitive_borders",
        "unfocused_insensitive_borders",
        "insensitive_bg_color",
        "insensitive_fg_color",
        "insensitive_base_color",
        "insensitive_base_fg_color",
        "insensitive_selected_fg_color",
        "insensitive_unfocused_bg_color",
        "insensitive_unfocused_fg_color",
        "insensitive_unfocused_selected_fg_color",
        "theme_button_background_normal",
        "theme_button_background_insensitive",
        "theme_button_background_backdrop",
        "theme_button_background_backdrop_insensitive",
        "theme_button_decoration_hover",
        "theme_button_decoration_hover_insensitive",
        "theme_button_decoration_focus",
        "theme_button_decoration_focus_insensitive",
        "theme_button_decoration_focus_backdrop",
        "theme_button_foreground_normal",
        "theme_button_foreground_insensitive",
        "theme_button_foreground_active",
        "theme_button_foreground_active_insensitive",
        "theme_button_foreground_backdrop",
        "theme_button_foreground_backdrop_insensitive",
        "theme_titlebar_background",
        "theme_titlebar_background_backdrop",
        "theme_titlebar_background_light",
        "theme_titlebar_foreground",
        "theme_titlebar_foreground_backdrop",
        "theme_titlebar_foreground_insensitive",
        "theme_header_background",
        "theme_header_background_backdrop",
        "error_color",
        "error_color_backdrop",
        "warning_color",
        "warning_color_backdrop",
        "warning_color_insensitive",
        "warning_color_insensitive_backdrop",
        "success_color",
        "success_color_backdrop",
        "tooltip_background",
        "tooltip_text",
        "tooltip_border",
    ];

    /// The names KDE writes into `colors.css`.
    const KDE: [&str; 84] = [
        "borders_breeze",
        "content_view_bg_breeze",
        "error_color_backdrop_breeze",
        "error_color_breeze",
        "error_color_insensitive_backdrop_breeze",
        "error_color_insensitive_breeze",
        "insensitive_base_color_breeze",
        "insensitive_base_fg_color_breeze",
        "insensitive_bg_color_breeze",
        "insensitive_borders_breeze",
        "insensitive_fg_color_breeze",
        "insensitive_selected_bg_color_breeze",
        "insensitive_selected_fg_color_breeze",
        "insensitive_unfocused_bg_color_breeze",
        "insensitive_unfocused_fg_color_breeze",
        "insensitive_unfocused_selected_bg_color_breeze",
        "insensitive_unfocused_selected_fg_color_breeze",
        "link_color_breeze",
        "link_visited_color_breeze",
        "success_color_backdrop_breeze",
        "success_color_breeze",
        "success_color_insensitive_backdrop_breeze",
        "success_color_insensitive_breeze",
        "theme_base_color_breeze",
        "theme_bg_color_breeze",
        "theme_button_background_backdrop_breeze",
        "theme_button_background_backdrop_insensitive_breeze",
        "theme_button_background_insensitive_breeze",
        "theme_button_background_normal_breeze",
        "theme_button_decoration_focus_backdrop_breeze",
        "theme_button_decoration_focus_backdrop_insensitive_breeze",
        "theme_button_decoration_focus_breeze",
        "theme_button_decoration_focus_insensitive_breeze",
        "theme_button_decoration_hover_backdrop_breeze",
        "theme_button_decoration_hover_backdrop_insensitive_breeze",
        "theme_button_decoration_hover_breeze",
        "theme_button_decoration_hover_insensitive_breeze",
        "theme_button_foreground_active_backdrop_breeze",
        "theme_button_foreground_active_backdrop_insensitive_breeze",
        "theme_button_foreground_active_breeze",
        "theme_button_foreground_active_insensitive_breeze",
        "theme_button_foreground_backdrop_breeze",
        "theme_button_foreground_backdrop_insensitive_breeze",
        "theme_button_foreground_insensitive_breeze",
        "theme_button_foreground_normal_breeze",
        "theme_fg_color_breeze",
        "theme_header_background_backdrop_breeze",
        "theme_header_background_breeze",
        "theme_header_background_light_breeze",
        "theme_header_foreground_backdrop_breeze",
        "theme_header_foreground_breeze",
        "theme_header_foreground_insensitive_backdrop_breeze",
        "theme_header_foreground_insensitive_breeze",
        "theme_hovering_selected_bg_color_breeze",
        "theme_selected_bg_color_breeze",
        "theme_selected_fg_color_breeze",
        "theme_text_color_breeze",
        "theme_titlebar_background_backdrop_breeze",
        "theme_titlebar_background_breeze",
        "theme_titlebar_background_light_breeze",
        "theme_titlebar_foreground_backdrop_breeze",
        "theme_titlebar_foreground_breeze",
        "theme_titlebar_foreground_insensitive_backdrop_breeze",
        "theme_titlebar_foreground_insensitive_breeze",
        "theme_unfocused_base_color_breeze",
        "theme_unfocused_bg_color_breeze",
        "theme_unfocused_fg_color_breeze",
        "theme_unfocused_selected_bg_color_alt_breeze",
        "theme_unfocused_selected_bg_color_breeze",
        "theme_unfocused_selected_fg_color_breeze",
        "theme_unfocused_text_color_breeze",
        "theme_unfocused_view_bg_color_breeze",
        "theme_unfocused_view_text_color_breeze",
        "theme_view_active_decoration_color_breeze",
        "theme_view_hover_decoration_color_breeze",
        "tooltip_background_breeze",
        "tooltip_border_breeze",
        "tooltip_text_breeze",
        "unfocused_borders_breeze",
        "unfocused_insensitive_borders_breeze",
        "warning_color_backdrop_breeze",
        "warning_color_breeze",
        "warning_color_insensitive_backdrop_breeze",
        "warning_color_insensitive_breeze",
    ];

    #[test]
    fn names_are_the_trial_s_69_and_kde_s_extras() {
        let names: HashSet<&str> = NAMES.iter().copied().collect();
        assert_eq!((NAMES.len(), names.len()), (86, 86));
        assert!(NAMES.iter().all(|n| n.ends_with("_breeze")));
        for name in READ {
            assert!(names.contains(format!("{name}_breeze").as_str()), "{name}");
        }
        for name in KDE {
            assert!(names.contains(name), "{name}");
        }
    }

    #[test]
    fn every_name_is_defined_once() {
        for (id, p) in builtins() {
            let text = css(&p);
            let defined: Vec<String> = define_colors(&text).into_iter().map(|d| d.0).collect();
            assert_eq!(defined, NAMES, "{id}");
        }
    }
}
