//! The container of an encrypted file: a file system in a file, as Office
//! used it before its files were ZIP archives. [MS-CFB] describes it.

use crate::Error;

const MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const END: u32 = 0xffff_fffe;
const FREE: u32 = 0xffff_ffff;
const FAT: u32 = 0xffff_fffd;
const DIFAT: u32 = 0xffff_fffc;
const NONE: u32 = 0xffff_ffff;
/// Streams shorter than this stand together in one stream of small pieces.
const SMALL: usize = 4096;
const SECTOR: usize = 512;
const PIECE: usize = 64;
/// How many sectors of the table the header itself names.
const IN_HEADER: usize = 109;

/// Whether some bytes are such a container.
pub fn is_container(file: &[u8]) -> bool {
    file.starts_with(&MAGIC)
}

/// An entry of a container to write.
pub struct Entry<'a> {
    pub name: &'a str,
    /// The content of a stream; `None` for a folder.
    pub data: Option<&'a [u8]>,
    /// The entries before and after it in its folder, and its first own.
    pub left: Option<u32>,
    pub right: Option<u32>,
    pub child: Option<u32>,
    /// Entries of a folder form a tree whose nodes are red or black.
    pub red: bool,
}

fn put(out: &mut [u8], at: usize, n: u32) {
    out[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

/// Writes a container. `first` is the number of the first entry of the
/// outermost folder; the entries count from 1.
pub fn write(entries: &[Entry<'_>], first: u32) -> Result<Vec<u8>, Error> {
    // The small streams, piece after piece, and which piece follows which.
    let mut pieces: Vec<u8> = Vec::new();
    let mut next_piece: Vec<u32> = Vec::new();
    let mut sectors: Vec<u8> = Vec::new();
    let mut table: Vec<u32> = Vec::new();
    let chain = |table: &mut Vec<u32>, n: usize| -> u32 {
        if n == 0 {
            return END;
        }
        let start = table.len() as u32;
        table.extend((1..n as u32).map(|i| start + i));
        table.push(END);
        start
    };
    let mut places: Vec<(u32, u64)> = Vec::new();
    let total: usize = entries.iter().filter_map(|e| e.data).map(<[u8]>::len).sum();
    if total > 2_000_000_000 {
        return Err(Error::TooLarge);
    }
    sectors.reserve(total + total / 100 + 64 * SECTOR);
    for e in entries {
        let Some(data) = e.data else {
            places.push((0, 0));
            continue;
        };
        let start = if data.len() < SMALL {
            pieces.extend_from_slice(data);
            pieces.resize(pieces.len().next_multiple_of(PIECE), 0);
            chain(&mut next_piece, data.len().div_ceil(PIECE))
        } else {
            sectors.extend_from_slice(data);
            sectors.resize(sectors.len().next_multiple_of(SECTOR), 0);
            chain(&mut table, data.len().div_ceil(SECTOR))
        };
        places.push((start, data.len() as u64));
    }
    let pieces_size = pieces.len() as u64;
    sectors.extend_from_slice(&pieces);
    sectors.resize(sectors.len().next_multiple_of(SECTOR), 0);
    let pieces_start = chain(&mut table, pieces.len().div_ceil(SECTOR));
    let piece_sectors = (next_piece.len() * 4).div_ceil(SECTOR);
    let piece_table = chain(&mut table, piece_sectors);
    let mut bytes: Vec<u8> = next_piece.iter().flat_map(|n| n.to_le_bytes()).collect();
    bytes.resize(piece_sectors * SECTOR, 0xff);
    sectors.extend_from_slice(&bytes);

    // The list of entries.
    let mut list = Vec::new();
    let root = Entry {
        name: "Root Entry",
        data: None,
        left: None,
        right: None,
        child: Some(first),
        red: false,
    };
    let all = std::iter::once((&root, (pieces_start, pieces_size)))
        .chain(entries.iter().zip(places.iter().copied()));
    for (i, (e, (start, size))) in all.enumerate() {
        let mut b = [0u8; 128];
        let name: Vec<u16> = e.name.encode_utf16().collect();
        debug_assert!(name.len() < 32);
        for (k, u) in name.iter().enumerate() {
            b[2 * k..2 * k + 2].copy_from_slice(&u.to_le_bytes());
        }
        b[64..66].copy_from_slice(&((name.len() as u16 + 1) * 2).to_le_bytes());
        b[66] = match (i, e.data) {
            (0, _) => 5,
            (_, None) => 1,
            (_, Some(_)) => 2,
        };
        b[67] = u8::from(!e.red);
        put(&mut b, 68, e.left.unwrap_or(NONE));
        put(&mut b, 72, e.right.unwrap_or(NONE));
        put(&mut b, 76, e.child.unwrap_or(NONE));
        put(&mut b, 116, start);
        b[120..128].copy_from_slice(&size.to_le_bytes());
        list.extend_from_slice(&b);
    }
    while list.len() % SECTOR != 0 {
        let mut b = [0u8; 128];
        for at in [68, 72, 76] {
            put(&mut b, at, NONE);
        }
        list.extend_from_slice(&b);
    }
    let list_start = chain(&mut table, list.len() / SECTOR);
    sectors.extend_from_slice(&list);

    // The table names its own sectors as well, and those that list them.
    let per = SECTOR / 4;
    let (mut own, mut lists) = (0usize, 0usize);
    loop {
        let need = (table.len() + own + lists).div_ceil(per);
        let more = need.saturating_sub(IN_HEADER).div_ceil(per - 1);
        if (need, more) == (own, lists) {
            break;
        }
        (own, lists) = (need, more);
    }
    let own_start = table.len() as u32;
    let lists_start = own_start + own as u32;
    table.extend(std::iter::repeat_n(FAT, own));
    table.extend(std::iter::repeat_n(DIFAT, lists));
    table.resize(own * per, FREE);
    for n in &table {
        sectors.extend_from_slice(&n.to_le_bytes());
    }
    let mut names = own_start..lists_start;
    let mut head = vec![0u8; SECTOR];
    for at in (76..SECTOR).step_by(4) {
        put(&mut head, at, names.next().unwrap_or(FREE));
    }
    for i in 0..lists {
        for _ in 0..per - 1 {
            sectors.extend_from_slice(&names.next().unwrap_or(FREE).to_le_bytes());
        }
        let next = if i + 1 < lists {
            lists_start + i as u32 + 1
        } else {
            END
        };
        sectors.extend_from_slice(&next.to_le_bytes());
    }
    head[..8].copy_from_slice(&MAGIC);
    // Versions, the order of bytes, the sizes of sectors and pieces.
    head[24..34].copy_from_slice(&[0x3e, 0, 3, 0, 0xfe, 0xff, 9, 0, 6, 0]);
    put(&mut head, 44, own as u32);
    put(&mut head, 48, list_start);
    put(&mut head, 56, SMALL as u32);
    put(&mut head, 60, piece_table);
    put(&mut head, 64, piece_sectors as u32);
    put(&mut head, 68, if lists > 0 { lists_start } else { END });
    put(&mut head, 72, lists as u32);
    head.extend_from_slice(&sectors);
    Ok(head)
}

/// A container that is read.
pub struct Container<'a> {
    file: &'a [u8],
    sector: usize,
    table: Vec<u32>,
    piece_table: Vec<u32>,
    pieces: Vec<u8>,
    /// Name, first sector and size of each stream.
    streams: Vec<(String, u32, u64)>,
}

fn damaged(what: &str) -> Error {
    Error::Damaged(what.to_owned())
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let b = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(b.try_into().ok()?))
}

fn numbers(b: &[u8]) -> impl Iterator<Item = u32> {
    b.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b))
}

