//! How cells look: fonts, fills, borders, alignment and number formats.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::color::Color;
use crate::decode::{Cx, Decode, Defs, Object, decode_map, suggest};
use crate::numfmt::{self, Locale};
use crate::{keyword, object};

keyword! {
    /// Horizontal alignment in a cell.
    pub enum HAlign {
        General = "general",
        Left = "left",
        Center = "center",
        Right = "right",
        Justify = "justify",
        Fill = "fill",
        Distributed = "distributed",
        CenterAcross = "center-across",
    }
}

keyword! {
    /// Vertical alignment in a cell.
    pub enum VAlign {
        Bottom = "bottom",
        Middle = "middle",
        Top = "top",
        Justify = "justify",
        Distributed = "distributed",
    }
}

/// Alignment, written as one or two words: `"center"`, `"right top"`,
/// `"center + middle"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Align {
    /// Across the cell.
    pub h: Option<HAlign>,
    /// Up and down the cell.
    pub v: Option<VAlign>,
}

impl Decode for Align {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        let Value::String(s) = v else {
            cx.expected("an alignment", v);
            return None;
        };
        let mut out = Self::default();
        for word in s.split([' ', '+', ',']).filter(|w| !w.is_empty()) {
            let w = word.to_ascii_lowercase();
            match w.as_str() {
                "start" => out.h = Some(HAlign::Left),
                "end" => out.h = Some(HAlign::Right),
                "horizon" => out.v = Some(VAlign::Middle),
                "centre" => out.h = Some(HAlign::Center),
                _ => {
                    if let Some(h) = HAlign::parse(&w) {
                        // "justify" and "distributed" name both directions;
                        // alone they mean across the cell.
                        out.h = Some(h);
                    } else if let Some(v) = VAlign::parse(&w) {
                        out.v = Some(v);
                    } else {
                        let mut names: Vec<&str> = HAlign::NAMES.to_vec();
                        names.extend(["top", "middle", "bottom"]);
                        cx.error(
                            format!("\"{word}\" is not an alignment"),
                            suggest(&w, &names),
                        );
                        return None;
                    }
                }
            }
        }
        Some(out)
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "type": "string",
            "description": "One or two words, also justify, fill, distributed, center-across: \"right top\"."
        })
    }
}

/// A font weight from 100 to 900. In a workbook a font is bold from 600 on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Weight(pub u16);

const WEIGHTS: &[(&str, u16)] = &[
    ("thin", 100),
    ("extralight", 200),
    ("light", 300),
    ("regular", 400),
    ("normal", 400),
    ("medium", 500),
    ("semibold", 600),
    ("bold", 700),
    ("extrabold", 800),
    ("black", 900),
];

impl Decode for Weight {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Number(n) => match n.as_u64() {
                Some(w @ 1..=1000) => Some(Self(w as u16)),
                _ => {
                    cx.error("a font weight is a number from 1 to 1000", None);
                    None
                }
            },
            Value::String(s) => {
                let lower = s.to_ascii_lowercase().replace(['-', '_', ' '], "");
                if let Some((_, w)) = WEIGHTS.iter().find(|(n, _)| *n == lower) {
                    return Some(Self(*w));
                }
                let names: Vec<&str> = WEIGHTS.iter().map(|(n, _)| *n).collect();
                cx.error(
                    format!("\"{s}\" is not a font weight"),
                    suggest(&lower, &names),
                );
                None
            }
            _ => {
                cx.expected("a font weight", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "A font weight: \"regular\", \"bold\", or a number from 100 to 900. A workbook knows only regular and bold; 600 and more is bold.",
            "anyOf": [{ "type": "integer", "minimum": 1, "maximum": 1000 }, { "type": "string" }]
        })
    }
}

/// A size in points, written as a number or as `"11pt"`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Points(pub f64);

impl Decode for Points {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        let n = match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s
                .trim()
                .strip_suffix("pt")
                .unwrap_or(s)
                .trim()
                .parse::<f64>()
                .ok(),
            _ => None,
        };
        match n {
            Some(n) if (1.0..=409.0).contains(&n) => Some(Self(n)),
            Some(_) => {
                cx.error("a font size is from 1 to 409 points", None);
                None
            }
            None => {
                cx.expected("a size in points, such as 11 or \"11pt\"", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "A size in points: 11 or \"11pt\".",
            "anyOf": [{ "type": "number", "minimum": 1, "maximum": 409 }, { "type": "string" }]
        })
    }
}

