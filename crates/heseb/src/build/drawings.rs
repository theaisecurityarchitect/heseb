//! Pictures and text boxes: what floats above the cells.

use super::*;
use crate::bare::bare;
use crate::color::ThemeColor;
use crate::files::{self, FileBytes, ImageFormat};
use crate::model::{Image, LineEnd, Paint, Shape, TextBox};
use crate::style::{HAlign, VAlign};

/// A checked picture.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanImage {
    /// The cell of its top left corner.
    pub at: CellRef,
    /// The file.
    pub data: FileBytes,
    /// Its kind.
    pub format: ImageFormat,
    /// The width on the sheet in pixels.
    pub width: f64,
    /// The height on the sheet in pixels.
    pub height: f64,
    /// A description. `Some("")` marks decoration.
    pub alt: Option<String>,
    /// Where a click leads.
    pub link: Option<PlanLink>,
}

/// How a line is broken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum Dash {
    #[default]
    Solid,
    Dotted,
    Dashed,
    DashDotted,
    LongDashed,
}

/// A checked shape or line.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanShape {
    /// The name of the shape in DrawingML.
    pub preset: &'static str,
    /// Whether its ends are as round as can be.
    pub pill: bool,
    /// Its place, size, look and text. For a line, the corner is the first
    /// of the two cells across and down.
    pub body: PlanTextBox,
    /// For a line to a cell, the last of the two cells across and down.
    pub to: Option<CellRef>,
    /// Whether a line runs from right to left.
    pub flip_h: bool,
    /// Whether a line runs upwards.
    pub flip_v: bool,
    /// How far it is turned clockwise, in 60,000ths of a degree, less than
    /// a full turn.
    pub turn: u32,
    /// How its line is broken.
    pub dash: Dash,
    /// What the start of a line looks like.
    pub start: LineEnd,
    /// What its end looks like.
    pub end: LineEnd,
}

/// A degree as a drawing counts it.
pub const DEGREE: u32 = 60_000;

/// The shapes with a word of their own.
const SHAPES: [(&str, &str); 19] = [
    ("rect", "rect"),
    ("rounded", "roundRect"),
    ("ellipse", "ellipse"),
    ("triangle", "triangle"),
    ("diamond", "diamond"),
    ("arrow_right", "rightArrow"),
    ("arrow_left", "leftArrow"),
    ("arrow_up", "upArrow"),
    ("arrow_down", "downArrow"),
    ("chevron", "chevron"),
    ("pentagon", "homePlate"),
    ("star", "star5"),
    ("hexagon", "hexagon"),
    ("cloud", "cloud"),
    ("callout", "wedgeRoundRectCallout"),
    ("heart", "heart"),
    ("plus", "plus"),
    ("pill", "roundRect"),
    ("line", "line"),
];

/// Other shapes, by their names in DrawingML.
const PRESETS: &[&str] = &[
    "bentArrow",
    "bevel",
    "blockArc",
    "bracePair",
    "bracketPair",
    "can",
    "circularArrow",
    "cloudCallout",
    "cube",
    "donut",
    "flowChartAlternateProcess",
    "flowChartCollate",
    "flowChartConnector",
    "flowChartDecision",
    "flowChartDelay",
    "flowChartDisplay",
    "flowChartDocument",
    "flowChartExtract",
    "flowChartInputOutput",
    "flowChartInternalStorage",
    "flowChartMagneticDisk",
    "flowChartMagneticDrum",
    "flowChartMagneticTape",
    "flowChartManualInput",
    "flowChartManualOperation",
    "flowChartMerge",
    "flowChartMultidocument",
    "flowChartOffpageConnector",
    "flowChartOnlineStorage",
    "flowChartOr",
    "flowChartPredefinedProcess",
    "flowChartPreparation",
    "flowChartProcess",
    "flowChartPunchedCard",
    "flowChartPunchedTape",
    "flowChartSort",
    "flowChartSummingJunction",
    "flowChartTerminator",
    "foldedCorner",
    "frame",
    "leftBrace",
    "leftBracket",
    "leftRightArrow",
    "lightningBolt",
    "moon",
    "noSmoking",
    "notchedRightArrow",
    "octagon",
    "parallelogram",
    "quadArrow",
    "ribbon",
    "ribbon2",
    "rightBrace",
    "rightBracket",
    "rtTriangle",
    "smileyFace",
    "star12",
    "star4",
    "star6",
    "star8",
    "stripedRightArrow",
    "sun",
    "trapezoid",
    "upDownArrow",
    "uturnArrow",
    "wave",
    "wedgeEllipseCallout",
    "wedgeRectCallout",
];

