//! Pictures and the files a caller hands over.
//!
//! Heseb never opens a file and never goes to the network. A picture is
//! either one of the files the caller passed in by name, or it is written
//! into the workbook description as a `data:` address.

use std::collections::BTreeMap;
use std::sync::Arc;

/// The bytes of a file, shared.
pub type FileBytes = Arc<Vec<u8>>;

/// The largest single file, in bytes.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
/// The most files.
pub const MAX_FILES: usize = 4096;
/// The most bytes of all files together.
pub const MAX_TOTAL_BYTES: usize = 512 * 1024 * 1024;
/// The most pixels along one side of a picture.
pub const MAX_PICTURE_SIDE: u32 = 65_535;

/// The files a workbook may refer to by name.
#[derive(Debug, Clone, Default)]
pub struct Files {
    map: BTreeMap<String, FileBytes>,
    bytes: usize,
}

impl Files {
    /// No files.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file under a name. Returns `false`, and adds nothing, if the
    /// file or the whole set would be too large, or the name is empty.
    pub fn insert(&mut self, name: impl Into<String>, data: Vec<u8>) -> bool {
        let name = name.into();
        let old = self.map.get(&name).map_or(0, |d| d.len());
        if name.is_empty()
            || name.len() > 1024
            || data.len() > MAX_FILE_BYTES
            || self.bytes - old + data.len() > MAX_TOTAL_BYTES
            || (self.map.len() >= MAX_FILES && !self.map.contains_key(&name))
        {
            return false;
        }
        self.bytes = self.bytes - old + data.len();
        self.map.insert(name, Arc::new(data));
        true
    }

    /// The file of a name.
    pub fn get(&self, name: &str) -> Option<&FileBytes> {
        self.map.get(name)
    }

    /// The names, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.map.keys().map(String::as_str)
    }

    /// Whether there are no files.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// The kind of a picture file, told from its first bytes, never from its
/// name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// GIF.
    Gif,
    /// BMP.
    Bmp,
}

/// What the first bytes of a picture say about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    /// The kind.
    pub format: ImageFormat,
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// Pixels per inch across, as the file says, or 96.
    pub dpi_x: f64,
    /// Pixels per inch down, as the file says, or 96.
    pub dpi_y: f64,
}

fn be16(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(2)?)?;
    Some(u32::from(u16::from_be_bytes([b[0], b[1]])))
}