keyword! {
    /// A line under text.
    pub enum Underline {
        None = "none",
        Single = "single",
        Double = "double",
        Accounting = "accounting",
        DoubleAccounting = "double-accounting",
    }
}

/// An underline: `true`, `false` or a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnderlineSpec(pub Underline);

impl Decode for UnderlineSpec {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) => Some(Self(Underline::Single)),
            Value::Bool(false) => Some(Self(Underline::None)),
            _ => Underline::decode(v, cx).map(Self),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({ "anyOf": [{ "type": "boolean" }, Underline::schema(defs)] })
    }
}

keyword! {
    /// Text set above or below the line.
    pub enum Script { None = "none", Sub = "sub", Super = "super" }
}

keyword! {
    /// The line of a border.
    pub enum BorderStyle {
        Thin = "thin",
        None = "none",
        Hair = "hair",
        Medium = "medium",
        Thick = "thick",
        Dashed = "dashed",
        Dotted = "dotted",
        Double = "double",
        MediumDashed = "medium-dashed",
        DashDot = "dash-dot",
        MediumDashDot = "medium-dash-dot",
        DashDotDot = "dash-dot-dot",
        MediumDashDotDot = "medium-dash-dot-dot",
        SlantDashDot = "slant-dash-dot",
    }
}

/// One side of a border.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Border {
    /// The line.
    pub style: BorderStyle,
    /// The colour; black if not said.
    pub color: Option<Color>,
}

impl Border {
    /// No line.
    pub const NONE: Self = Self {
        style: BorderStyle::None,
        color: None,
    };
}

impl Decode for Border {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Bool(true) => Some(Self::default()),
            Value::Bool(false) | Value::Null => Some(Self::NONE),
            Value::String(s) => {
                // "thin", "medium #999", "red": a line, a colour or both.
                let mut out = Self::default();
                for word in s.split_whitespace() {
                    if let Some(style) = BorderStyle::parse(&word.to_ascii_lowercase()) {
                        out.style = style;
                    } else if let Ok(c) = Color::parse(word) {
                        out.color = Some(c);
                    } else {
                        let mut names = BorderStyle::NAMES.to_vec();
                        names.push("#rrggbb");
                        cx.error(
                            format!("\"{word}\" is neither a border line nor a colour"),
                            suggest(word, &names),
                        );
                        return None;
                    }
                }
                Some(out)
            }
            Value::Object(map) => {
                let mut out = Self::default();
                for (k, fv) in map {
                    match k.as_str() {
                        "style" => {
                            if let Some(s) = cx.key(k, |cx| BorderStyle::decode(fv, cx)) {
                                out.style = s;
                            }
                        }
                        "color" => out.color = cx.key(k, |cx| Color::decode(fv, cx)),
                        _ => cx.key(k, |cx| {
                            cx.error(
                                format!("unknown property \"{k}\" in a border"),
                                suggest(k, &["style", "color"]),
                            );
                        }),
                    }
                }
                Some(out)
            }
            _ => {
                cx.expected("a border", v);
                None
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        let (style, color) = (BorderStyle::schema(defs), Color::schema(defs));
        defs.named("BorderLine", |_| json!({
            "description": "A border line: true, \"thin\", \"medium #999999\", or { style, color }. false or \"none\" removes it.",
            "anyOf": [
                { "type": "boolean" },
                { "type": "string" },
                { "type": "object", "properties": { "style": style, "color": color } }
            ]
        }))
    }
}

/// The borders of a cell. Sides left out keep what they had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Borders {
    /// The top side.
    pub top: Option<Border>,
    /// The bottom side.
    pub bottom: Option<Border>,
    /// The left side.
    pub left: Option<Border>,
    /// The right side.
    pub right: Option<Border>,
    /// A line from the bottom left to the top right.
    pub diagonal_up: Option<Border>,
    /// A line from the top left to the bottom right.
    pub diagonal_down: Option<Border>,
}