/// A checked text box.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanTextBox {
    /// The cell of its top left corner.
    pub at: CellRef,
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The text.
    pub text: String,
    /// The font family.
    pub font: Option<String>,
    /// The font size in points.
    pub size: Option<f64>,
    /// Whether the text is bold.
    pub bold: bool,
    /// Whether the text is italic.
    pub italic: bool,
    /// Whether the text is underlined.
    pub underline: bool,
    /// The colour of the text.
    pub color: Option<Color>,
    /// The colour inside; `None` leaves the writer's default.
    pub fill: Option<Paint>,
    /// The colour of the line around.
    pub line: Option<Paint>,
    /// The width of the line in points.
    pub line_width: Option<f64>,
    /// Where the text stands across the box.
    pub align: Option<HAlign>,
    /// Where the text stands up and down the box.
    pub valign: Option<VAlign>,
    /// A description.
    pub alt: Option<String>,
}

/// The widest and highest a picture or text box may be on a sheet.
pub(super) const MAX_SIDE: f64 = 10_000.0;

impl Builder<'_> {
    pub(super) fn alt(&mut self, alt: Option<&String>, path: &str) -> Option<String> {
        let alt = alt?;
        if utf16_len(alt) > 255 {
            self.err(
                path,
                format!(
                    "a description has up to 255 characters; this one has {}",
                    utf16_len(alt)
                ),
                None,
            );
            return None;
        }
        self.clean(alt, path)
    }

    fn image(&mut self, si: usize, im: &Image, path: &str) -> Option<PlanImage> {
        let at = self.origin(im.at.as_deref(), &format!("{path}/at"))?;
        let sp = format!("{path}/src");
        let data: FileBytes = match files::data_address(&im.src) {
            Some(Ok(bytes)) => Arc::new(bytes),
            Some(Err(why)) => {
                self.err(
                    &sp,
                    why,
                    Some("write \"data:image/png;base64,\" and then the file in base64".into()),
                );
                return None;
            }
            None => match self.files.get(&im.src) {
                Some(d) => d.clone(),
                None => {
                    let names: Vec<&str> = self.files.names().collect();
                    let hint = suggest(&im.src, &names).or_else(|| {
                        Some(if names.is_empty() {
                            "no files were handed over; pass the picture along with the workbook, or write it as a data: address".to_owned()
                        } else {
                            "Heseb opens no files and no web addresses on its own; name one of the files handed over".to_owned()
                        })
                    });
                    let shown: String = im.src.chars().take(80).collect();
                    self.err(&sp, format!("there is no file named \"{shown}\""), hint);
                    return None;
                }
            },
        };
        let probe = match files::probe(&data) {
            Ok(p) => p,
            Err(why) => {
                self.err(
                    &sp,
                    why,
                    Some("a sheet takes PNG, JPEG, GIF and BMP pictures".into()),
                );
                return None;
            }
        };
        // What a photo tells besides its pixels stays here. A file that is
        // used again is looked through once.
        let data = match self.bare.get(&im.src) {
            Some(d) => Arc::clone(d),
            None => {
                let d = Arc::new(bare(&data, probe.format).unwrap_or_default());
                if files::probe(&d) != Ok(probe) {
                    self.err(&sp, "the picture file is cut short or damaged", None);
                    return None;
                }
                if self.files.get(&im.src).is_some() {
                    self.bare.insert(im.src.clone(), Arc::clone(&d));
                }
                d
            }
        };
        self.picture_bytes = self.picture_bytes.saturating_add(data.len());
        if self.picture_bytes > self.limits.picture_bytes {
            self.err(
                &sp,
                format!(
                    "the pictures of a workbook have up to {} bytes together",
                    self.limits.picture_bytes
                ),
                None,
            );
            return None;
        }
        // The size the picture has on a screen of 96 pixels per inch.
        let own_w = f64::from(probe.width) * 96.0 / probe.dpi_x;
        let own_h = f64::from(probe.height) * 96.0 / probe.dpi_y;
        for (key, v) in [("width", im.width), ("height", im.height)] {
            if let Some(v) = v {
                if !(1.0..=MAX_SIDE).contains(&v) {
                    self.err(
                        &format!("{path}/{key}"),
                        format!("a picture is from 1 to {MAX_SIDE} pixels wide and high"),
                        None,
                    );
                    return None;
                }
            }
        }
        let (width, height) = match (im.width, im.height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * own_h / own_w),
            (None, Some(h)) => (h * own_w / own_h, h),
            (None, None) => (own_w, own_h),
        };
        if !(0.5..=MAX_SIDE).contains(&width) || !(0.5..=MAX_SIDE).contains(&height) {
            self.err(
                path,
                format!(
                    "the picture would be {width:.0} by {height:.0} pixels on the sheet; up to {MAX_SIDE} are possible"
                ),
                Some("give a \"width\" in pixels".into()),
            );
            return None;
        }
        let alt = self.alt(im.alt.as_ref(), &format!("{path}/alt"));
        let link = match &im.link {
            Some(l) => Some(self.link(l, si, &format!("{path}/link"))?),
            None => None,
        };
        Some(PlanImage {
            at,
            data,
            format: probe.format,
            width,
            height,
            alt,
            link,
        })
    }

    pub(super) fn text_box(&mut self, t: &TextBox, path: &str) -> Option<PlanTextBox> {
        let at = self.origin(t.at.as_deref(), &format!("{path}/at"))?;
        if !(8.0..=MAX_SIDE).contains(&t.width) || !(8.0..=MAX_SIDE).contains(&t.height) {
            self.err(
                path,
                format!("a text box is from 8 to {MAX_SIDE} pixels wide and high"),
                None,
            );
            return None;
        }
        if let Some(s) = t.size {
            if !(1.0..=409.0).contains(&s) {
                self.err(
                    &format!("{path}/size"),
                    "a font size is from 1 to 409 points",
                    None,
                );
                return None;
            }
        }
        if let Some(w) = t.line_width {
            if !(0.25..=100.0).contains(&w) {
                self.err(
                    &format!("{path}/line_width"),
                    "a line is from 0.25 to 100 points wide",
                    None,
                );
                return None;
            }
        }
        let font = match &t.font {
            Some(f) => {
                let fp = format!("{path}/font");
                if f.trim().is_empty() || utf16_len(f) > 31 {
                    self.err(&fp, "the name of a font has 1 to 31 characters", None);
                    return None;
                }
                Some(self.clean(f, &fp)?)
            }
            None => None,
        };
        let text = self.clean(&t.text, &format!("{path}/text"))?;
        let (align, valign) = match t.align {
            Some(a) => {
                let ap = format!("{path}/align");
                let h = match a.h {
                    None | Some(HAlign::General) => None,
                    Some(h @ (HAlign::Left | HAlign::Center | HAlign::Right)) => Some(h),
                    Some(_) => {
                        self.err(
                            &ap,
                            "the text of a box stands \"left\", \"center\" or \"right\"",
                            None,
                        );
                        return None;
                    }
                };
                let v = match a.v {
                    None => None,
                    Some(v @ (VAlign::Top | VAlign::Middle | VAlign::Bottom)) => Some(v),
                    Some(_) => {
                        self.err(
                            &ap,
                            "the text of a box stands at the \"top\", in the \"middle\" or at the \"bottom\"",
                            None,
                        );
                        return None;
                    }
                };
                (h, v)
            }
            None => (None, None),
        };
        let alt = self.alt(t.alt.as_ref(), &format!("{path}/alt"));
        Some(PlanTextBox {
            at,
            width: t.width.round() as u32,
            height: t.height.round() as u32,
            text,
            font,
            size: t.size,
            bold: t.bold,
            italic: t.italic,
            underline: t.underline,
            color: t.color,
            fill: t.fill,
            line: t.line,
            line_width: t.line_width,
            align,
            valign,
            alt,
        })
    }

    fn shape(&mut self, s: &Shape, path: &str) -> Option<PlanShape> {
        let word = s.shape.trim();
        let plain = word.to_ascii_lowercase().replace('-', "_");
        let known = SHAPES.iter().find(|(w, _)| *w == plain).map(|(_, p)| *p);
        let Some(preset) = known.or_else(|| PRESETS.iter().find(|p| **p == word).copied()) else {
            let words: Vec<&str> = SHAPES
                .iter()
                .map(|(w, _)| *w)
                .chain(PRESETS.iter().copied())
                .collect();
            let hint = suggest(word, &words).or_else(|| {
                let own: Vec<&str> = SHAPES.iter().map(|(w, _)| *w).collect();
                Some(format!("one of {}", own.join(", ")))
            });
            self.err(
                &format!("{path}/shape"),
                format!("\"{word}\" is not a shape"),
                hint,
            );
            return None;
        };
        let is_line = preset == "line";
        if is_line && (!s.text.is_empty() || s.fill.is_some()) {
            self.err(
                path,
                "a line has no text and no fill",
                Some("put the text into a text box beside it".into()),
            );
            return None;
        }
        let text_look = [
            ("color", s.color.is_some()),
            ("font", s.font.is_some()),
            ("size", s.size.is_some()),
            ("bold", s.bold),
            ("italic", s.italic),
            ("underline", s.underline),
            ("align", s.align.is_some()),
        ];
        if let Some((word, _)) = text_look.iter().find(|(_, given)| is_line && *given) {
            self.err(
                &format!("{path}/{word}"),
                format!("a line has no text, so it has no \"{word}\""),
                Some("the colour of a line is \"line\", its width \"line_width\"".into()),
            );
            return None;
        }
        if is_line && s.line == Some(Paint::None) {
            self.err(
                &format!("{path}/line"),
                "a line without a colour cannot be seen",
                None,
            );
            return None;
        }
        if !is_line && (s.to.is_some() || s.start != LineEnd::None || s.end != LineEnd::None) {
            self.err(
                path,
                "only a line has \"to\", \"start\" and \"end\"",
                Some("for a broad arrow use a shape such as \"arrow_right\"".into()),
            );
            return None;
        }
        if s.to.is_some() && (s.width.is_some() || s.height.is_some()) {
            self.err(
                path,
                "a line ends at \"to\", or it has \"width\" and \"height\", not both",
                None,
            );
            return None;
        }
        let turn = match s.rotate {
            None => 0,
            Some(_) if is_line => {
                self.err(
                    &format!("{path}/rotate"),
                    "a line is not turned",
                    Some("say where it ends, with \"to\" or \"width\" and \"height\"".into()),
                );
                return None;
            }
            Some(d) if (-360.0..=360.0).contains(&d) => (d * f64::from(DEGREE))
                .round()
                .rem_euclid(360.0 * f64::from(DEGREE))
                as u32,
            Some(_) => {
                self.err(
                    &format!("{path}/rotate"),
                    "a shape is turned by -360 to 360 degrees",
                    None,
                );
                return None;
            }
        };
        let dash = match &s.dash {
            None => Dash::Solid,
            Some(d) => match d.trim().to_ascii_lowercase().replace('_', "-").as_str() {
                "solid" => Dash::Solid,
                "dotted" => Dash::Dotted,
                "dashed" => Dash::Dashed,
                "dash-dotted" => Dash::DashDotted,
                "long-dashed" => Dash::LongDashed,
                other => {
                    let hint = suggest(
                        other,
                        &["solid", "dotted", "dashed", "dash-dotted", "long-dashed"],
                    );
                    self.err(
                        &format!("{path}/dash"),
                        format!("\"{d}\" is not a way to break a line"),
                        hint,
                    );
                    return None;
                }
            },
        };
        let (width, height) = (
            s.width.unwrap_or(240.0),
            s.height.unwrap_or(if is_line { 0.0 } else { 96.0 }),
        );
        if is_line {
            let good = |x: f64| (0.0..=MAX_SIDE).contains(&x);
            if !good(width) || !good(height) || width + height < 1.0 {
                self.err(
                    path,
                    format!(
                        "a line runs up to {MAX_SIDE} pixels across and down, and at least one"
                    ),
                    None,
                );
                return None;
            }
        }
        // Without a fill a shape has a thin line, so that one can see it.
        let seen = s.fill.is_some_and(|f| f != Paint::None);
        let line = s.line.or(Some(
            if seen && s.line_width.is_none() && s.dash.is_none() {
                Paint::None
            } else {
                Paint::Color(Color::Theme(ThemeColor::Text, 0))
            },
        ));
        let mut body = self.text_box(
            &TextBox {
                text: s.text.clone(),
                at: s.at.clone(),
                width: if is_line { width.max(8.0) } else { width },
                height: if is_line { height.max(8.0) } else { height },
                font: s.font.clone(),
                size: s.size,
                bold: s.bold,
                italic: s.italic,
                underline: s.underline,
                color: s.color,
                fill: s.fill.or(Some(Paint::None)),
                line,
                line_width: s.line_width,
                align: s.align,
                alt: s.alt.clone(),
            },
            path,
        )?;
        if is_line {
            (body.width, body.height) = (width.round() as u32, height.round() as u32);
        }
        body.align = body.align.or(Some(HAlign::Center));
        body.valign = body.valign.or(Some(VAlign::Middle));
        let (mut to, mut flip_h, mut flip_v) = (None, false, false);
        if s.to.is_some() {
            let end = self.origin(s.to.as_deref(), &format!("{path}/to"))?;
            let from = body.at;
            if end == from {
                self.err(
                    &format!("{path}/to"),
                    "the line ends in the cell it starts in",
                    None,
                );
                return None;
            }
            (flip_h, flip_v) = (end.col < from.col, end.row < from.row);
            body.at = CellRef::new(from.row.min(end.row), from.col.min(end.col));
            to = Some(CellRef::new(from.row.max(end.row), from.col.max(end.col)));
        }
        Some(PlanShape {
            preset,
            pill: plain == "pill",
            body,
            to,
            flip_h,
            flip_v,
            turn,
            dash,
            start: s.start,
            end: s.end,
        })
    }

    pub(super) fn sheet_drawings(&mut self, si: usize) {
        let wb = self.wb;
        let sheet = &wb.sheets[si];
        for (i, im) in sheet.images.iter().enumerate() {
            let path = format!("/sheets/{si}/images/{i}");
            if !self.count_drawing(&path) {
                return;
            }
            if let Some(p) = self.image(si, im, &path) {
                self.sheets[si].images.push(p);
            }
        }
        for (i, t) in sheet.text_boxes.iter().enumerate() {
            let path = format!("/sheets/{si}/text_boxes/{i}");
            if !self.count_drawing(&path) {
                return;
            }
            if let Some(p) = self.text_box(t, &path) {
                self.sheets[si].text_boxes.push(p);
            }
        }
        for (i, s) in sheet.shapes.iter().enumerate() {
            let path = format!("/sheets/{si}/shapes/{i}");
            if !self.count_drawing(&path) {
                return;
            }
            if let Some(p) = self.shape(s, &path) {
                self.sheets[si].shapes.push(p);
            }
        }
    }

    pub(super) fn count_drawing(&mut self, path: &str) -> bool {
        self.drawings += 1;
        if self.drawings > self.limits.drawings {
            self.err(
                path,
                format!(
                    "a workbook has up to {} pictures, text boxes, shapes, slicers and timelines",
                    self.limits.drawings
                ),
                None,
            );
            return false;
        }
        true
    }
}