impl<'a> Container<'a> {
    /// Reads the tables and the list of entries.
    pub fn open(file: &'a [u8]) -> Result<Self, Error> {
        let short = || damaged("the container ends too early");
        if !is_container(file) || file.len() < SECTOR {
            return Err(Error::NotLocked);
        }
        let version = u16::from_le_bytes([file[26], file[27]]);
        let shift = u16::from_le_bytes([file[30], file[31]]);
        let sector = match (version, shift) {
            (3, 9) => 512,
            (4, 12) => 4096,
            _ => return Err(damaged("the container has an unknown form")),
        };
        let head = |at: usize| u32_at(file, at).ok_or_else(short);
        let mut out = Self {
            file,
            sector,
            table: Vec::new(),
            piece_table: Vec::new(),
            pieces: Vec::new(),
            streams: Vec::new(),
        };
        // A file cannot need more than it has.
        let count = file.len() / sector;
        let mut own: Vec<u32> = Vec::new();
        for i in 0..IN_HEADER {
            own.push(head(76 + 4 * i)?);
        }
        let mut next = head(68)?;
        let mut lists = 0;
        while next < DIFAT {
            lists += 1;
            if lists > count {
                return Err(damaged("the container goes round in a circle"));
            }
            let s = out.sector_at(next)?;
            for i in 0..sector / 4 - 1 {
                own.push(u32_at(s, 4 * i).ok_or_else(short)?);
            }
            next = u32_at(s, sector - 4).ok_or_else(short)?;
        }
        let own: Vec<u32> = own.into_iter().filter(|n| *n < DIFAT).collect();
        if own.len() > count {
            return Err(damaged("the container names too many sectors"));
        }
        for n in own {
            let s = out.sector_at(n)?;
            out.table.extend(numbers(s));
        }
        let list = out.chain(head(48)?, u64::MAX)?;
        let small = out.chain(head(60)?, u64::MAX)?;
        out.piece_table = numbers(&small).collect();
        for (i, b) in list.as_chunks::<128>().0.iter().enumerate() {
            let length = usize::from(u16::from_le_bytes([b[64], b[65]]));
            let name: Vec<u16> = b[..length.saturating_sub(2).min(62)]
                .as_chunks()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            let start = u32_at(b, 116).ok_or_else(short)?;
            let mut size = u64::from(u32_at(b, 120).ok_or_else(short)?);
            if version == 4 {
                size |= u64::from(u32_at(b, 124).ok_or_else(short)?) << 32;
            }
            if i == 0 {
                out.pieces = out.chain(start, size)?;
            } else if b[66] == 2 {
                out.streams
                    .push((String::from_utf16_lossy(&name), start, size));
            }
        }
        Ok(out)
    }