impl Borders {
    /// These borders with the sides of `over` on top.
    pub fn merged(self, over: Self) -> Self {
        Self {
            top: over.top.or(self.top),
            bottom: over.bottom.or(self.bottom),
            left: over.left.or(self.left),
            right: over.right.or(self.right),
            diagonal_up: over.diagonal_up.or(self.diagonal_up),
            diagonal_down: over.diagonal_down.or(self.diagonal_down),
        }
    }
}

impl Decode for Borders {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        const SIDES: &[&str] = &[
            "all",
            "x",
            "y",
            "top",
            "bottom",
            "left",
            "right",
            "diagonal_up",
            "diagonal_down",
        ];
        match v {
            Value::Object(map) if !map.contains_key("style") && !map.contains_key("color") => {
                let mut out = Self::default();
                // The general words first, the sides after, whatever the order.
                for pass in 0..3 {
                    for (k, fv) in map {
                        let key = k.replace('-', "_");
                        let level = match key.as_str() {
                            "all" => 0,
                            "x" | "y" => 1,
                            _ => 2,
                        };
                        if level != pass {
                            continue;
                        }
                        let b = cx.key(k, |cx| {
                            if SIDES.contains(&key.as_str()) {
                                Border::decode(fv, cx)
                            } else {
                                cx.error(
                                    format!("unknown side \"{k}\" of a border"),
                                    suggest(&key, SIDES),
                                );
                                None
                            }
                        });
                        let Some(b) = b else { continue };
                        match key.as_str() {
                            "all" => {
                                out.top = Some(b);
                                out.bottom = Some(b);
                                out.left = Some(b);
                                out.right = Some(b);
                            }
                            "x" => {
                                out.left = Some(b);
                                out.right = Some(b);
                            }
                            "y" => {
                                out.top = Some(b);
                                out.bottom = Some(b);
                            }
                            "top" => out.top = Some(b),
                            "bottom" => out.bottom = Some(b),
                            "left" => out.left = Some(b),
                            "right" => out.right = Some(b),
                            "diagonal_up" => out.diagonal_up = Some(b),
                            _ => out.diagonal_down = Some(b),
                        }
                    }
                }
                Some(out)
            }
            _ => {
                let b = Border::decode(v, cx)?;
                Some(Self {
                    top: Some(b),
                    bottom: Some(b),
                    left: Some(b),
                    right: Some(b),
                    ..Self::default()
                })
            }
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        let b = Border::schema(defs);
        defs.named("Borders", |_| json!({
            "description": "Borders: one border for all four sides, or an object naming sides: all, x (left and right), y (top and bottom), top, bottom, left, right, diagonal-up, diagonal-down.",
            "anyOf": [b, {
                "type": "object",
                "properties": {
                    "all": b, "x": b, "y": b, "top": b, "bottom": b, "left": b, "right": b,
                    "diagonal_up": b, "diagonal_down": b
                }
            }]
        }))
    }
}

keyword! {
    /// A pattern that fills a cell.
    pub enum Pattern {
        Solid = "solid",
        Gray50 = "gray-50",
        Gray75 = "gray-75",
        Gray25 = "gray-25",
        Gray125 = "gray-12",
        Gray0625 = "gray-6",
        HorizontalStripe = "horizontal",
        VerticalStripe = "vertical",
        DiagonalStripe = "diagonal",
        ReverseDiagonalStripe = "reverse-diagonal",
        Crosshatch = "crosshatch",
        DiagonalCrosshatch = "diagonal-crosshatch",
        ThinHorizontal = "thin-horizontal",
        ThinVertical = "thin-vertical",
        ThinDiagonal = "thin-diagonal",
        ThinReverseDiagonal = "thin-reverse-diagonal",
        ThinCrosshatch = "thin-crosshatch",
        ThinDiagonalCrosshatch = "thin-diagonal-crosshatch",
    }
}

/// What fills a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// Nothing.
    None,
    /// One colour, or a pattern in two.
    Pattern {
        /// The pattern.
        pattern: Pattern,
        /// The colour of the fill, or of the pattern's lines.
        color: Color,
        /// The colour behind the lines of a pattern.
        background: Option<Color>,
    },
}

