//! The file of a workbook as a package of parts.
//!
//! An XLSX file is a zip archive of XML parts. This module opens one with
//! bounds on everything, hands out parts, takes changed ones back and
//! writes the archive again. A part that was not changed is copied as it
//! was stored, byte for byte.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::xml::{attr, in_one_piece};

/// The bounds for a package that is read.
#[derive(Debug, Clone)]
pub struct PackageLimits {
    /// The largest file, in bytes.
    pub file_bytes: usize,
    /// The most parts.
    pub parts: usize,
    /// The largest part once unpacked, in bytes.
    pub part_bytes: u64,
    /// The most bytes of all parts read, unpacked, together.
    pub total_bytes: u64,
}

impl Default for PackageLimits {
    fn default() -> Self {
        Self {
            file_bytes: 256 << 20,
            parts: 20_000,
            part_bytes: 512 << 20,
            total_bytes: 2 << 30,
        }
    }
}

/// The largest part that only says how parts belong together, and the most
/// of all of these that are read. A sheet may have 65,530 links, with
/// addresses of two thousand characters.
const MAX_LINKS: u64 = 128 << 20;
const MAX_ALL_LINKS: u64 = 256 << 20;

#[derive(Debug, Clone)]
enum Content {
    /// As it stands in the file that was read.
    Stored(usize),
    /// New or changed.
    New(Vec<u8>),
}

/// A workbook file opened as a package.
#[derive(Debug, Clone)]
pub struct Package<'a> {
    /// The archive, with its directory read once.
    zip: ZipArchive<Cursor<&'a [u8]>>,
    limits: PackageLimits,
    /// The parts in the order of the file; new ones at the end. `None`
    /// marks a part that was taken out.
    order: Vec<(String, Option<Content>)>,
    index: BTreeMap<String, usize>,
    /// The bytes unpacked so far.
    spent: u64,
    /// Those of parts that say how parts belong together.
    links: u64,
}

fn zip_error(e: &zip::result::ZipError) -> String {
    format!("the file is not a sound zip archive: {e}")
}