    fn sector_at(&self, n: u32) -> Result<&'a [u8], Error> {
        let at = (n as usize)
            .checked_add(1)
            .and_then(|n| n.checked_mul(self.sector));
        at.and_then(|at| self.file.get(at..at.checked_add(self.sector)?))
            .ok_or_else(|| damaged("the container points outside itself"))
    }

    /// The sectors from one on, up to a size.
    fn chain(&self, start: u32, size: u64) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let mut n = start;
        while n < DIFAT && (out.len() as u64) < size {
            // Each sector stands in one place only.
            if out.len() >= self.file.len() {
                return Err(damaged("the container goes round in a circle"));
            }
            out.extend_from_slice(self.sector_at(n)?);
            n = *self
                .table
                .get(n as usize)
                .ok_or_else(|| damaged("the container points outside itself"))?;
        }
        if size != u64::MAX {
            if (out.len() as u64) < size {
                return Err(damaged("a part of the container is cut off"));
            }
            out.truncate(size as usize);
        }
        Ok(out)
    }

    /// The content of a stream by its name.
    pub fn stream(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some((_, start, size)) = self.streams.iter().find(|s| s.0 == name) else {
            return Ok(None);
        };
        if *size >= SMALL as u64 {
            return self.chain(*start, *size).map(Some);
        }
        let mut out = Vec::new();
        let mut n = *start;
        while (out.len() as u64) < *size {
            let piece = (n as usize)
                .checked_mul(PIECE)
                .and_then(|at| self.pieces.get(at..at.checked_add(PIECE)?));
            let next = self.piece_table.get(n as usize);
            let (Some(piece), Some(next)) = (piece, next) else {
                return Err(damaged("a part of the container is cut off"));
            };
            out.extend_from_slice(piece);
            n = *next;
        }
        out.truncate(*size as usize);
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read() {
        // Small and large streams; the last needs tables of tables.
        for size in [0, 1, 64, 4095, 4096, 4097, 70_000, 9_000_000] {
            let big: Vec<u8> = (0..size).map(|i| (i * 7 % 251) as u8).collect();
            let entries = [
                Entry {
                    name: "A",
                    data: Some(b"small"),
                    left: None,
                    right: None,
                    child: None,
                    red: true,
                },
                Entry {
                    name: "Big",
                    data: Some(&big),
                    left: Some(1),
                    right: None,
                    child: None,
                    red: false,
                },
            ];
            let file = write(&entries, 2).expect("a container");
            assert_eq!(file.len() % SECTOR, 0);
            let c = Container::open(&file).expect("read");
            assert_eq!(c.stream("A").expect("A").as_deref(), Some(&b"small"[..]));
            assert!(
                c.stream("Big").expect("Big").as_deref() == Some(&big[..]),
                "{size}"
            );
            assert_eq!(c.stream("C").expect("none"), None);
        }
    }

    #[test]
    fn broken_containers_are_turned_down() {
        let data = vec![7u8; 20_000];
        let entries = [
            Entry {
                name: "A",
                data: Some(b"small"),
                left: None,
                right: None,
                child: None,
                red: true,
            },
            Entry {
                name: "Big",
                data: Some(&data),
                left: Some(1),
                right: None,
                child: None,
                red: false,
            },
        ];
        let file = write(&entries, 2).expect("a container");
        let mut seed = 1u32;
        for round in 0..20_000 {
            let mut f = file.clone();
            for _ in 0..1 + round % 4 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                // The header and the tables at the end are what counts.
                let span = if seed & 1 == 0 {
                    0..512
                } else {
                    f.len() - 2048..f.len()
                };
                let at = span.start + (seed >> 8) as usize % span.len();
                f[at] = [0, 1, 0xff, 0xfe, (seed >> 3) as u8][(seed >> 28) as usize % 5];
            }
            if round % 10 == 0 {
                f.truncate((seed >> 6) as usize % f.len());
            }
            if let Ok(c) = Container::open(&f) {
                let _ = c.stream("A");
                let _ = c.stream("Big");
            }
        }
    }
}