fn le16(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(2)?)?;
    Some(u32::from(u16::from_le_bytes([b[0], b[1]])))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn le32i(d: &[u8], at: usize) -> Option<i32> {
    let b = d.get(at..at.checked_add(4)?)?;
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Reads kind and size of a picture from its bytes. Whatever is not
/// clearly a PNG, JPEG, GIF or BMP of a sensible size is turned down.
pub fn probe(d: &[u8]) -> Result<Probe, &'static str> {
    const TRUNCATED: &str = "the picture file is cut short or damaged";
    // The writer behind Heseb needs this much to tell the kind.
    if d.len() < 26 {
        return Err("this is not a PNG, JPEG, GIF or BMP picture");
    }
    let (format, width, height, dpi_x, dpi_y) = if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        // The chunks are walked to the end, as the writer behind Heseb
        // does, so that both read the same size from the same file.
        if d.get(12..16) != Some(b"IHDR") {
            return Err(TRUNCATED);
        }
        let mut size = None;
        let mut dpi = (96.0, 96.0);
        let mut at = 8usize;
        while at < d.len() {
            let len = be32(d, at).ok_or(TRUNCATED)? as usize;
            let kind = d
                .get(at.saturating_add(4)..at.saturating_add(8))
                .ok_or(TRUNCATED)?;
            if kind == b"IHDR" {
                if size.is_some() {
                    return Err("the picture file states its size twice");
                }
                let w = be32(d, at + 8).ok_or(TRUNCATED)?;
                let h = be32(d, at + 12).ok_or(TRUNCATED)?;
                size = Some((w, h));
            } else if kind == b"pHYs" {
                let x = be32(d, at + 8).ok_or(TRUNCATED)?;
                let y = be32(d, at + 12).ok_or(TRUNCATED)?;
                let unit = *d.get(at + 16).ok_or(TRUNCATED)?;
                if unit == 1 && x > 0 && y > 0 {
                    dpi = (f64::from(x) * 0.0254, f64::from(y) * 0.0254);
                }
            } else if kind == b"IEND" {
                break;
            }
            at = at.saturating_add(len).saturating_add(12);
        }
        let (w, h) = size.ok_or(TRUNCATED)?;
        (ImageFormat::Png, w, h, dpi.0, dpi.1)
    } else if d.starts_with(&[0xff, 0xd8]) {
        // The segments are walked up to the start of the scan. The writer
        // does the same once the picture holds only what it needs.
        let mut at = 2usize;
        let mut size = None;
        let mut dpi: (f64, f64) = (96.0, 96.0);
        let mut scan = false;
        let mut noted = false;
        while at < d.len() {
            let marker = be16(d, at).ok_or(TRUNCATED)?;
            if marker == 0xffff {
                at += 1;
                continue;
            }
            if matches!(marker, 0xff01 | 0xffd0..=0xffd8) {
                at += 2;
                continue;
            }
            let len = be16(d, at.saturating_add(2)).ok_or(TRUNCATED)? as usize;
            if marker & 0xff00 != 0xff00 || len < 2 {
                return Err(TRUNCATED);
            }
            if marker & 0xfff0 == 0xffc0 && !matches!(marker, 0xffc4 | 0xffc8 | 0xffcc) {
                if size.is_some() {
                    return Err("the picture file states its size twice");
                }
                let h = be16(d, at + 5).ok_or(TRUNCATED)?;
                let w = be16(d, at + 7).ok_or(TRUNCATED)?;
                size = Some((w, h));
            }
            let jfif = marker == 0xffe0 && d.get(at + 4..at + 9) == Some(b"JFIF\0") && len >= 14;
            // The first such part counts.
            if jfif && !std::mem::replace(&mut noted, true) {
                let unit = *d.get(at + 11).ok_or(TRUNCATED)?;
                let x = f64::from(be16(d, at + 12).ok_or(TRUNCATED)?);
                let y = f64::from(be16(d, at + 14).ok_or(TRUNCATED)?);
                match unit {
                    1 => dpi = (x, y),
                    2 => dpi = (x * 2.54, y * 2.54),
                    _ => {}
                }
                // A density of nothing or of one means none was noted.
                if dpi.0 == 0.0 || dpi.0 == 1.0 {
                    dpi.0 = 96.0;
                }
                if dpi.1 == 0.0 || dpi.1 == 1.0 {
                    dpi.1 = 96.0;
                }
            }
            if marker == 0xffda {
                scan = true;
                break;
            }
            at = at.saturating_add(len).saturating_add(2);
        }
        let (w, h) = size.ok_or(TRUNCATED)?;
        if !scan {
            return Err(TRUNCATED);
        }
        (ImageFormat::Jpeg, w, h, dpi.0, dpi.1)
    } else if d.starts_with(b"GIF87a") || d.starts_with(b"GIF89a") {
        let w = le16(d, 6).ok_or(TRUNCATED)?;
        let h = le16(d, 8).ok_or(TRUNCATED)?;
        (ImageFormat::Gif, w, h, 96.0, 96.0)
    } else if d.starts_with(b"BM") {
        let w = le32i(d, 18).ok_or(TRUNCATED)?;
        let h = le32i(d, 22).ok_or(TRUNCATED)?;
        let w = u32::try_from(w).map_err(|_| TRUNCATED)?;
        let h = h.checked_abs().ok_or(TRUNCATED)? as u32;
        (ImageFormat::Bmp, w, h, 96.0, 96.0)
    } else {
        return Err("this is not a PNG, JPEG, GIF or BMP picture");
    };
    if width == 0 || height == 0 {
        return Err("the picture has no width or no height");
    }
    if width > MAX_PICTURE_SIDE || height > MAX_PICTURE_SIDE {
        return Err("the picture is larger than 65535 pixels along a side");
    }
    if !(1.0..=100_000.0).contains(&dpi_x) || !(1.0..=100_000.0).contains(&dpi_y) {
        return Err("the picture states a density that makes no sense");
    }
    Ok(Probe {
        format,
        width,
        height,
        dpi_x,
        dpi_y,
    })
}

/// Decodes base64, in the usual or the web-safe alphabet, with or without
/// padding. White space is skipped.
pub fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0;
    let mut ended = false;
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => {
                ended = true;
                continue;
            }
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        if ended {
            return None;
        }
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Left-over bits must be padding zeros; six alone are half a byte lost.
    if acc != 0 || bits == 6 {
        return None;
    }
    Some(out)
}