impl<'a> Package<'a> {
    /// Opens a file. Nothing is unpacked yet.
    pub fn open(source: &'a [u8], limits: &PackageLimits) -> Result<Self, String> {
        if source.len() > limits.file_bytes {
            return Err(format!(
                "the file has {} bytes; the limit is {}",
                source.len(),
                limits.file_bytes
            ));
        }
        if source.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
            return Err(
                "the file is a workbook of the old .xls kind or is protected with a password; Heseb reads .xlsx files that are not encrypted"
                    .into(),
            );
        }
        if !source.starts_with(b"PK") {
            return Err("the file is not an XLSX workbook: it is not a zip archive".into());
        }
        let mut zip = ZipArchive::new(Cursor::new(source)).map_err(|e| zip_error(&e))?;
        if zip.len() > limits.parts {
            return Err(format!(
                "the file has {} parts; the limit is {}",
                zip.len(),
                limits.parts
            ));
        }
        let mut order = Vec::with_capacity(zip.len());
        let mut index = BTreeMap::new();
        let mut packed = 0u64;
        for i in 0..zip.len() {
            let file = zip.by_index_raw(i).map_err(|e| zip_error(&e))?;
            let name = file
                .name()
                .map_err(|e| zip_error(&e))?
                .trim_start_matches('/')
                .to_owned();
            if file.encrypted() {
                return Err("the file is protected with a password".into());
            }
            let folder = file.unix_mode().is_some_and(|m| m & 0o170_000 == 0o040_000);
            if file.is_dir() || folder && file.size() == 0 {
                // Folders carry nothing; they are left out when writing.
                continue;
            }
            // A link instead of a file could lead whoever unpacks it away.
            if file
                .unix_mode()
                .is_some_and(|m| !matches!(m & 0o170_000, 0 | 0o100_000))
            {
                return Err(format!("the part {name} is a link and not a file"));
            }
            // Entries that share their bytes would each be copied in full.
            packed = packed.saturating_add(file.compressed_size());
            if packed > source.len() as u64 {
                return Err("parts of the file lie over each other".into());
            }
            // Whoever unpacks the file must not be led out of its folder.
            let leaves = name.split('/').any(|s| matches!(s, "" | "." | ".."))
                || name.contains(|c: char| matches!(c, '\\' | ':') || c.is_control());
            if leaves || name.len() > 1024 {
                return Err("a part of the file has a name that cannot be used".into());
            }
            // Part names count the same whatever their case.
            if index
                .insert(name.to_ascii_lowercase(), order.len())
                .is_some()
            {
                return Err(format!("the file has two parts named {name}"));
            }
            if file.size() > limits.part_bytes {
                return Err(format!(
                    "the part {name} unpacks to {} bytes; the limit is {}",
                    file.size(),
                    limits.part_bytes
                ));
            }
            order.push((name, Some(Content::Stored(i))));
        }
        Ok(Self {
            zip,
            limits: limits.clone(),
            order,
            index,
            spent: 0,
            links: 0,
        })
    }

    fn slot(&self, name: &str) -> Option<usize> {
        self.index
            .get(&name.trim_start_matches('/').to_ascii_lowercase())
            .copied()
            .filter(|&i| self.order[i].1.is_some())
    }

    /// Whether there is a part of this name.
    pub fn has(&self, name: &str) -> bool {
        self.slot(name).is_some()
    }

    /// The names of the parts, in the order of the file.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.order
            .iter()
            .filter(|(_, c)| c.is_some())
            .map(|(n, _)| n.as_str())
    }

    /// The bytes of a part, unpacked. What is unpacked counts against the
    /// limits, so that a small file cannot unfold into endless data.
    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let Some(slot) = self.slot(name) else {
            return Err(format!("the file has no part {name}"));
        };
        match &self.order[slot].1 {
            Some(Content::New(data)) => Ok(data.clone()),
            Some(Content::Stored(i)) => {
                let file = self.zip.by_index(*i).map_err(|e| zip_error(&e))?;
                let left = self.limits.total_bytes.saturating_sub(self.spent);
                let cap = self.limits.part_bytes.min(left);
                let mut data = Vec::new();
                let done = file.take(cap.saturating_add(1)).read_to_end(&mut data);
                // What was unpacked counts, also where it was too much or
                // the part is damaged: a caller that goes on after the error
                // has no more to spend.
                self.spent = self.spent.saturating_add(data.len() as u64);
                done.map_err(|e| format!("the part {name} cannot be unpacked: {e}"))?;
                if data.len() as u64 > cap {
                    return Err(format!(
                        "the file unpacks to more than the limit of {} bytes",
                        if cap == left {
                            self.limits.total_bytes
                        } else {
                            self.limits.part_bytes
                        }
                    ));
                }
                if name.to_ascii_lowercase().ends_with(".rels") {
                    self.links += data.len() as u64;
                    if data.len() as u64 > MAX_LINKS || self.links > MAX_ALL_LINKS {
                        return Err(format!("the part {name} is larger than such a part may be"));
                    }
                }
                Ok(data)
            }
            None => Err(format!("the file has no part {name}")),
        }
    }

    /// Whether more was asked for than may be unpacked in all. From then on
    /// no part that is stored in the file can be read.
    pub fn spent_all(&self) -> bool {
        self.spent > self.limits.total_bytes
    }

    /// The bytes unpacked so far, with those of reads that were refused.
    pub fn spent(&self) -> u64 {
        self.spent
    }

    /// A part as text, with every text in it [in one piece](in_one_piece).
    /// Parts of a workbook are UTF-8.
    pub fn read_text(&mut self, name: &str) -> Result<String, String> {
        let data = self.read(name)?;
        if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]) {
            return Err(format!(
                "the part {name} is written in UTF-16; Heseb reads UTF-8"
            ));
        }
        let text =
            String::from_utf8(data).map_err(|_| format!("the part {name} is not UTF-8 text"))?;
        // A sign of CDATA may take several as text, which counts as well.
        let left =
            (self.limits.total_bytes.saturating_sub(self.spent)).saturating_add(text.len() as u64);
        let most = self.limits.part_bytes.min(left);
        let Some(new) = in_one_piece(&text, most)
            .map_err(|_| format!("the text of the part {name} is over the limit"))?
        else {
            return Ok(text);
        };
        self.spent = (self.spent).saturating_add(new.len().saturating_sub(text.len()) as u64);
        Ok(new)
    }

    /// Puts a part in, in place of one of the same name if there is one.
    pub fn write(&mut self, name: &str, data: Vec<u8>) {
        let key = name.trim_start_matches('/').to_ascii_lowercase();
        match self.index.get(&key) {
            Some(&slot) => self.order[slot].1 = Some(Content::New(data)),
            None => {
                self.index.insert(key, self.order.len());
                self.order.push((
                    name.trim_start_matches('/').to_owned(),
                    Some(Content::New(data)),
                ));
            }
        }
    }

    /// Takes a part out.
    pub fn remove(&mut self, name: &str) {
        if let Some(slot) = self.slot(name) {
            self.order[slot].1 = None;
        }
    }

    /// Whether any part was changed, added or taken out.
    pub fn changed(&self) -> bool {
        self.order
            .iter()
            .any(|(_, c)| !matches!(c, Some(Content::Stored(_))))
    }

    /// Writes the package as a file. Parts that were not changed are copied
    /// as they were stored. The same package gives the same bytes.
    pub fn finish(&self) -> Result<Vec<u8>, String> {
        let mut zip = self.zip.clone();
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        let fresh = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        let write_error = |e: &dyn std::fmt::Display| format!("the file cannot be written: {e}");
        for (name, content) in &self.order {
            match content {
                None => {}
                Some(Content::Stored(i)) => {
                    let file = zip.by_index_raw(*i).map_err(|e| zip_error(&e))?;
                    let done = if file.name_raw().starts_with(b"/") {
                        out.raw_copy_file_rename(file, name)
                    } else {
                        out.raw_copy_file(file)
                    };
                    done.map_err(|e| write_error(&e))?;
                }
                Some(Content::New(data)) => {
                    out.start_file(name.as_str(), fresh.large_file(data.len() > 0xffff_0000))
                        .map_err(|e| write_error(&e))?;
                    out.write_all(data).map_err(|e| write_error(&e))?;
                }
            }
        }
        Ok(out.finish().map_err(|e| write_error(&e))?.into_inner())
    }
}

