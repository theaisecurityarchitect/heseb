//! Takes out of a picture what is not needed to show it.
//!
//! A photo tells where and when it was taken and with what, it may hold a
//! small copy of what was cut away later, and anything can follow behind its
//! end. Only parts known to be about pixels, colours and their place are
//! kept; everything else is left out, also what Heseb does not know. The
//! pixels themselves are not touched.

use crate::files::ImageFormat;

/// The picture without what does not belong to its pixels. A picture that
/// breaks off ends where it can be read no further.
pub fn bare(data: &[u8], format: ImageFormat) -> Vec<u8> {
    let out = match format {
        ImageFormat::Png => png(data),
        ImageFormat::Jpeg => jpeg(data),
        ImageFormat::Gif => gif(data),
        ImageFormat::Bmp => bmp(data),
    };
    out.unwrap_or_else(|| data.to_vec())
}

fn png(d: &[u8]) -> Option<Vec<u8>> {
    const KEEP: &[&[u8; 4]] = &[
        b"IHDR", b"PLTE", b"IDAT", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"sBIT", b"bKGD",
        b"pHYs", b"cICP", b"acTL", b"fcTL", b"fdAT",
    ];
    const END: &[u8] = &[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82];
    let mut out = d.get(..8)?.to_vec();
    let mut at = 8usize;
    while let Some(head) = d.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..8];
        let Some(end) = at.checked_add(len).and_then(|e| e.checked_add(12)) else {
            break;
        };
        let Some(chunk) = d.get(at..end) else { break };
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
            out.extend_from_slice(chunk);
        }
        at = end;
    }
    out.extend_from_slice(END);
    Some(out)
}

fn jpeg(d: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xff, 0xd8];
    let turn = orientation(d).filter(|o| (2..=8).contains(o));
    let mut turned = false;
    let mut at = 2usize;
    loop {
        // Bytes of 0xff may fill up the space before a part.
        while d.get(at) == Some(&0xff) && d.get(at + 1) == Some(&0xff) {
            at += 1;
        }
        let Some(&[0xff, marker, a, b]) = d.get(at..at + 4) else {
            break;
        };
        if marker == 0xd9 {
            break;
        }
        let end = at + 2 + usize::from(u16::from_be_bytes([a, b]));
        let Some(body) = d.get(at + 4..end) else {
            break;
        };
        // How a photo is to be turned stands in the part that tells the most
        // about it, and is the one thing kept of it.
        if let (false, Some(turn), false) = (turned, turn, marker == 0xe0) {
            turned = true;
            out.extend_from_slice(&[0xff, 0xe1, 0, 34]);
            out.extend_from_slice(b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
            out.extend_from_slice(&[turn, 0, 0, 0, 0, 0, 0]);
        }
        match marker {
            0xe0 if body.starts_with(b"JFIF\0") && body.len() >= 12 => {
                // Without the small copy of the picture that may follow.
                out.extend_from_slice(&[0xff, 0xe0, 0, 16]);
                out.extend_from_slice(&body[..12]);
                out.extend_from_slice(&[0, 0]);
            }
            // A profile of the colours, and how they are stored.
            0xe2 if body.starts_with(b"ICC_PROFILE\0") => out.extend_from_slice(&d[at..end]),
            0xee if body.starts_with(b"Adobe") && body.len() >= 12 => {
                out.extend_from_slice(&[0xff, 0xee, 0, 14]);
                out.extend_from_slice(&body[..12]);
            }
            // Other parts of programs, comments, and what nobody defined.
            0xe0..=0xff | 0x00..=0xbf | 0xc8 | 0xd0..=0xd9 | 0xde | 0xdf => {}
            _ => out.extend_from_slice(&d[at..end]),
        }
        at = end;
        if marker == 0xda {
            // The pixels, up to the next part.
            let rest = d.get(at..)?;
            let next = (0..rest.len().saturating_sub(1))
                .find(|&i| rest[i] == 0xff && !matches!(rest[i + 1], 0 | 0xd0..=0xd7 | 0xff));
            let next = next.unwrap_or(rest.len());
            out.extend_from_slice(&rest[..next]);
            at += next;
        }
    }
    out.extend_from_slice(&[0xff, 0xd9]);
    Some(out)
}

/// How a photo is to be turned or mirrored when it is shown, as Exif counts.
fn orientation(d: &[u8]) -> Option<u8> {
    let mut at = 2usize;
    let tiff = loop {
        while d.get(at) == Some(&0xff) && d.get(at + 1) == Some(&0xff) {
            at += 1;
        }
        let &[0xff, marker, a, b] = d.get(at..at + 4)? else {
            return None;
        };
        if marker == 0xda {
            return None;
        }
        let end = at + 2 + usize::from(u16::from_be_bytes([a, b]));
        let body = d.get(at + 4..end)?;
        if let (0xe1, Some(tiff)) = (marker, body.strip_prefix(b"Exif\0\0")) {
            break tiff;
        }
        at = end;
    };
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
    let Some(head) = d.get(..at) else {
        return Some(d.to_vec());
    };
    let mut out = head.to_vec();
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
                    Some(0xff) => {
                        part.len() == 19
                            && (part[3..14] == *b"NETSCAPE2.0" || part[3..14] == *b"ANIMEXTS1.0")
                    }
                    _ => false,
                };
                (end, keep)
            }
            Some(0x2c) => {
                let Some(flags) = d.get(at + 9) else { break };
                let Some(end) = blocks(at + 11 + table(*flags)) else {
                    break;
                };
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
    Some(out)
}

/// A BMP has no room for such things but behind its end.
fn bmp(d: &[u8]) -> Option<Vec<u8>> {
    let four = |at: usize| -> Option<u32> {
        let b = d.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let start = u64::from(four(10)?);
    let wide = u64::from(four(18)?);
    let high = u64::from((four(22)? as i32).unsigned_abs());
    let bits = u64::from(four(28)? & 0xffff);
    let packed = four(30)?;
    if !matches!(packed, 0 | 3 | 6) || bits == 0 || bits > 32 {
        return None;
    }
    let row = (wide * bits).div_ceil(32) * 4;
    let end = row.checked_mul(high)?.checked_add(start)?;
    // Where a profile of the colours or a mask follows, the file says so.
    let end = usize::try_from(end.max(u64::from(four(2)?))).ok()?;
    Some(d.get(..end.min(d.len()))?.to_vec())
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
        let out = bare(data, p.format);
        assert!(has(data) && !has(&out), "{:?}", p.format);
        assert_eq!(probe(&out), Ok(p), "the same size and density");
        assert_eq!(bare(&out, p.format), out, "nothing left to take out");
        if !broken {
            for i in 0..data.len() {
                let _ = bare(&data[..i], p.format);
                let mut m = data.to_vec();
                m[i] ^= 0xff;
                let _ = bare(&m, p.format);
            }
        }
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = (data.len() as u32).to_be_bytes().to_vec();
        c.extend(kind);
        c.extend(data);
        c.extend([0; 4]);
        c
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
        d.extend(part(0xe2, b"ICC_PROFILE\0\x01\x01abc"));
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
        let out = bare(&d, ImageFormat::Jpeg);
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
        let out = bare(&d, ImageFormat::Gif);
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
    }
}
