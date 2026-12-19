//! Takes out of a picture what is not needed to show it.
//!
//! A photo tells where and when it was taken and with what, it may hold a
//! small copy of what was cut away later, and anything can follow behind its
//! end. Only parts known to be about pixels, colours and their place are
//! kept; everything else is left out, also what Heseb does not know. The
//! pixels themselves are not touched.

use crate::files::ImageFormat;

/// The picture without what does not belong to its pixels. One that breaks
/// off keeps what is there of them; with none at all it is no picture.
pub fn bare(data: &[u8], format: ImageFormat) -> Option<Vec<u8>> {
    match format {
        ImageFormat::Png => png(data),
        ImageFormat::Jpeg => jpeg(data),
        ImageFormat::Gif => gif(data),
        ImageFormat::Bmp => bmp(data),
    }
}

/// A profile of colours without what tells about the screen or the camera it
/// was made for: only the parts that say what the colours look like, its
/// name and its licence. `None` if it is not sound.
fn profile(d: &[u8]) -> Option<Vec<u8>> {
    const KEEP: &[&[u8; 4]] = &[
        b"desc", b"cprt", b"wtpt", b"bkpt", b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC",
        b"kTRC", b"chad", b"cicp", b"A2B0", b"A2B1", b"A2B2", b"B2A0", b"B2A1", b"B2A2", b"gamt",
    ];
    let four = |at: usize| -> Option<usize> {
        let b = d.get(at..at.checked_add(4)?)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    if d.get(36..40)? != b"acsp" {
        return None;
    }
    let count = four(128)?;
    if count > 256 {
        return None;
    }
    let mut tags = Vec::new();
    for i in 0..count {
        let at = 132 + i * 12;
        let name = d.get(at..at + 4)?;
        let (from, len) = (four(at + 4)?, four(at + 8)?);
        let part = d.get(from..from.checked_add(len)?)?;
        if KEEP.iter().any(|k| *k == name) && tags.iter().all(|t: &(&[u8], _, _)| t.0 != name) {
            tags.push((name, from, part));
        }
    }
    let mut out = d.get(..128)?.to_vec();
    // When and by what it was made, and for which device.
    out[24..36].copy_from_slice(&[0x07, 0xd0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    out[48..56].fill(0);
    out[80..100].fill(0);
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    let mut data: Vec<u8> = Vec::new();
    let start = 132 + tags.len() * 12;
    let mut at: Vec<(usize, usize, usize)> = Vec::new();
    for (name, from, part) in tags {
        // Several parts may share their bytes.
        let there = at.iter().find(|a| a.0 == from && a.1 == part.len());
        let place = match there {
            Some(a) => a.2,
            None => {
                // Parts that lie over each other could make much of little.
                if data.len() + part.len() > d.len() {
                    return None;
                }
                let place = start + data.len();
                data.extend_from_slice(part);
                data.resize(data.len().next_multiple_of(4), 0);
                at.push((from, part.len(), place));
                place
            }
        };
        out.extend_from_slice(name);
        out.extend_from_slice(&(place as u32).to_be_bytes());
        out.extend_from_slice(&(part.len() as u32).to_be_bytes());
    }
    out.extend(data);
    let size = out.len() as u32;
    out[..4].copy_from_slice(&size.to_be_bytes());
    Some(out)
}

/// A chunk of a PNG with its length and its check.
fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = flate2::Crc::new();
    crc.update(&out[4..]);
    out.extend_from_slice(&crc.sum().to_be_bytes());
    out
}

/// The profile in a PNG: a name, a zero, another for the way it is packed,
/// and then the packed profile.
fn png_profile(data: &[u8]) -> Option<Vec<u8>> {
    use std::io::{Read, Write};
    let end = data.iter().take(80).position(|b| *b == 0)?;
    let packed = data.get(end + 2..)?;
    let mut plain = Vec::new();
    let mut read = flate2::read::ZlibDecoder::new(packed).take(MAX_PROFILE as u64 + 1);
    read.read_to_end(&mut plain).ok()?;
    if plain.len() > MAX_PROFILE {
        return None;
    }
    let mut out = flate2::write::ZlibEncoder::new(b"icc\0\0".to_vec(), flate2::Compression::best());
    out.write_all(&profile(&plain)?).ok()?;
    out.finish().ok()
}

/// The largest profile of colours that is read.
const MAX_PROFILE: usize = 8 << 20;

fn png(d: &[u8]) -> Option<Vec<u8>> {
    const KEEP: &[&[u8; 4]] = &[
        b"IHDR", b"PLTE", b"IDAT", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"sBIT", b"bKGD", b"pHYs",
        b"cICP", b"acTL", b"fcTL", b"fdAT",
    ];
    const END: &[u8] = &[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82];
    let mut out = d.get(..8)?.to_vec();
    let mut pixels = false;
    let mut profiles = 0;
    let mut at = 8usize;
    while let Some(head) = d.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..8];
        let Some(end) = at.checked_add(len).and_then(|e| e.checked_add(12)) else {
            break;
        };
        let Some(whole) = d.get(at..end) else {
            // The file breaks off here, and with it the picture.
            let data = d.get(at + 8..).unwrap_or_default();
            let data = &data[..data.len().min(len)];
            if matches!(kind, b"IDAT" | b"fdAT") && data.len() > 4 {
                pixels |= kind == b"IDAT";
                out.extend(chunk(kind, data));
            }
            break;
        };
        pixels |= kind == b"IDAT";
        if kind == b"iCCP" {
            // There is one, and reading it takes time.
            profiles += 1;
            if profiles == 1 {
                let new = png_profile(&whole[8..8 + len]);
                out.extend(new.map(|p| chunk(b"iCCP", &p)).unwrap_or_default());
            }
            at = end;
            continue;
        }
        if kind == b"IEND" {
            break;
        }
        // What is no density or background of the known length is none.
        let sound = match kind {
            b"IHDR" => len == 13,
            b"pHYs" => len == 9,
            b"gAMA" => len == 4,
            b"sRGB" => len == 1,
            b"cHRM" => len == 32,
            b"sBIT" | b"cICP" => len <= 4,
            b"bKGD" => len <= 6,
            b"tRNS" => len <= 256,
            b"PLTE" => len <= 768,
            b"acTL" => len == 8,
            b"fcTL" => len == 26,
            _ => true,
        };
        if sound && KEEP.iter().any(|k| *k == kind) {
            out.extend_from_slice(whole);
        }
        at = end;
    }
    out.extend_from_slice(END);
    pixels.then_some(out)
}