impl Decode for Fill {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::Null | Value::Bool(false) => Some(Self::None),
            Value::String(s) if s == "none" => Some(Self::None),
            Value::Object(map) if !map.contains_key("base") => {
                let mut pattern = Pattern::Solid;
                let mut color = None;
                let mut background = None;
                for (k, fv) in map {
                    match k.as_str() {
                        "pattern" => {
                            if let Some(p) = cx.key(k, |cx| Pattern::decode(fv, cx)) {
                                pattern = p;
                            }
                        }
                        "color" => color = cx.key(k, |cx| Color::decode(fv, cx)),
                        "background" => background = cx.key(k, |cx| Color::decode(fv, cx)),
                        _ => cx.key(k, |cx| {
                            cx.error(
                                format!("unknown property \"{k}\" in a fill"),
                                suggest(k, &["color", "pattern", "background"]),
                            );
                        }),
                    }
                }
                match color {
                    Some(color) => Some(Self::Pattern {
                        pattern,
                        color,
                        background,
                    }),
                    None => {
                        cx.error("a fill needs the property \"color\"", None);
                        None
                    }
                }
            }
            _ => Color::decode(v, cx).map(|color| Self::Pattern {
                pattern: Pattern::Solid,
                color,
                background: None,
            }),
        }
    }

    fn schema(defs: &mut Defs) -> Value {
        json!({
            "description": "The fill of a cell: a colour, \"none\", or { color, pattern, background } for a pattern.",
            "anyOf": [
                Color::schema(defs),
                { "type": "null" },
                { "const": "none" },
                { "type": "object", "properties": {
                    "color": Color::schema(defs), "pattern": Pattern::schema(defs), "background": Color::schema(defs)
                }, "required": ["color"] }
            ]
        })
    }
}

/// Text turned in a cell: degrees from -90 to 90, or stacked letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    /// Degrees; positive turns the text upwards.
    Degrees(i16),
    /// One letter below the other.
    Stacked,
}

impl Decode for Rotation {
    fn decode(v: &Value, cx: &mut Cx) -> Option<Self> {
        match v {
            Value::String(s) if s == "stacked" || s == "vertical" => Some(Self::Stacked),
            Value::Number(n) => match n.as_f64() {
                Some(d) if (-90.0..=90.0).contains(&d) && d.fract() == 0.0 => {
                    Some(Self::Degrees(d as i16))
                }
                _ => {
                    cx.error(
                        "a rotation is a whole number of degrees from -90 to 90",
                        None,
                    );
                    None
                }
            },
            _ => {
                cx.expected("a rotation in degrees, or \"stacked\"", v);
                None
            }
        }
    }

    fn schema(_: &mut Defs) -> Value {
        json!({
            "description": "Text turned by -90 to 90 degrees, or \"stacked\" for one letter below the other.",
            "anyOf": [{ "type": "integer", "minimum": -90, "maximum": 90 }, { "const": "stacked" }]
        })
    }
}

object! {
    /// How a cell looks. Every property is optional; what is left out comes
    /// from the style underneath: the column, the row, a named style.
    pub struct StyleProps {
        /// The font family, such as "Calibri" or "Arial", or "heading" or "body" for a font of the theme.
        pub font: Option<String>,
        /// The font size in points.
        pub size: Option<Points>,
        /// The font weight: "regular" or "bold".
        pub weight: Option<Weight>,
        /// Whether the text is bold; short for the weight.
        pub bold: Option<bool>,
        /// Whether the text is italic.
        pub italic: Option<bool>,
        /// A line under the text: true, or "single", "double", "accounting", "double-accounting".
        pub underline: Option<UnderlineSpec>,
        /// Whether the text is struck through.
        pub strike: Option<bool>,
        /// Text set above or below the line: "super" or "sub".
        pub script: Option<Script>,
        /// The colour of the text.
        pub color: Option<Color>,
        /// The fill of the cell.
        pub fill: Option<Fill>,
        /// The borders of the cell.
        pub border: Option<Borders>,
        /// The alignment: "left", "center", "right", and "top", "middle", "bottom".
        pub align: Option<Align>,
        /// The vertical alignment alone: "top", "middle", "bottom".
        pub valign: Option<VAlign>,
        /// Whether long text wraps onto several lines.
        pub wrap: Option<bool>,
        /// Whether text is made smaller until it fits the cell.
        pub shrink: Option<bool>,
        /// Text turned by -90 to 90 degrees, or "stacked".
        pub rotate: Option<Rotation>,
        /// How far the text is moved in from the edge, in steps of about three spaces, from 0 to 250.
        pub indent: Option<u8>,
        /// The number format: a name such as "integer", "number", "currency", "accounting", "percent" (with the decimals the values need), "date", "time", "datetime", "duration", "scientific", "fraction", "text", or a format code such as "#,##0.00" or "yyyy-mm-dd".
        pub format: Option<String>,
        /// Whether the cell is locked when the sheet is protected. Cells are locked by default.
        pub locked: Option<bool>,
        /// Whether the formula is hidden when the sheet is protected.
        pub hide_formula: Option<bool>,
    }
}

