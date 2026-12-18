//! Colours as they are written in JSON.

use serde_json::{Value, json};

use crate::decode::{Cx, Decode, Defs, closest};

/// An opaque colour as red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Color(pub u8, pub u8, pub u8);

const NAMES: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

impl Color {
    /// Black.
    pub const BLACK: Self = Self(0, 0, 0);
    /// White.
    pub const WHITE: Self = Self(255, 255, 255);

    /// A colour from `0xRRGGBB`.
    pub const fn from_u32(n: u32) -> Self {
        Self((n >> 16) as u8, (n >> 8) as u8, n as u8)
    }

    /// The colour as `0xRRGGBB`.
    pub const fn to_u32(self) -> u32 {
        (self.0 as u32) << 16 | (self.1 as u32) << 8 | self.2 as u32
    }

    /// The colour as `RRGGBB`.
    pub fn hex(self) -> String {
        format!("{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    /// Reads `#rgb`, `#rrggbb`, `rgb(r, g, b)` or a name such as `navy`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let t = s.trim();
        if let Some(hex) = t.strip_prefix('#') {
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!(
                    "\"{s}\" is not a colour: after # come hexadecimal digits"
                ));
            }
            return match hex.len() {
                3 => {
                    let n = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
                    let (r, g, b) = ((n >> 8) & 15, (n >> 4) & 15, n & 15);
                    Ok(Self((r * 17) as u8, (g * 17) as u8, (b * 17) as u8))
                }
                6 => Ok(Self::from_u32(
                    u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?,
                )),
                8 => Err(format!(
                    "\"{s}\" has an opacity; cells in a workbook take opaque colours only"
                )),
                _ => Err(format!("\"{s}\" is not a colour: write #rgb or #rrggbb")),
            };
        }
        let lower = t.to_ascii_lowercase();
        if let Some(inner) = lower.strip_prefix("rgb(").and_then(|x| x.strip_suffix(')')) {
            let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
            if parts.len() != 3 {
                return Err(format!(
                    "\"{s}\" is not a colour: rgb() takes three numbers"
                ));
            }
            let mut out = [0u8; 3];
            for (i, p) in parts.iter().enumerate() {
                let n = if let Some(pc) = p.strip_suffix('%') {
                    pc.trim().parse::<f64>().ok().map(|v| v * 255.0 / 100.0)
                } else {
                    p.parse::<f64>().ok()
                };
                match n {
                    Some(v) if (0.0..=255.5).contains(&v) => out[i] = v.round().min(255.0) as u8,
                    _ => {
                        return Err(format!(
                            "\"{s}\" is not a colour: each part is 0 to 255, or 0% to 100%"
                        ));
                    }
                }
            }
            return Ok(Self(out[0], out[1], out[2]));
        }
        let key = lower.replace([' ', '-', '_'], "");
        if let Some((_, n)) = NAMES.iter().find(|(name, _)| *name == key) {
            return Ok(Self::from_u32(*n));
        }
        let hint = closest(&key, NAMES.iter().map(|(n, _)| *n));
        Err(match hint {
            Some(h) => format!("\"{s}\" is not a colour; did you mean \"{h}\"?"),
            None => format!("\"{s}\" is not a colour"),
        })
    }

    /// How bright the colour looks, from 0 to 1.
    pub fn luminance(self) -> f64 {
        (0.2126 * f64::from(self.0) + 0.7152 * f64::from(self.1) + 0.0722 * f64::from(self.2))
            / 255.0
    }

    /// The colour mixed with white (positive) or black (negative), from -1 to 1.
    pub fn tint(self, amount: f64) -> Self {
        let mix = |c: u8| -> u8 {
            let c = f64::from(c);
            let v = if amount >= 0.0 {
                c + (255.0 - c) * amount
            } else {
                c * (1.0 + amount)
            };
            v.round().clamp(0.0, 255.0) as u8
        };
        Self(mix(self.0), mix(self.1), mix(self.2))
    }
}

impl Decode for Color {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        let Value::String(s) = v else {
            cx.expected("a colour", v);
            return None;
        };
        match Self::parse(s) {
            Ok(c) => Some(c),
            Err(e) => {
                cx.error(
                    e,
                    Some(
                        "write a colour such as \"#1a2b3c\", \"navy\" or \"rgb(20, 40, 60)\""
                            .into(),
                    ),
                );
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "type": "string",
            "description": "A colour: \"#rgb\", \"#rrggbb\", \"rgb(r, g, b)\" or a name such as \"navy\"."
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(Color::parse("#1a2b3c"), Ok(Color(0x1a, 0x2b, 0x3c)));
        assert_eq!(Color::parse("#fa0"), Ok(Color(255, 170, 0)));
        assert_eq!(Color::parse("Navy"), Ok(Color(0, 0, 128)));
        assert_eq!(Color::parse("dark blue"), Ok(Color(0, 0, 139)));
        assert_eq!(Color::parse("rgb(20, 40, 60)"), Ok(Color(20, 40, 60)));
        assert_eq!(Color::parse("rgb(100%, 0%, 50%)"), Ok(Color(255, 0, 128)));
        assert!(Color::parse("#12").is_err());
        assert!(Color::parse("#gggggg").is_err());
        assert!(Color::parse("#11223344").unwrap_err().contains("opacity"));
        assert!(Color::parse("nvy").unwrap_err().contains("navy"));
        assert!(Color::parse("rgb(300,0,0)").is_err());
        assert_eq!(Color(0x1a, 0x2b, 0x3c).hex(), "1A2B3C");
    }
}