/// The next part of a JPEG from `at` on: its marker, its content, and where
/// it begins and ends. Bytes of 0xff may fill up the space before it.
fn segment(d: &[u8], mut at: usize) -> Option<(u8, &[u8], usize, usize)> {
    loop {
        match *d.get(at..at + 2)? {
            [0xff, 0xff] => at += 1,
            // These stand alone and say nothing here.
            [0xff, 0x01 | 0xd0..=0xd8] => at += 2,
            [0xff, marker] if marker != 0xd9 => {
                let b = d.get(at + 2..at + 4)?;
                let end = at + 2 + usize::from(u16::from_be_bytes([b[0], b[1]]));
                return Some((marker, d.get(at + 4..end)?, at, end));
            }
            _ => return None,
        }
    }
}

/// The parts of a JPEG before its pixels.
fn head(d: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 2usize;
    std::iter::from_fn(move || {
        let (marker, body, _, end) = segment(d, at)?;
        at = end;
        (marker != 0xda).then_some((marker, body))
    })
}

const ICC: &[u8] = b"ICC_PROFILE\0";

/// The profile of a JPEG, which may be spread over several parts, each with
/// its number and how many there are.
fn jpeg_profile(d: &[u8]) -> Option<Vec<u8>> {
    let mut parts: Vec<(u8, u8, &[u8])> = head(d)
        .filter(|(marker, _)| *marker == 0xe2)
        .filter_map(|(_, body)| match body.strip_prefix(ICC)? {
            [n, of, rest @ ..] => Some((*n, *of, rest)),
            _ => None,
        })
        .collect();
    parts.sort_by_key(|p| p.0);
    let sound = |(i, p): (usize, &(u8, u8, &[u8]))| {
        usize::from(p.0) == i + 1 && usize::from(p.1) == parts.len()
    };
    // One that stands alone is whole, whatever its number.
    if parts.is_empty() || parts.len() > 1 && !parts.iter().enumerate().all(sound) {
        return None;
    }
    let whole: Vec<u8> = parts.iter().flat_map(|p| p.2).copied().collect();
    let new = profile(&whole).filter(|p| p.len() <= MAX_PROFILE)?;
    let pieces = new.chunks(65_000);
    let of = pieces.len() as u8;
    let mut out = Vec::new();
    for (i, piece) in pieces.enumerate() {
        out.extend_from_slice(&[0xff, 0xe2]);
        out.extend_from_slice(&((piece.len() + ICC.len() + 4) as u16).to_be_bytes());
        out.extend_from_slice(ICC);
        out.extend_from_slice(&[i as u8 + 1, of]);
        out.extend_from_slice(piece);
    }
    Some(out)
}