impl StyleProps {
    /// These properties with those of `over` on top.
    pub fn merged(&self, over: &Self) -> Self {
        let border = match (self.border, over.border) {
            (Some(a), Some(b)) => Some(a.merged(b)),
            (a, b) => b.or(a),
        };
        // Bold and weight are two words for one thing: the later one wins.
        let (weight, bold) = if over.weight.is_some() || over.bold.is_some() {
            (over.weight, over.bold)
        } else {
            (self.weight, self.bold)
        };
        let (align, valign) = {
            let mut a = self.align.unwrap_or_default();
            if let Some(v) = self.valign {
                a.v = Some(v);
            }
            if let Some(o) = over.align {
                a.h = o.h.or(a.h);
                a.v = o.v.or(a.v);
            }
            if let Some(v) = over.valign {
                a.v = Some(v);
            }
            ((a != Align::default()).then_some(a), None)
        };
        Self {
            font: over.font.clone().or_else(|| self.font.clone()),
            size: over.size.or(self.size),
            weight,
            bold,
            italic: over.italic.or(self.italic),
            underline: over.underline.or(self.underline),
            strike: over.strike.or(self.strike),
            script: over.script.or(self.script),
            color: over.color.or(self.color),
            fill: over.fill.or(self.fill),
            border,
            align,
            valign,
            wrap: over.wrap.or(self.wrap),
            shrink: over.shrink.or(self.shrink),
            rotate: over.rotate.or(self.rotate),
            indent: over.indent.or(self.indent),
            format: over.format.clone().or_else(|| self.format.clone()),
            locked: over.locked.or(self.locked),
            hide_formula: over.hide_formula.or(self.hide_formula),
        }
    }

    /// Whether nothing is set.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the font is bold.
    pub fn is_bold(&self) -> bool {
        match (self.bold, self.weight) {
            (Some(b), _) => b,
            (None, Some(w)) => w.0 >= 600,
            (None, None) => false,
        }
    }

    /// The horizontal alignment, if one is set.
    pub fn halign(&self) -> Option<HAlign> {
        self.align.and_then(|a| a.h)
    }

    /// The vertical alignment, if one is set.
    pub fn v_align(&self) -> Option<VAlign> {
        self.valign.or(self.align.and_then(|a| a.v))
    }
}

/// The number formats that have a name.
pub const FORMAT_NAMES: &[&str] = &[
    "general",
    "integer",
    "number",
    "currency",
    "accounting",
    "percent",
    "percent1",
    "percent2",
    "date",
    "date-long",
    "time",
    "time-seconds",
    "datetime",
    "duration",
    "scientific",
    "fraction",
    "text",
    "year-month",
];

/// What decides how named formats come out.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatContext {
    /// The conventions of the language.
    pub locale: Locale,
    /// The currency sign.
    pub currency: String,
    /// How many decimals the currency has.
    pub currency_decimals: u8,
    /// Whether a format with a currency was asked for.
    pub(crate) asked: Asked,
}

/// A mark that is shared by all who have a copy of it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Asked(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Asked {
    pub(crate) fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn set(&self, to: bool) {
        self.0.store(to, std::sync::atomic::Ordering::Relaxed);
    }
}