/// The bytes of a `data:` address with base64 content.
pub fn data_address(src: &str) -> Option<Result<Vec<u8>, &'static str>> {
    let rest = src.strip_prefix("data:")?;
    let Some((head, body)) = rest.split_once(',') else {
        return Some(Err("a data: address has a comma before its content"));
    };
    if !head.ends_with(";base64") {
        return Some(Err("the content of a data: address has to be base64"));
    }
    Some(base64(body).ok_or("the content of the data: address is not base64"))
}

/// A PNG of one pixel, for tests.
#[cfg(test)]
pub(crate) const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_decoded() {
        assert_eq!(base64("SGVzZWI=").as_deref(), Some(&b"Heseb"[..]));
        assert_eq!(base64("SGVzZWI").as_deref(), Some(&b"Heseb"[..]));
        assert_eq!(base64("SGVz\nZWI=").as_deref(), Some(&b"Heseb"[..]));
        assert_eq!(base64("").as_deref(), Some(&b""[..]));
        assert!(base64("SGVz*WI=").is_none());
        assert!(base64("SA==SA==").is_none());
        assert!(base64("S").is_none());
    }

    #[test]
    fn pictures_are_probed() {
        let png = base64(PNG).expect("base64");
        let p = probe(&png).expect("png");
        assert_eq!((p.format, p.width, p.height), (ImageFormat::Png, 1, 1));

        let mut gif = b"GIF89a".to_vec();
        gif.extend([0x20, 0x03, 0x58, 0x02]);
        gif.resize(30, 0);
        let p = probe(&gif).expect("gif");
        assert_eq!((p.format, p.width, p.height), (ImageFormat::Gif, 800, 600));

        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
        jpeg.extend(b"JFIF\0");
        jpeg.extend([1, 1, 1, 0x01, 0x2c, 0x01, 0x2c, 0, 0]);
        jpeg.extend([0xff, 0xc0, 0x00, 0x11, 8, 0x01, 0xe0, 0x02, 0x80, 3]);
        jpeg.resize(39, 0);
        jpeg.extend([0xff, 0xda, 0x00, 0x02]);
        let p = probe(&jpeg).expect("jpeg");
        assert_eq!((p.format, p.width, p.height), (ImageFormat::Jpeg, 640, 480));
        assert!((p.dpi_x - 300.0).abs() < 1e-9);

        let mut bmp = b"BM".to_vec();
        bmp.resize(18, 0);
        bmp.extend(10i32.to_le_bytes());
        bmp.extend((-20i32).to_le_bytes());
        bmp.resize(30, 0);
        let p = probe(&bmp).expect("bmp");
        assert_eq!((p.format, p.width, p.height), (ImageFormat::Bmp, 10, 20));
    }

    #[test]
    fn bad_pictures_are_turned_down() {
        assert!(probe(b"").is_err());
        assert!(probe(&[0u8; 64]).is_err());
        assert!(probe(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>").is_err());
        let png = base64(PNG).expect("base64");
        for cut in 0..png.len().min(26) {
            assert!(probe(&png[..cut]).is_err());
        }
        let mut zero = png.clone();
        zero[16..20].copy_from_slice(&[0, 0, 0, 0]);
        assert!(probe(&zero).is_err());
        let mut huge = png;
        huge[16..20].copy_from_slice(&[0x7f, 0xff, 0xff, 0xff]);
        assert!(probe(&huge).is_err());
        // Every prefix and every single flipped byte is answered, not
        // crashed on.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
        jpeg.extend(b"JFIF\0");
        jpeg.extend([1, 1, 1, 0x01, 0x2c, 0x01, 0x2c, 0, 0]);
        jpeg.extend([0xff, 0xc0, 0x00, 0x11, 8, 0x01, 0xe0, 0x02, 0x80, 3]);
        jpeg.resize(39, 0);
        jpeg.extend([0xff, 0xda, 0x00, 0x02]);
        assert!(probe(&jpeg[..39]).is_err(), "no scan, no picture");
        for i in 0..jpeg.len() {
            let _ = probe(&jpeg[..i]);
            let mut m = jpeg.clone();
            m[i] ^= 0xff;
            m.resize(64, 0xff);
            let _ = probe(&m);
        }
    }

    #[test]
    fn file_sets_have_bounds() {
        let mut f = Files::new();
        assert!(!f.insert("", vec![1]));
        assert!(f.insert("a.png", vec![1, 2, 3]));
        assert!(f.insert("a.png", vec![4]));
        assert_eq!(f.get("a.png").map(|d| d.len()), Some(1));
        assert_eq!(f.names().collect::<Vec<_>>(), ["a.png"]);
    }
}