fn jpeg(d: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xff, 0xd8];
    // Programs look for this part first.
    let jfif = head(d).find(|(m, b)| *m == 0xe0 && b.starts_with(b"JFIF\0") && b.len() >= 12);
    if let Some((_, body)) = jfif {
        // Without the small copy of the picture that may follow.
        out.extend_from_slice(&[0xff, 0xe0, 0, 16]);
        out.extend_from_slice(&body[..12]);
        out.extend_from_slice(&[0, 0]);
    }
    // How a photo is to be turned stands in the part that tells the most
    // about it, and is the one thing kept of it.
    if let Some(turn) = orientation(d).filter(|o| (2..=8).contains(o)) {
        out.extend_from_slice(&[0xff, 0xe1, 0, 34]);
        out.extend_from_slice(b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
        out.extend_from_slice(&[turn, 0, 0, 0, 0, 0, 0]);
    }
    out.extend(jpeg_profile(d).unwrap_or_default());
    let mut at = 2usize;
    let mut pixels = false;
    while let Some((marker, body, start, end)) = segment(d, at) {
        match marker {
            // How the colours are stored.
            0xee if body.starts_with(b"Adobe") && body.len() >= 12 => {
                out.extend_from_slice(&[0xff, 0xee, 0, 14]);
                out.extend_from_slice(&body[..12]);
            }
            0xdc | 0xdd if body.len() != 2 => {}
            // Other parts of programs, comments, and what nobody defined.
            0xe0..=0xff | 0x00..=0xbf | 0xc8 | 0xd0..=0xd9 | 0xde | 0xdf => {}
            _ => out.extend_from_slice(&d[start..end]),
        }
        at = end;
        if marker == 0xda {
            // The pixels, up to the next part.
            let rest = d.get(at..)?;
            let next = (0..rest.len().saturating_sub(1))
                .find(|&i| rest[i] == 0xff && !matches!(rest[i + 1], 0 | 0xd0..=0xd7 | 0xff));
            let next = next.unwrap_or(rest.len());
            pixels |= next > 0;
            out.extend_from_slice(&rest[..next]);
            at += next;
        }
    }
    out.extend_from_slice(&[0xff, 0xd9]);
    pixels.then_some(out)
}

/// How a photo is to be turned or mirrored when it is shown, as Exif counts.
fn orientation(d: &[u8]) -> Option<u8> {
    let tiff = head(d)
        .filter(|(marker, _)| *marker == 0xe1)
        .find_map(|(_, body)| body.strip_prefix(b"Exif\0\0"))?;
    let little = tiff.starts_with(b"II*\0");
    if !little && !tiff.starts_with(b"MM\0*") {
        return None;
    }
    let number = |at: usize, len: usize| -> Option<usize> {
        let bytes = tiff.get(at..at.checked_add(len)?)?;
        let join = |n: usize, b: &u8| n << 8 | usize::from(*b);
        Some(if little {
            bytes.iter().rev().fold(0, join)
        } else {
            bytes.iter().fold(0, join)
        })
    };
    let list = number(4, 4)?;
    for i in 0..number(list, 2)? {
        let entry = list.checked_add(2 + i * 12)?;
        if number(entry, 2)? == 0x0112 {
            return u8::try_from(number(entry + 8, 2)?).ok();
        }
    }
    None
}

