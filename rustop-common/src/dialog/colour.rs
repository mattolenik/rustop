//! Colours as GTK reads them: for markup, and for the options that take one.

/// A colour name, `#rgb` and longer, `rgb()` or `rgba()`: red, green, blue and alpha from 0 to 1.
// shortcut: X11's numbered names (grey50) and `hsl()` are not read, add them if a script uses one.
pub fn parse(s: &str) -> Option<[f64; 4]> {
    if let Some(rest) = s.strip_prefix("rgba") {
        return function(rest, true);
    }
    if let Some(rest) = s.strip_prefix("rgb") {
        return function(rest, false);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return digits(hex);
    }
    let name: String = s.chars().filter(|c| *c != ' ').map(|c| c.to_ascii_lowercase()).collect();
    let (_, rgb) = NAMES.iter().find(|(n, _)| *n == name)?;
    let part = |shift: u32| f64::from((rgb >> shift) as u8) / 255.0;
    Some([part(16), part(8), part(0), 1.0])
}

/// 0 to 1 as a byte.
pub fn byte(x: f64) -> u8 {
    (x * 255.0).round() as u8
}

/// The part from the bracket on.
fn function(s: &str, alpha: bool) -> Option<[f64; 4]> {
    let inside = s.trim().strip_prefix('(')?.strip_suffix(')')?;
    let parts: Vec<&str> = inside.split(',').map(str::trim).collect();
    if parts.len() != 3 + usize::from(alpha) {
        return None;
    }
    let number = |s: &str| s.parse::<f64>().ok().filter(|x| x.is_finite());
    let mut rgba = [1.0; 4];
    for (i, part) in parts.iter().enumerate() {
        let x = match part.strip_suffix('%') {
            _ if i == 3 => number(part)?,
            Some(percent) => number(percent)? / 100.0,
            None => number(part)? / 255.0,
        };
        rgba[i] = x.clamp(0.0, 1.0);
    }
    Some(rgba)
}

/// One to four hex digits for each of red, green and blue; one or two if there is an alpha too.
fn digits(hex: &str) -> Option<[f64; 4]> {
    let (parts, each) = match hex.len() {
        n @ (3 | 6 | 9 | 12) => (3, n / 3),
        n @ (4 | 8) => (4, n / 4),
        _ => return None,
    };
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let most = f64::from((1_u32 << (4 * each)) - 1);
    let mut rgba = [1.0; 4];
    for (i, x) in rgba.iter_mut().enumerate().take(parts) {
        *x = f64::from(u32::from_str_radix(&hex[i * each..(i + 1) * each], 16).ok()?) / most;
    }
    Some(rgba)
}

/// CSS's names, with GTK's values.
const NAMES: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc), ("bisque", 0xffe4c4), ("black", 0x000000), ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a), ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c),
    ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b), ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f), ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f), ("darkslateblue", 0x483d8b), ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3), ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969), ("dodgerblue", 0x1e90ff), ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22), ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080), ("green", 0x008000),
    ("greenyellow", 0xadff2f), ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6), ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3), ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1), ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899), ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32), ("linen", 0xfaf0e6), ("magenta", 0xff00ff),
    ("maroon", 0x800000), ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee), ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc), ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970), ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1), ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead), ("navy", 0x000080), ("oldlace", 0xfdf5e6),
    ("olive", 0x808000), ("olivedrab", 0x6b8e23), ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee), ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f), ("pink", 0xffc0cb), ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399), ("red", 0xff0000), ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072), ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd),
    ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa), ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c), ("teal", 0x008080), ("thistle", 0xd8bfd8), ("tomato", 0xff6347), ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee), ("wheat", 0xf5deb3), ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_digits_and_functions() {
        let bytes = |s: &str| parse(s).map(|rgba| rgba.map(byte));
        for (given, want) in [
            ("Dark Sea Green", Some([143, 188, 143, 255])),
            ("#f80", Some([255, 136, 0, 255])),
            ("#ff800080", Some([255, 128, 0, 128])),
            ("#fff888000", Some([255, 136, 0, 255])),
            ("rgb( 100% , 50%, 0 ) ", Some([255, 128, 0, 255])),
            ("rgba(300,-4,3,.5)", Some([255, 0, 3, 128])),
            ("rgb(1,2,3,4)", None),
            ("rgb(nan,inf,3)", None),
            ("#ff800", None),
            ("#é1", None),
            ("#+12", None),
            ("nonsense", None),
            ("", None),
        ] {
            assert_eq!(bytes(given), want, "{given}");
        }
    }
}
