//! Shades of the colours of the theme beyond the steps of Excel's palette.
//!
//! The writer knows only the steps. A shade is written as a colour that
//! occurs nowhere else in the workbook, and in the finished parts the shade
//! takes its place.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use crate::color::ThemeColor;
use crate::package::Package;

/// The first colour that stands for a shade.
const FIRST: u32 = 0x5A_3C_17;

#[derive(Default)]
struct Stand {
    /// The colours written as they are.
    plain: BTreeSet<u32>,
    /// What stands for a shade.
    shades: Vec<(u32, ThemeColor, i32)>,
    /// The same the other way round.
    by: HashMap<(ThemeColor, i32), u32>,
    /// The colours that cannot stand for one.
    taken: BTreeSet<u32>,
}

thread_local! {
    static STAND: RefCell<Stand> = RefCell::default();
}

/// What stands for the shades of a workbook.
pub(super) struct Shades(Vec<(u32, ThemeColor, i32)>);

/// Writes with `f`; a second time if a colour that stood for a shade turns
/// out to be one of the workbook.
pub(super) fn with<T>(f: impl Fn() -> T) -> (T, Shades) {
    let mut taken = BTreeSet::new();
    loop {
        STAND.with_borrow_mut(|s| {
            *s = Stand {
                taken: std::mem::take(&mut taken),
                ..Stand::default()
            };
        });
        let out = f();
        let s = STAND.take();
        if !s.shades.iter().any(|(n, ..)| s.plain.contains(n)) {
            return (out, Shades(s.shades));
        }
        taken = s.plain;
        taken.extend(s.taken);
    }
}

/// Notes a colour that is written as it is.
pub(super) fn plain(rgb: u32) -> u32 {
    STAND.with_borrow_mut(|s| s.plain.insert(rgb));
    rgb
}

/// The colour that stands for a shade.
pub(super) fn shade(theme: ThemeColor, share: i32) -> u32 {
    STAND.with_borrow_mut(|s| {
        if let Some(n) = s.by.get(&(theme, share)) {
            return *n;
        }
        let mut n = s.shades.last().map_or(FIRST, |(n, ..)| n + 1);
        while s.taken.contains(&n) {
            n += 1;
        }
        s.shades.push((n, theme, share));
        s.by.insert((theme, share), n);
        n
    })
}

/// A shade as a part of a drawing writes it: what is in the colour.
pub(super) fn in_drawing(share: i32) -> String {
    let rest = 100_000 - share.abs();
    match share {
        1.. => format!("<a:lumMod val=\"{rest}\"/><a:lumOff val=\"{share}\"/>"),
        _ => format!("<a:lumMod val=\"{rest}\"/>"),
    }
}

/// The name of a colour of the theme in a drawing.
pub(super) fn name(theme: ThemeColor) -> String {
    match theme {
        ThemeColor::Background => "bg1".into(),
        ThemeColor::Text => "tx1".into(),
        ThemeColor::Background2 => "bg2".into(),
        ThemeColor::Text2 => "tx2".into(),
        ThemeColor::Accent(n) => format!("accent{n}"),
    }
}

impl Shades {
    pub(super) const fn any(&self) -> bool {
        !self.0.is_empty()
    }

    fn find(&self, hex: &str) -> Option<(ThemeColor, i32)> {
        let n = u32::from_str_radix(hex, 16).ok()?;
        let i = self.0.binary_search_by_key(&n, |(n, ..)| *n).ok()?;
        Some((self.0[i].1, self.0[i].2))
    }

    /// Puts the shades into the parts as the writer left them.
    pub(super) fn put(&self, pkg: &mut Package<'_>) -> Result<(), String> {
        let parts: Vec<String> = pkg
            .names()
            .filter(|n| n.ends_with(".xml") && n.starts_with("xl/") && !n.contains("/theme/"))
            .map(str::to_owned)
            .collect();
        for part in parts {
            if let Some(xml) = self.shaded(&pkg.read_text(&part)?) {
                pkg.write(&part, xml.into_bytes());
            }
        }
        Ok(())
    }

    fn shaded(&self, xml: &str) -> Option<String> {
        const CELL: &str = " rgb=\"FF";
        const DRAWN: &str = "<a:srgbClr val=\"";
        const END: &str = "</a:srgbClr>";
        let mut out = String::new();
        let mut done = 0;
        let mut at = 0;
        while let Some(i) = xml[at..].find('<') {
            let start = at + i;
            let end = start + xml[start..].find('>')? + 1;
            let tag = &xml[start..end];
            at = end;
            if let Some(hex) = tag.strip_prefix(DRAWN).and_then(|t| t.get(..6)) {
                if let Some((theme, share)) = self.find(hex) {
                    let (name, shade) = (name(theme), in_drawing(share));
                    out.push_str(&xml[done..start]);
                    out.push_str(&format!("<a:schemeClr val=\"{name}\">{shade}"));
                    if !tag.ends_with("/>") {
                        let close = end + xml[end..].find(END)?;
                        out.push_str(&xml[end..close]);
                        at = close + END.len();
                    }
                    out.push_str("</a:schemeClr>");
                    done = at;
                }
            } else if let Some(i) = tag.find(CELL) {
                let hex = tag.get(i + CELL.len()..i + CELL.len() + 6);
                if let Some((theme, share)) = hex.and_then(|h| self.find(h)) {
                    out.push_str(&xml[done..start + i]);
                    let tint = f64::from(share) / 100_000.0;
                    out.push_str(&format!(" theme=\"{}\" tint=\"{tint}\"", theme.column()));
                    // After the six digits stands the closing quote.
                    done = start + i + CELL.len() + 7;
                }
            }
        }
        if done == 0 {
            return None;
        }
        out.push_str(&xml[done..]);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shades_take_the_place_of_what_stood_for_them() {
        let accent = ThemeColor::Accent(2);
        let ((a, b), shades) = with(|| {
            let a = shade(accent, 30_000);
            assert_eq!(shade(accent, 30_000), a);
            // A colour of the workbook is the one that stood for the shade.
            plain(FIRST);
            (a, shade(ThemeColor::Text2, -10_000))
        });
        assert_eq!((a, b), (FIRST + 1, FIRST + 2));
        let xml = format!(
            "<x><t> rgb=\"FF{a:06X}\"</t><c rgb=\"FF{a:06X}\"/><c rgb=\"FF{FIRST:06X}\"/><a:srgbClr val=\"{b:06X}\"><a:alpha val=\"5\"/></a:srgbClr><a:srgbClr val=\"{a:06X}\"/></x>"
        );
        assert_eq!(
            shades.shaded(&xml).unwrap_or_default(),
            format!(
                "<x><t> rgb=\"FF{a:06X}\"</t><c theme=\"5\" tint=\"0.3\"/><c rgb=\"FF{FIRST:06X}\"/><a:schemeClr val=\"tx2\"><a:lumMod val=\"90000\"/><a:alpha val=\"5\"/></a:schemeClr><a:schemeClr val=\"accent2\"><a:lumMod val=\"70000\"/><a:lumOff val=\"30000\"/></a:schemeClr></x>"
            )
        );
        assert!(shades.shaded("<x/>").is_none());
    }
}