/// Whether a relationship leads out of the file: that is said of it, however
/// it is written.
pub fn is_external(attrs: &str) -> bool {
    attr(attrs, "TargetMode").is_some_and(|m| m.trim().eq_ignore_ascii_case("external"))
}

/// Whether a target is an address outside of the file, whatever is said of
/// it: `https://a`, `file:///a`, `//server/a` or `\\server\a`.
pub fn leads_away(target: &str) -> bool {
    let target = target.trim_start();
    let scheme = target.split_once(':').is_some_and(|(s, _)| {
        s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    let mut first = target.chars();
    let slash = |c: Option<char>| matches!(c, Some('/' | '\\'));
    scheme || slash(first.next()) && slash(first.next())
}

/// The part a relationship points at, from the part that holds it:
/// `worksheets/sheet1.xml` seen from `xl/workbook.xml` is
/// `xl/worksheets/sheet1.xml`. `None` if the target leaves the package.
pub fn resolve(from_part: &str, target: &str) -> Option<String> {
    let target = target.split(['#', '?']).next().unwrap_or(target);
    let mut segments: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        let mut s: Vec<&str> = from_part.split('/').collect();
        s.pop();
        s
    };
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            s if s.contains('\\') || s.contains(':') => return None,
            s => segments.push(s),
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

/// The part that holds the relationships of a part: `xl/_rels/workbook.xml.rels`
/// for `xl/workbook.xml`.
pub fn rels_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            out.start_file(*name, SimpleFileOptions::default())
                .expect("start");
            out.write_all(data).expect("write");
        }
        out.finish().expect("finish").into_inner()
    }

    #[test]
    fn parts_are_read_changed_and_written() {
        let file = archive(&[
            ("a.xml", b"<a/>"),
            ("dir/b.xml", b"<b/>"),
            ("c.bin", &[0u8; 5000]),
        ]);
        let mut p = Package::open(&file, &PackageLimits::default()).expect("open");
        assert_eq!(
            p.names().collect::<Vec<_>>(),
            ["a.xml", "dir/b.xml", "c.bin"]
        );
        assert_eq!(p.read_text("/A.XML").expect("a"), "<a/>");
        assert!(!p.changed());
        // Nothing changed: every entry is copied as it was stored.
        let same = p.finish().expect("finish");
        let mut q = Package::open(&same, &PackageLimits::default()).expect("reopen");
        assert_eq!(q.read("c.bin").expect("c").len(), 5000);

        p.write("dir/b.xml", b"<changed/>".to_vec());
        p.write("new.xml", b"<n/>".to_vec());
        p.remove("a.xml");
        assert!(p.changed() && !p.has("a.xml"));
        let out = p.finish().expect("finish");
        assert_eq!(
            out,
            p.finish().expect("again"),
            "the same package, the same bytes"
        );
        let mut r = Package::open(&out, &PackageLimits::default()).expect("reopen");
        assert_eq!(
            r.names().collect::<Vec<_>>(),
            ["dir/b.xml", "c.bin", "new.xml"]
        );
        assert_eq!(r.read_text("dir/b.xml").expect("b"), "<changed/>");
        assert!(r.read("a.xml").is_err());
    }

    #[test]
    fn what_is_refused_counts_as_unpacked() {
        let file = archive(&[
            ("a.xml", &[b'a'; 600]),
            ("b.xml", &[b'b'; 600]),
            ("c.xml", b"<c/>"),
        ]);
        let tight = PackageLimits {
            total_bytes: 1000,
            ..PackageLimits::default()
        };
        let mut p = Package::open(&file, &tight).expect("open");
        assert!(p.read("a.xml").is_ok());
        assert!(!p.spent_all());
        assert!(p.read("b.xml").is_err());
        // As far as it was unpacked, it is counted.
        assert_eq!(p.spent(), 1001);
        assert!(p.spent_all());
        // From then on nothing is unpacked, also not what would have fitted
        // or was read before.
        assert!(p.read("c.xml").is_err());
        assert!(p.read("a.xml").is_err());
        assert!(p.read("b.xml").is_err());
        assert_eq!(p.spent(), 1004);
    }

    #[test]
    fn a_damaged_part_counts_as_unpacked() {
        let mut file = archive(&[("a.xml", &[b'a'; 600]), ("c.xml", b"<c/>")]);
        // A wrong checksum for the first part, where it starts and in the
        // list of parts.
        let listed = (file.windows(4).position(|w| w == b"PK\x01\x02")).expect("the list");
        file[14] ^= 0xff;
        file[listed + 16] ^= 0xff;
        let tight = PackageLimits {
            total_bytes: 1000,
            ..PackageLimits::default()
        };
        let mut p = Package::open(&file, &tight).expect("open");
        let said = p.read("a.xml").expect_err("damaged");
        assert!(said.contains("cannot be unpacked"), "{said}");
        // It was unpacked to its end before that was seen.
        assert_eq!(p.spent(), 600);
        assert!(p.read("c.xml").is_ok());
        // Read again it is counted again, until nothing is left.
        assert!(p.read("a.xml").is_err());
        assert!(p.spent_all());
        assert!(p.read("c.xml").is_err());
    }

    #[test]
    fn a_file_that_unfolds_without_end_is_stopped() {
        let bomb = archive(&[("big.xml", &vec![b'a'; 3_000_000])]);
        assert!(bomb.len() < 20_000, "{}", bomb.len());
        let tight = PackageLimits {
            part_bytes: 1_000_000,
            ..PackageLimits::default()
        };
        assert!(
            Package::open(&bomb, &tight)
                .expect_err("too large")
                .contains("limit")
        );
        // Many parts that each pass, but not together.
        let many: Vec<(String, Vec<u8>)> = (0..10)
            .map(|i| (format!("p{i}.xml"), vec![b'a'; 400_000]))
            .collect();
        let refs: Vec<(&str, &[u8])> = many
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        let file = archive(&refs);
        let tight = PackageLimits {
            total_bytes: 1_000_000,
            ..PackageLimits::default()
        };
        let mut p = Package::open(&file, &tight).expect("open");
        assert!(p.read("p0.xml").is_ok() && p.read("p1.xml").is_ok());
        assert!(
            p.read("p2.xml")
                .expect_err("budget")
                .contains("unpacks to more than")
        );
        let tight = PackageLimits {
            parts: 5,
            ..PackageLimits::default()
        };
        assert!(Package::open(&file, &tight).is_err());
        let tight = PackageLimits {
            file_bytes: 100,
            ..PackageLimits::default()
        };
        assert!(Package::open(&file, &tight).is_err());
    }

    /// Entries of the directory that all name the same bytes: a small file
    /// that would be written as a huge one.
    #[test]
    fn parts_that_share_their_bytes_are_refused() {
        // Noise, so that it stays as large when packed.
        let mut seed = 1u32;
        let noise: Vec<u8> = (0..50_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let file = archive(&[("a0", &noise)]);
        let end = file.len() - 22;
        let start = u32::from_le_bytes(file[end + 16..end + 20].try_into().expect("four")) as usize;
        let entry = &file[start..end];
        let mut bad = file[..end].to_vec();
        for i in 1..10u8 {
            let mut e = entry.to_vec();
            e[47] = b'0' + i;
            bad.extend(e);
        }
        let size = (bad.len() - start) as u32;
        bad.extend(&file[end..end + 8]);
        bad.extend([10, 0, 10, 0]);
        bad.extend(size.to_le_bytes());
        bad.extend(&file[end + 16..]);
        let e = Package::open(&bad, &PackageLimits::default()).expect_err("ten times the same");
        assert!(e.contains("over each other"), "{e}");
    }

    #[test]
    fn names_of_parts_stay_inside() {
        for name in ["../a", "a/../../b", "a//b", "C:\\a", "a\\b", "a\nb", "./a"] {
            let file = archive(&[("ok.xml", b"1"), (name, b"2")]);
            assert!(
                Package::open(&file, &PackageLimits::default()).is_err(),
                "{name:?}"
            );
        }
    }

    #[test]
    fn links_are_refused_and_names_cleaned() {
        let file = archive(&[("/xl/a.xml", b"1"), ("b.xml", b"2")]);
        let p = Package::open(&file, &PackageLimits::default()).expect("open");
        let out = p.finish().expect("finish");
        let zip = ZipArchive::new(Cursor::new(&out[..])).expect("zip");
        for name in zip.file_names() {
            let name = name.expect("a name");
            assert!(!name.starts_with('/'), "{name}");
        }

        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        out.add_symlink("a.xml", "/etc/passwd", SimpleFileOptions::default())
            .expect("link");
        let file = out.finish().expect("finish").into_inner();
        let e = Package::open(&file, &PackageLimits::default()).expect_err("a link");
        assert!(e.contains("link"), "{e}");
    }

    #[test]
    fn parts_about_parts_are_small() {
        let file = archive(&[("_rels/.rels", &vec![b' '; 129 << 20]), ("a.xml", b"2")]);
        let mut p = Package::open(&file, &PackageLimits::default()).expect("open");
        assert!(p.read("_rels/.rels").is_err() && p.read("a.xml").is_ok());
    }

    #[test]
    fn what_is_not_a_workbook_is_turned_down() {
        let l = PackageLimits::default();
        assert!(Package::open(b"", &l).is_err());
        assert!(Package::open(b"PK\x03\x04 and then nothing of use", &l).is_err());
        assert!(
            Package::open(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0, 0], &l)
                .expect_err("old or encrypted")
                .contains("password")
        );
        let twice = archive(&[("a.xml", b"1"), ("A.xml", b"2")]);
        assert!(
            Package::open(&twice, &l)
                .expect_err("twice")
                .contains("two parts")
        );
        // A cut or flipped archive is answered, not crashed on.
        let good = archive(&[("a.xml", b"<a/>"), ("b.xml", b"<b/>")]);
        for cut in 0..good.len() {
            if let Ok(mut p) = Package::open(&good[..cut], &l) {
                let names: Vec<String> = p.names().map(str::to_owned).collect();
                for n in names {
                    let _ = p.read(&n);
                }
                let _ = p.finish();
            }
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0xff;
            if let Ok(mut p) = Package::open(&bad, &l) {
                let names: Vec<String> = p.names().map(str::to_owned).collect();
                for n in names {
                    let _ = p.read(&n);
                }
                let _ = p.finish();
            }
        }
    }

    #[test]
    fn targets_stay_inside_the_package() {
        assert_eq!(
            resolve("xl/workbook.xml", "worksheets/sheet1.xml").as_deref(),
            Some("xl/worksheets/sheet1.xml")
        );
        assert_eq!(
            resolve("xl/worksheets/sheet1.xml", "../tables/table1.xml").as_deref(),
            Some("xl/tables/table1.xml")
        );
        assert_eq!(
            resolve("xl/workbook.xml", "/xl/styles.xml").as_deref(),
            Some("xl/styles.xml")
        );
        assert_eq!(
            resolve("xl/workbook.xml", "./a.xml#frag").as_deref(),
            Some("xl/a.xml")
        );
        assert_eq!(resolve("xl/workbook.xml", "../../etc/passwd"), None);
        assert_eq!(resolve("a.xml", "C:\\x"), None);
        assert_eq!(resolve("a.xml", ""), None);
        assert_eq!(rels_of("xl/workbook.xml"), "xl/_rels/workbook.xml.rels");
        assert_eq!(rels_of("x.xml"), "_rels/x.xml.rels");
    }
}
