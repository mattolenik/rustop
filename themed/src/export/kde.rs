//! A KDE colour scheme, with the groups and keys of BreezeDark.

use crate::export::{muted, on_fill, surfaces};
use egui::Color32;
use rustop_common::Palette;

/// Two ids, because applying the one already current does nothing.
pub const IDS: [&str; 2] = ["RustopA", "RustopB"];

pub fn colors(p: &Palette, id: &str) -> String {
    let s = surfaces(p);
    let rgb = |c: Color32| format!("{},{},{}", c.r(), c.g(), c.b());
    let group = |name: &str, alternate: Color32, normal: Color32, text: Color32| {
        // Only the hue fill of a selection is beyond `Palette::on`, so it gets one ink.
        let ink = |c: Color32| {
            if normal == s.selection {
                on_fill(p, normal)
            } else {
                p.on(normal, c)
            }
        };
        let entries = [
            ("BackgroundAlternate", alternate),
            ("BackgroundNormal", normal),
            ("DecorationFocus", p.accent),
            ("DecorationHover", p.accent),
            ("ForegroundActive", ink(p.accent)),
            ("ForegroundInactive", ink(p.subtle)),
            ("ForegroundLink", ink(p.blue)),
            ("ForegroundNegative", ink(p.error)),
            ("ForegroundNeutral", ink(p.warn)),
            ("ForegroundNormal", text),
            ("ForegroundPositive", ink(p.ok)),
            ("ForegroundVisited", ink(p.purple)),
        ];
        let lines: String = entries
            .iter()
            .map(|&(key, c)| format!("{key}={}\n", rgb(c)))
            .collect();
        format!("[{name}]\n{lines}\n")
    };
    let plain = |name, alternate, normal| group(name, alternate, normal, on_fill(p, normal));

    let disabled = format!(
        "[ColorEffects:Disabled]\nColor={}\nColorAmount=0\nColorEffect=0\n\
         ContrastAmount=0.65\nContrastEffect=1\nIntensityAmount=0.1\nIntensityEffect=2\n\n",
        rgb(p.surface)
    );
    let inactive = format!(
        "[ColorEffects:Inactive]\nChangeSelectionColor=true\nColor={}\nColorAmount=0.025\n\
         ColorEffect=2\nContrastAmount=0.1\nContrastEffect=2\nEnable=false\n\
         IntensityAmount=0\nIntensityEffect=0\n\n",
        rgb(p.faint)
    );
    let general = format!("[General]\nColorScheme={id}\nName=rustop\nshadeSortColumn=true\n\n");
    let title = rgb(on_fill(p, s.header));
    let dimmed = rgb(muted(p, p.bg));
    let wm = format!(
        "[WM]\nactiveBackground={}\nactiveBlend={title}\nactiveForeground={title}\n\
         inactiveBackground={}\ninactiveBlend={dimmed}\ninactiveForeground={dimmed}\n",
        rgb(s.header),
        rgb(p.bg)
    );

    [
        disabled,
        inactive,
        plain("Colors:Button", p.raised, p.surface),
        plain("Colors:Complementary", p.surface, s.window),
        plain("Colors:Header", p.bg, s.header),
        group("Colors:Header][Inactive", p.surface, p.bg, muted(p, p.bg)),
        plain("Colors:Selection", s.selection, s.selection),
        plain("Colors:Tooltip", p.bg, p.surface),
        plain("Colors:View", p.surface, s.view),
        plain("Colors:Window", p.surface, s.window),
        general,
        "[KDE]\ncontrast=4\n\n".to_string(),
        wm,
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::testing::{builtins, groups};

    #[test]
    fn has_breeze_dark_s_groups_and_keys() {
        let keys = [
            "BackgroundAlternate",
            "BackgroundNormal",
            "DecorationFocus",
            "DecorationHover",
            "ForegroundActive",
            "ForegroundInactive",
            "ForegroundLink",
            "ForegroundNegative",
            "ForegroundNeutral",
            "ForegroundNormal",
            "ForegroundPositive",
            "ForegroundVisited",
        ];
        let expected = [
            "ColorEffects:Disabled",
            "ColorEffects:Inactive",
            "Colors:Button",
            "Colors:Complementary",
            "Colors:Header",
            "Colors:Header][Inactive",
            "Colors:Selection",
            "Colors:Tooltip",
            "Colors:View",
            "Colors:Window",
            "General",
            "KDE",
            "WM",
        ];
        let (_, p) = builtins().remove(0);
        let text = colors(&p, IDS[1]);
        let got = groups(&text);
        let names: Vec<&str> = got.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(names, expected);
        for (group, entries) in &got {
            if group.starts_with("Colors:") {
                let got: Vec<&str> = entries.iter().map(|e| e.0.as_str()).collect();
                assert_eq!(got, keys, "{group}");
            }
        }
        assert!(text.contains("[General]\nColorScheme=RustopB\nName=rustop\n"));
    }
}
