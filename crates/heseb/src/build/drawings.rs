//! Pictures and text boxes: what floats above the cells.

use super::*;
use crate::files::{self, FileBytes, ImageFormat};
use crate::model::{Image, Paint, TextBox};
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
const MAX_SIDE: f64 = 10_000.0;

impl Builder<'_> {
    fn alt(&mut self, alt: Option<&String>, path: &str) -> Option<String> {
        let alt = alt?;
        if utf16_len(alt) > 2000 {
            self.err(path, "a description has up to 2000 characters", None);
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

    fn text_box(&mut self, t: &TextBox, path: &str) -> Option<PlanTextBox> {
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
    }

    fn count_drawing(&mut self, path: &str) -> bool {
        self.drawings += 1;
        if self.drawings > self.limits.drawings {
            self.err(
                path,
                format!(
                    "a workbook has up to {} pictures and text boxes",
                    self.limits.drawings
                ),
                None,
            );
            return false;
        }
        true
    }
}