impl PartialEq for Asked {
    /// It says nothing about how formats come out.
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Default for FormatContext {
    fn default() -> Self {
        Self::new(None, None, None)
    }
}

/// Currencies with their signs and decimals.
const CURRENCIES: &[(&str, &str, u8)] = &[
    ("EUR", "€", 2),
    ("USD", "$", 2),
    ("GBP", "£", 2),
    ("JPY", "¥", 0),
    ("CNY", "¥", 2),
    ("CHF", "CHF", 2),
    ("CAD", "CA$", 2),
    ("AUD", "A$", 2),
    ("INR", "₹", 2),
    ("BRL", "R$", 2),
    ("KRW", "₩", 0),
    ("SEK", "kr", 2),
    ("NOK", "kr", 2),
    ("DKK", "kr", 2),
    ("PLN", "zł", 2),
    ("CZK", "Kč", 2),
    ("HUF", "Ft", 0),
    ("TRY", "₺", 2),
    ("MXN", "MX$", 2),
    ("ZAR", "R", 2),
];

impl FormatContext {
    /// The context of a language, a region and a currency code or sign.
    pub fn new(lang: Option<&str>, region: Option<&str>, currency: Option<&str>) -> Self {
        let locale = Locale::find(lang.unwrap_or("en"), region);
        let default_code = match (locale.lang, region.map(str::to_ascii_uppercase).as_deref()) {
            (_, Some("CH")) => "CHF",
            (_, Some("GB")) => "GBP",
            ("en", _) => "USD",
            ("pt", Some("BR")) => "BRL",
            _ => "EUR",
        };
        let given = currency.unwrap_or(default_code);
        let (sign, decimals) = match CURRENCIES
            .iter()
            .find(|(code, _, _)| code.eq_ignore_ascii_case(given))
        {
            Some((_, sign, d)) => ((*sign).to_owned(), *d),
            None => (given.to_owned(), 2),
        };
        Self {
            locale,
            currency: sign,
            currency_decimals: decimals,
            asked: Asked::default(),
        }
    }

    /// The format code of a name, or the code itself if it is not a name.
    pub fn resolve(&self, format: &str) -> String {
        let key = format.trim().to_ascii_lowercase().replace('_', "-");
        let sign = format!("\"{}\"", self.currency.replace('"', ""));
        let dec = if self.currency_decimals == 0 {
            String::new()
        } else {
            format!(".{}", "0".repeat(self.currency_decimals as usize))
        };
        if matches!(key.as_str(), "currency" | "accounting") {
            self.asked.set(true);
        }
        match key.as_str() {
            "general" => "General".into(),
            "integer" => "#,##0".into(),
            "number" => "#,##0.00".into(),
            "currency" => {
                if self.locale.currency_after {
                    format!("#,##0{dec} {sign}")
                } else {
                    format!("{sign}#,##0{dec}")
                }
            }
            "accounting" => {
                if self.locale.currency_after {
                    format!(
                        "_-* #,##0{dec} {sign}_-;-* #,##0{dec} {sign}_-;_-* \"-\"?? {sign}_-;_-@_-"
                    )
                } else {
                    format!(
                        "_({sign}* #,##0{dec}_);_({sign}* (#,##0{dec});_({sign}* \"-\"??_);_(@_)"
                    )
                }
            }
            "percent" => "0%".into(),
            "percent1" => "0.0%".into(),
            "percent2" => "0.00%".into(),
            "date" => self.locale.date.into(),
            "date-long" => match self.locale.lang {
                "en" => "d mmmm yyyy".into(),
                "de" => "d. mmmm yyyy".into(),
                _ => "d mmmm yyyy".into(),
            },
            "time" => "hh:mm".into(),
            "time-seconds" => "hh:mm:ss".into(),
            "datetime" => format!("{} hh:mm", self.locale.date),
            "duration" => "[h]:mm:ss".into(),
            "scientific" => "0.00E+00".into(),
            "fraction" => "# ?/?".into(),
            "text" => "@".into(),
            "year-month" => "yyyy-mm".into(),
            _ => format.to_owned(),
        }
    }
}

/// Whether a format is the name `percent`, whose decimals follow the values.
pub(crate) fn is_percent(format: &str) -> bool {
    format.trim().eq_ignore_ascii_case("percent")
}

/// How many decimals `percent` shows for a value: as many as it was given,
/// up to four, and few for what was calculated and does not come out even.
pub(crate) fn percent_places(v: f64, calculated: bool) -> usize {
    let most = if calculated { 2 } else { 4 };
    let mut hundredths = v.abs() * 100.0;
    // Beyond this there is nothing behind the point that was meant.
    if !hundredths.is_finite() || hundredths >= 1e9 {
        return 0;
    }
    for places in 0..=most {
        if (hundredths - hundredths.round()).abs() < 1e-6 {
            return places;
        }
        hundredths *= 10.0;
    }
    if calculated && v.abs() >= 0.01 { 1 } else { 2 }
}

/// The code of `percent` with some decimals.
pub(crate) fn percent_code(places: usize) -> &'static str {
    ["0%", "0.0%", "0.00%", "0.000%", "0.0000%"][places.min(4)]
}