fn gif(d: &[u8]) -> Option<Vec<u8>> {
    let table = |flags: u8| match flags & 0x80 {
        0 => 0,
        _ => 3usize << ((flags & 7) + 1),
    };
    let mut at = 13 + table(*d.get(10)?);
    let mut out = d.get(..at)?.to_vec();
    let mut pixels = false;
    // The end of a row of blocks, each with its length before it.
    let blocks = |mut at: usize| -> Option<usize> {
        loop {
            let len = usize::from(*d.get(at)?);
            at += 1 + len;
            if len == 0 {
                return Some(at);
            }
        }
    };
    loop {
        let (end, keep) = match d.get(at) {
            Some(0x21) => {
                let kind = d.get(at + 1).copied();
                let Some(end) = blocks(at + 2) else { break };
                let part = &d[at..end];
                let keep = match kind {
                    // How long a frame stays, and how often all are shown.
                    Some(0xf9) => part.len() == 8,
                    Some(0xff) if part.len() >= 19 && part[14..16] == [3, 1] => {
                        if matches!(&part[3..14], b"NETSCAPE2.0" | b"ANIMEXTS1.0") {
                            out.extend_from_slice(&part[..18]);
                            out.push(0);
                        }
                        false
                    }
                    _ => false,
                };
                (end, keep)
            }
            Some(0x2c) => {
                let Some(flags) = d.get(at + 9) else { break };
                let mut block = at + 11 + table(*flags);
                let Some(end) = blocks(block) else {
                    // The file breaks off in this picture. Its last block is
                    // as long as what is there.
                    let Some(start) = d.get(at..block) else { break };
                    out.extend_from_slice(start);
                    while let Some(len) = d.get(block).copied() {
                        let rest = &d[block + 1..];
                        let len = rest.len().min(usize::from(len));
                        if len > 0 {
                            out.push(len as u8);
                            out.extend_from_slice(&rest[..len]);
                            pixels = true;
                        }
                        block += 1 + len;
                    }
                    out.push(0);
                    break;
                };
                pixels = true;
                (end, true)
            }
            _ => break,
        };
        if keep {
            out.extend_from_slice(&d[at..end]);
        }
        at = end;
    }
    out.push(0x3b);
    pixels.then_some(out)
}

