//! What the fuzz targets share: the bounds they run with and a plain form of
//! a workbook's parts, so that the fuzzer changes the XML inside a file and
//! not the bytes of its ZIP, which would only break its checksums.
//!
//! The form is a text before the first part (the changes asked for, where a
//! target wants them) and then, for each part, a line `\n@@ name\n` followed
//! by its bytes up to the next such line.

use std::io::{Cursor, Read, Write};

use heseb::Limits;

/// The line that starts a part.
pub const MARK: &[u8] = b"\n@@ ";

/// Bounds smaller than the usual ones, so that each input is done quickly.
/// What the bounds are for is still tried: going over them has to end in an
/// error.
pub fn limits() -> Limits {
    Limits {
        input_bytes: 1 << 20,
        workbook_bytes: 1 << 20,
        unpacked_bytes: 16 << 20,
        data_bytes: 4 << 20,
        template_bytes: 1 << 20,
        sheets: 50,
        cells: 50_000,
        merges: 1000,
        tables: 50,
        charts: 20,
        series: 30,
        drawings: 50,
        pivots: 20,
        picture_bytes: 1 << 20,
        names: 500,
        styles: 500,
        calc_steps: 2_000_000,
        calc_time: None,
        text_bytes: 4 << 20,
        closed: false,
    }
}

/// Splits the plain form into the text before the parts and the parts.
pub fn split(data: &[u8]) -> (&[u8], Vec<(String, &[u8])>) {
    let mut at = find(data, 0);
    let head = &data[..at.unwrap_or(data.len())];
    let mut parts = Vec::new();
    while let Some(start) = at {
        let name_from = start + MARK.len();
        let Some(line) = data[name_from..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let name = String::from_utf8_lossy(&data[name_from..name_from + line]).into_owned();
        let body_from = name_from + line + 1;
        at = find(data, body_from);
        parts.push((name, &data[body_from..at.unwrap_or(data.len())]));
    }
    (head, parts)
}

fn find(data: &[u8], from: usize) -> Option<usize> {
    data.get(from..)?
        .windows(MARK.len())
        .position(|w| w == MARK)
        .map(|i| from + i)
}

/// A ZIP file of the parts, stored without compression. A name the ZIP
/// writer refuses, or the same name twice, is left out.
pub fn zip_of(parts: &[(String, &[u8])]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, body) in parts {
        if out.start_file(name.as_str(), stored).is_ok() {
            let _ = out.write_all(body);
        }
    }
    out.finish().map(Cursor::into_inner).unwrap_or_default()
}

/// The plain form of a ZIP file, for the first inputs of the fuzzer.
pub fn plain_of(head: &[u8], xlsx: &[u8]) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(xlsx)).ok()?;
    let mut out = head.to_vec();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).ok()?;
        let name = f.name().ok()?.into_owned();
        let mut body = Vec::new();
        f.read_to_end(&mut body).ok()?;
        out.extend_from_slice(MARK);
        out.extend_from_slice(name.as_bytes());
        out.push(b'\n');
        out.extend_from_slice(&body);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plain_form_goes_both_ways() {
        let data = b"{}\n@@ a.xml\n<a/>\n@@ b/c.xml\nxy";
        let (head, parts) = split(data);
        assert_eq!(head, b"{}");
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].0, "a.xml");
        assert_eq!(parts[0].1, b"<a/>");
        assert_eq!(parts[1].1, b"xy");
        let again = plain_of(b"{}", &zip_of(&parts)).unwrap();
        assert_eq!(again, data);
    }
}
