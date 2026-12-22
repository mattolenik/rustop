use crate::{Palette, cur, watch};
use egui::{Context, FontData, FontDefinitions, FontFamily, Theme, Visuals};
use std::sync::Arc;

const FONT_PATH: &str = "/usr/share/fonts/TTF/MesloLGMNerdFont-Regular.ttf";

/// egui visuals drawn with `p`.
pub fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    // Blinking repaints twice a second while a text field has focus.
    v.text_cursor.blink = false;
    v.override_text_color = Some(p.text);
    v.panel_fill = p.bg;
    v.window_fill = p.bg;
    v.extreme_bg_color = p.surface;
    v.faint_bg_color = p.surface;
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.raised;
    v.selection.stroke.color = p.on(p.raised, p.accent);
    v.text_cursor.stroke.color = p.text;
    v.weak_text_color = Some(p.on(p.surface, p.dim));
    v.widgets.noninteractive.bg_fill = p.bg;
    v.widgets.noninteractive.bg_stroke.color = p.surface;
    v.widgets.inactive.bg_fill = p.surface;
    v.widgets.inactive.weak_bg_fill = p.surface;
    v.widgets.hovered.bg_fill = p.raised;
    v.widgets.hovered.weak_bg_fill = p.raised;
    v.widgets.active.bg_fill = p.raised;
    v.widgets.active.weak_bg_fill = p.raised;
    v.widgets.open.bg_fill = p.raised;
    v.widgets.open.weak_bg_fill = p.raised;
    v.widgets.hovered.bg_stroke.color = p.dim;
    v.widgets.active.bg_stroke.color = p.strong;
    v.widgets.open.bg_stroke.color = p.raised;
    v.window_stroke.color = p.raised;
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.inactive.fg_stroke.color = p.text;
    v.widgets.hovered.fg_stroke.color = p.text;
    v.widgets.open.fg_stroke.color = p.text;
    // egui also draws `.strong()` text with this one.
    v.widgets.active.fg_stroke.color = p.strong;
    v
}

/// Gives `ctx` the visuals of the palette in use.
pub fn apply(ctx: &Context) {
    set_both(ctx, visuals(&cur()));
}

// `Context::set_visuals` fills only the slot of the system's current theme, which may
// change or be reported late; the palette alone decides dark or light.
fn set_both(ctx: &Context, v: Visuals) {
    ctx.set_visuals_of(Theme::Dark, v.clone());
    ctx.set_visuals_of(Theme::Light, v);
}

/// Uses the MesloLGM Nerd Font, if present.
pub fn fonts(ctx: &Context) {
    if let Ok(data) = std::fs::read(FONT_PATH) {
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("meslo".into(), Arc::new(FontData::from_owned(data)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "meslo".into());
        }
        ctx.set_fonts(fonts);
    }
}

/// Applies the palette and keeps `ctx` up to date with the saved choice.
/// Call it once per process: each call starts another watcher thread.
pub fn follow(ctx: &Context) {
    let watched = ctx.clone();
    // Watch first, so a change made in between is not missed.
    watch(move || {
        apply(&watched);
        watched.request_repaint();
    });
    apply(ctx);
}

/// [`fonts`] and [`follow`]: the one call an eframe app makes.
/// Call it once per process: each call starts another watcher thread.
pub fn init(ctx: &Context) {
    fonts(ctx);
    follow(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BUILTIN, parse};

    fn palette(id: &str) -> Palette {
        let text = BUILTIN.iter().find(|b| b.0 == id).unwrap().1;
        Palette::from_scheme(&parse(id, text).unwrap())
    }

    #[test]
    fn visuals_use_the_roles() {
        let p = palette("gruvbox-dark-medium");
        let v = visuals(&p);
        assert!(v.dark_mode);
        assert_eq!(v.panel_fill, p.bg);
        assert_eq!(v.window_fill, p.bg);
        assert_eq!(v.override_text_color, Some(p.text));
        assert_eq!(v.extreme_bg_color, p.surface);
        assert_eq!(v.widgets.inactive.bg_fill, p.surface);
        assert_eq!(v.widgets.hovered.bg_fill, p.raised);
        assert_eq!(v.selection.bg_fill, p.raised);
        assert_eq!(v.hyperlink_color, p.accent);
        assert!(!visuals(&palette("solarized-light")).dark_mode);
    }

    #[test]
    fn visuals_take_every_colour_from_the_scheme() {
        for id in ["gruvbox-dark-medium", "solarized-light"] {
            let p = palette(id);
            let v = visuals(&p);
            let w = &v.widgets;
            for state in [&w.noninteractive, &w.inactive, &w.hovered, &w.open] {
                assert_eq!(state.fg_stroke.color, p.text, "{id}");
            }
            assert_eq!(w.active.fg_stroke.color, p.strong, "{id}");
            assert_eq!(w.open.bg_fill, p.raised, "{id}");
            assert_eq!(w.open.weak_bg_fill, p.raised, "{id}");
            assert_eq!(w.hovered.bg_stroke.color, p.dim, "{id}");
            assert_eq!(w.active.bg_stroke.color, p.strong, "{id}");
            assert_eq!(w.open.bg_stroke.color, p.raised, "{id}");
            assert_eq!(v.window_stroke.color, p.raised, "{id}");
            assert_eq!(v.text_cursor.stroke.color, p.text, "{id}");
            assert_eq!(v.weak_text_color, Some(p.on(p.surface, p.dim)), "{id}");
            assert_eq!(v.selection.stroke.color, p.on(p.raised, p.accent), "{id}");
        }
    }

    #[test]
    fn text_cursor_does_not_blink() {
        for id in ["gruvbox-dark-medium", "solarized-light"] {
            assert!(!visuals(&palette(id)).text_cursor.blink, "{id}");
        }
    }

    #[test]
    fn visuals_hold_whatever_the_system_theme() {
        let ctx = Context::default();
        let v = visuals(&palette("solarized-light"));
        set_both(&ctx, v.clone());
        for theme in [Theme::Dark, Theme::Light] {
            assert_eq!(ctx.style_of(theme).visuals.panel_fill, v.panel_fill);
        }
    }
}