/// A BMP has no room for such things but behind its end, and for a profile
/// of its colours, which may also be the path of a file.
fn bmp(d: &[u8]) -> Option<Vec<u8>> {
    let four = |at: usize| -> Option<u32> {
        let b = d.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let start = u64::from(four(10)?);
    // The pixels begin behind what the file says about them.
    if start < 14 + u64::from(four(14)?.max(40)) {
        return None;
    }
    let wide = u64::from(four(18)?);
    let high = u64::from((four(22)? as i32).unsigned_abs());
    let bits = u64::from(four(28)? & 0xffff);
    let size = match four(30)? {
        0 | 3 | 6 if (1..=32).contains(&bits) => (wide * bits)
            .div_ceil(32)
            .checked_mul(4)?
            .checked_mul(high)?,
        // Packed pixels are as long as the file says.
        _ => match four(34)? {
            0 => d.len() as u64,
            n => u64::from(n),
        },
    };
    let end = usize::try_from(start.checked_add(size)?).ok()?.min(d.len());
    if end as u64 <= start {
        return None;
    }
    let mut out = d[..end].to_vec();
    // Between the headers with their colours and the pixels nothing is said.
    let header = four(14)? as usize;
    let masks = match (header, four(30)?) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let colours = match (bits, four(46)? as usize) {
        (1..=8, 0) => 1usize << bits,
        (1..=8, n) => n.min(1 << bits),
        _ => 0,
    };
    let start = start as usize;
    let told = (14 + header + masks + colours * 4).min(start);
    out[told..start].fill(0);
    out[(14 + header).min(14 + 124)..14 + header].fill(0);
    let space = 14 + 56;
    if four(14)? == 124 && matches!(d.get(space..space + 4)?, b"DEBM" | b"KNIL") {
        let from = 14 + four(126)? as usize;
        let own = from
            .checked_add(four(130)? as usize)
            .and_then(|to| d.get(from..to));
        let own = own.filter(|_| &d[space..space + 4] == b"DEBM");
        let (mut at, mut len) = (0u32, 0u32);
        match own.and_then(profile) {
            Some(p) => {
                out.resize(out.len().next_multiple_of(4), 0);
                at = (out.len() - 14) as u32;
                len = p.len() as u32;
                out.extend(p);
            }
            // The usual colours.
            None => out[space..space + 4].copy_from_slice(b"BGRs"),
        }
        out[126..130].copy_from_slice(&at.to_le_bytes());
        out[130..134].copy_from_slice(&len.to_le_bytes());
    }
    let size = out.len() as u32;
    out[2..6].copy_from_slice(&size.to_le_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::probe;

    const SECRET: &[u8] = b"52.5200N 13.4050E";

    fn has(data: &[u8]) -> bool {
        data.windows(SECRET.len()).any(|w| w == SECRET)
    }

    fn check(data: &[u8], broken: bool) {
        let p = probe(data).expect("a picture");
        let out = bare(data, p.format).expect("pixels");
        assert!(has(data) && !has(&out), "{:?}", p.format);
        assert_eq!(probe(&out), Ok(p), "the same size and density");
        assert_eq!(
            bare(&out, p.format).as_ref(),
            Some(&out),
            "nothing left to take out"
        );
        if !broken {
            for i in 0..data.len() {
                let _ = bare(&data[..i], p.format);
                let mut m = data.to_vec();
                m[i] ^= 0xff;
                let _ = bare(&m, p.format);
            }
        }
    }

    /// A profile with a part about the screen it belongs to.
    fn screen() -> Vec<u8> {
        let mut p = vec![0; 128];
        p[36..40].copy_from_slice(b"acsp");
        p[48..52].copy_from_slice(b"APPL");
        p.extend(3u32.to_be_bytes());
        for (name, at, len) in [
            (b"rTRC", 168u32, 8u32),
            (b"mmod", 176, 17),
            (b"gTRC", 168, 8),
        ] {
            p.extend(name);
            p.extend(at.to_be_bytes());
            p.extend(len.to_be_bytes());
        }
        p.extend(b"curv\0\0\0\0");
        p.extend(SECRET);
        let size = p.len() as u32;
        p[..4].copy_from_slice(&size.to_be_bytes());
        p
    }

    #[test]
    fn profiles_tell_about_colours_only() {
        let new = profile(&screen()).expect("sound");
        assert!(!has(&new) && !new.windows(4).any(|w| w == b"APPL"));
        assert_eq!(new.windows(4).filter(|w| *w == b"curv").count(), 1);
        assert_eq!(profile(&new).as_ref(), Some(&new));
        for i in 0..screen().len() {
            let _ = profile(&screen()[..i]);
            let mut m = screen();
            m[i] ^= 0xff;
            let _ = profile(&m);
        }
        // In a PNG it is packed.
        let mut zip =
            flate2::write::ZlibEncoder::new(b"My screen\0\0".to_vec(), flate2::Compression::fast());
        std::io::Write::write_all(&mut zip, &screen()).expect("packed");
        let packed = png_profile(&zip.finish().expect("packed")).expect("sound");
        assert!(packed.starts_with(b"icc\0\0"));
        let mut plain = Vec::new();
        let mut read = flate2::read::ZlibDecoder::new(&packed[5..]);
        std::io::Read::read_to_end(&mut read, &mut plain).expect("unpacked");
        assert_eq!(plain, new);
    }

    #[test]
    fn pictures_that_break_off_keep_what_is_there() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]));
        assert!(bare(&png, ImageFormat::Png).is_none());
        png.extend(chunk(b"IDAT", &[7; 50]));
        let out = bare(&png[..png.len() - 20], ImageFormat::Png).expect("some");
        assert!(out.windows(34).any(|w| w == [7; 34]));
        let mut gif = b"GIF89a\x02\0\x01\0\0\0\0".to_vec();
        assert!(bare(&gif, ImageFormat::Gif).is_none());
        gif.extend(b",\0\0\0\0\x02\0\x01\0\0\x02\x05\x44\x0a\x01");
        let out = bare(&gif, ImageFormat::Gif).expect("some");
        assert!(out.ends_with(b"\x02\x03\x44\x0a\x01\0;"), "{out:?}");
        // The second block of an animation does not cost it the first.
        let mut gif =
            b"GIF89a\x02\0\x01\0\0\0\0!\xff\x0bNETSCAPE2.0\x03\x01\0\0\x05\x02\0\x10\0\0\0"
                .to_vec();
        gif.extend(b",\0\0\0\0\x02\0\x01\0\0\x02\x01\x44\0;");
        let out = bare(&gif, ImageFormat::Gif).expect("sound");
        assert!(out.windows(16).any(|w| w == b"NETSCAPE2.0\x03\x01\0\0\0"));
    }

    #[test]
    fn pngs_keep_their_pixels_only() {
        let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
        d.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]));
        d.extend(chunk(b"pHYs", &[0, 0, 0x2e, 0x23, 0, 0, 0x2e, 0x23, 1]));
        for kind in [b"tEXt", b"iTXt", b"zTXt", b"eXIf", b"tIME", b"prVt"] {
            d.extend(chunk(kind, SECRET));
        }
        d.extend(chunk(b"IDAT", &[1, 2, 3]));
        check(&d, true);
        d.extend(chunk(b"IEND", &[]));
        d.extend(SECRET);
        check(&d, false);
    }

    #[test]
    fn photos_do_not_say_where_they_were_taken() {
        let part = |marker: u8, body: &[u8]| {
            let mut p = vec![0xff, marker];
            p.extend((body.len() as u16 + 2).to_be_bytes());
            p.extend(body);
            p
        };
        let mut exif =
            b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        exif.extend(SECRET);
        let mut jfif = b"JFIF\0\x01\x01\x01\x01\x2c\x01\x2c\x03\x02".to_vec();
        jfif.extend(SECRET);
        let mut d = vec![0xff, 0xd8];
        d.extend(part(0xe0, &jfif));
        d.extend(part(0xe1, &exif));
        d.extend(part(0xe1, SECRET));
        d.extend(part(0xed, SECRET));
        d.extend(part(0xe2, &[b"MPF\0", SECRET].concat()));
        d.extend(part(0xfe, SECRET));
        d.extend(part(0xee, &[b"Adobe\0\x64\0\0\0\0\x01", SECRET].concat()));
        d.extend([0xff, 0xff, 0xff, 0x01]);
        d.extend(part(
            0xe2,
            &[b"ICC_PROFILE\0\x01\x01".as_slice(), &screen()].concat(),
        ));
        d.extend(part(0xe0, b"AVI1\0\0\x01\x02\x03\x04\x05\x06"));
        d.extend(part(0xdd, SECRET));
        d.extend(part(0xdb, &[0; 65]));
        d.extend(part(0xc2, &[8, 1, 0xe0, 2, 0x80, 1, 1, 0x11, 0]));
        d.extend(part(0xda, &[1, 1, 0, 0, 0, 0]));
        d.extend([1, 0xff, 0, 2, 0xff, 0xd0, 3]);
        check(&d, true);
        d.extend(part(0xfe, SECRET));
        d.extend(part(0xda, &[1, 1, 0, 1, 5, 0]));
        d.extend([4, 0xff, 0xd9]);
        d.extend(SECRET);
        check(&d, false);
        let out = bare(&d, ImageFormat::Jpeg).expect("pixels");
        assert_eq!(orientation(&out), Some(6), "it is still turned");
        let holds = |w: &[u8]| out.windows(w.len()).any(|x| x == w);
        assert!(holds(&[1, 0xff, 0, 2, 0xff, 0xd0, 3]) && holds(b"ICC_PROFILE"));
        assert!(
            out.ends_with(&[5, 0, 4, 0xff, 0xd9]),
            "both scans are there"
        );
    }

    #[test]
    fn gifs_and_bmps_end_where_they_end() {
        let mut d = b"GIF89a\x02\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
        d.extend(b"!\xff\x0bNETSCAPE2.0\x03\x01\0\0\0!\xf9\x04\0\0\0\0\0");
        d.extend(b"!\xfe\x11");
        d.extend(SECRET);
        d.push(0);
        d.extend(b"!\xff\x0bXMP DataXMP\x11");
        d.extend(SECRET);
        d.push(0);
        d.extend(b",\0\0\0\0\x02\0\x01\0\0\x02\x02\x44\x0a\0");
        check(&d, true);
        d.push(0x3b);
        d.extend(SECRET);
        check(&d, false);
        let out = bare(&d, ImageFormat::Gif).expect("pixels");
        assert!(out.ends_with(b"\x02\x02\x44\x0a\0;") && out.windows(8).any(|w| w == b"NETSCAPE"));

        let mut d = b"BM".to_vec();
        d.extend(62u32.to_le_bytes());
        d.extend([0; 4]);
        for n in [54u32, 40, 2, 1] {
            d.extend(n.to_le_bytes());
        }
        d.extend([1, 0, 24, 0]);
        d.resize(62, 0);
        d.extend(SECRET);
        check(&d, false);
        // With the path of a profile behind the pixels.
        let mut v5 = d[..54].to_vec();
        v5[10] = 138;
        v5[14] = 124;
        v5.resize(138, 0);
        v5[70..74].copy_from_slice(b"KNIL");
        v5[126] = 138 - 14 + 8;
        v5[130] = SECRET.len() as u8;
        v5.resize(146, 1);
        v5.extend(SECRET);
        v5[2] = v5.len() as u8;
        check(&v5, false);
    }

    #[test]
    fn a_small_profile_does_not_become_large() {
        // Many parts that lie over each other.
        let count = 200u32;
        let len = 100_000u32;
        let names: Vec<[u8; 4]> = [b"rTRC", b"gTRC", b"bTRC", b"A2B0", b"A2B1"]
            .map(|n| *n)
            .to_vec();
        let make = |name: &dyn Fn(u32) -> [u8; 4]| {
            let mut p = vec![0; 128];
            p[36..40].copy_from_slice(b"acsp");
            p.extend(count.to_be_bytes());
            for i in 0..count {
                p.extend(name(i));
                p.extend((132 + 12 * count + i).to_be_bytes());
                p.extend(len.to_be_bytes());
            }
            p.resize(p.len() + (len + count) as usize, 0);
            p
        };
        let same = make(&|_| *b"A2B0");
        let new = profile(&same).expect("the first counts");
        assert!(new.len() <= same.len());
        assert!(profile(&make(&|i| names[i as usize % names.len()])).is_none());

        let mut zip =
            flate2::write::ZlibEncoder::new(b"a\0\0".to_vec(), flate2::Compression::fast());
        std::io::Write::write_all(&mut zip, &screen()).expect("packed");
        let icc = chunk(b"iCCP", &zip.finish().expect("packed"));
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]));
        png.extend(icc.repeat(20));
        png.extend(chunk(b"IDAT", &[7; 50]));
        let out = bare(&png, ImageFormat::Png).expect("pixels");
        assert_eq!(out.windows(4).filter(|w| *w == b"iCCP").count(), 1);
    }

    #[test]
    fn odd_photos_and_bitmaps() {
        let part = |marker: u8, body: &[u8]| {
            let mut p = vec![0xff, marker];
            p.extend((body.len() as u16 + 2).to_be_bytes());
            p.extend(body);
            p
        };
        let mut d = vec![0xff, 0xd8];
        d.extend(part(0xe0, b"JFIF\0\x01\x01\x01\0\x96\0\x96\0\0"));
        d.extend(part(0xe0, b"JFIF\0\x01\x01\x01\0\x48\0\x48\0\0"));
        // Its number is wrong, but there is no other.
        d.extend(part(
            0xe2,
            &[b"ICC_PROFILE\0\0\x01".as_slice(), &screen()].concat(),
        ));
        d.extend(part(0xdc, SECRET));
        d.extend(part(0xc0, &[8, 1, 0xe0, 2, 0x80, 1, 1, 0x11, 0]));
        d.extend(part(0xda, &[1, 1, 0, 0, 0, 0]));
        assert!(
            bare(&d, ImageFormat::Jpeg).is_none(),
            "nothing of the pixels is there"
        );
        d.extend([1, 2, 3]);
        check(&d, true);
        assert!((probe(&d).expect("sound").dpi_x - 150.0).abs() < 1e-9);
        let out = bare(&d, ImageFormat::Jpeg).expect("pixels");
        assert!(out.windows(ICC.len()).any(|w| w == ICC));

        // Two colours, and something between them and the pixels.
        let mut d = b"BM\0\0\0\0\0\0\0\0".to_vec();
        for n in [82u32, 40, 8, 1] {
            d.extend(n.to_le_bytes());
        }
        d.extend([1, 0, 1, 0]);
        d.resize(54, 0);
        d.extend([9, 8, 7, 0, 6, 5, 4, 0]);
        d.extend(SECRET);
        d.resize(82, 0);
        d.extend([0xaa, 0, 0, 0]);
        d[2] = d.len() as u8;
        check(&d, false);
        let out = bare(&d, ImageFormat::Bmp).expect("pixels");
        assert_eq!(out[..62], d[..62]);
        assert_eq!(out[82..], d[82..]);
    }
}