/// Named styles: each an object of properties that may extend others.
#[derive(Debug, Clone, Default)]
pub struct StyleSheet {
    styles: BTreeMap<String, StyleProps>,
}

/// How deep `extends` may go.
const MAX_EXTENDS: usize = 16;

impl StyleSheet {
    /// Reads the styles of a workbook and resolves `extends`.
    pub fn decode(raw: &BTreeMap<String, Value>, cx: &mut Cx) -> Self {
        let mut out = Self::default();
        for name in raw.keys() {
            let mut chain = Vec::new();
            if let Some(props) = Self::resolve(name, raw, cx, &mut chain) {
                out.styles.insert(name.clone(), props);
            }
        }
        out
    }

    fn resolve(
        name: &str,
        raw: &BTreeMap<String, Value>,
        cx: &mut Cx,
        chain: &mut Vec<String>,
    ) -> Option<StyleProps> {
        let v = raw.get(name)?;
        let Value::Object(map) = v else {
            cx.key(name, |cx| cx.expected("an object of style properties", v));
            return None;
        };
        if chain.iter().any(|c| c == name) || chain.len() >= MAX_EXTENDS {
            cx.key(name, |cx| {
                cx.error(
                    format!(
                        "the style \"{name}\" extends itself: {} → {name}",
                        chain.join(" → ")
                    ),
                    None,
                );
            });
            return None;
        }
        chain.push(name.to_owned());
        let mut base = StyleProps::default();
        let mut own = Map::new();
        for (k, fv) in map {
            if k == "extends" {
                let parents: Vec<String> = match fv {
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => a
                        .iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect(),
                    _ => {
                        cx.key(name, |cx| {
                            cx.key(k, |cx| cx.expected("a style name or a list of names", fv))
                        });
                        Vec::new()
                    }
                };
                for p in parents {
                    if !raw.contains_key(&p) {
                        let names: Vec<&str> = raw.keys().map(String::as_str).collect();
                        cx.key(name, |cx| {
                            cx.key(k, |cx| {
                                cx.error(
                                    format!("there is no style named \"{p}\""),
                                    suggest(&p, &names),
                                )
                            });
                        });
                        continue;
                    }
                    if let Some(parent) = Self::resolve(&p, raw, cx, chain) {
                        base = base.merged(&parent);
                    }
                }
            } else {
                own.insert(k.clone(), fv.clone());
            }
        }
        chain.pop();
        let props: StyleProps = cx.key(name, |cx| decode_map(&own, cx));
        Some(base.merged(&props))
    }

    /// A style by its name.
    pub fn get(&self, name: &str) -> Option<&StyleProps> {
        self.styles.get(name)
    }

    /// The names of all styles.
    pub fn names(&self) -> Vec<&str> {
        self.styles.keys().map(String::as_str).collect()
    }
}

/// Checks the number format of a style and reports what is wrong with it.
pub fn check_format(props: &StyleProps, fmt: &FormatContext, cx: &mut Cx) {
    if let Some(f) = &props.format {
        let code = fmt.resolve(f);
        if let Err(e) = numfmt::validate(&code) {
            cx.key("format", |cx| {
                cx.error(
                    format!("\"{f}\" is not a number format: {e}"),
                    Some(format!(
                        "use a name ({}) or a format code such as \"#,##0.00\" or \"yyyy-mm-dd\"",
                        FORMAT_NAMES.join(", ")
                    )),
                );
            });
        }
    }
}

/// The field names of [`StyleProps`], to tell style keys from others.
pub fn style_keys() -> Vec<&'static str> {
    let mut out = Vec::new();
    StyleProps::field_names(&mut out);
    out
}
