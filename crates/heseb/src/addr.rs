//! Cell addresses and ranges in the A1 notation.

use std::fmt::{self, Write as _};

/// The number of rows of a sheet.
pub const MAX_ROWS: u32 = 1_048_576;
/// The number of columns of a sheet.
pub const MAX_COLS: u32 = 16_384;

/// A cell, counted from zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct CellRef {
    /// The row; 0 is row 1.
    pub row: u32,
    /// The column; 0 is column A.
    pub col: u32,
}

impl CellRef {
    /// A cell from a row and a column counted from zero.
    pub const fn new(row: u32, col: u32) -> Self {
        Self { row, col }
    }

    /// Reads `B7` or `$B$7`.
    pub fn parse(s: &str) -> Option<Self> {
        let (cell, rest) = parse_cell_prefix(s)?;
        rest.is_empty().then_some(cell.0)
    }
}

impl fmt::Display for CellRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", col_name(self.col), self.row + 1)
    }
}

/// A rectangle of cells, both corners included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Range {
    /// The first row.
    pub r1: u32,
    /// The first column.
    pub c1: u32,
    /// The last row.
    pub r2: u32,
    /// The last column.
    pub c2: u32,
}

impl Range {
    /// A range from two corners in any order.
    pub fn new(a: CellRef, b: CellRef) -> Self {
        Self {
            r1: a.row.min(b.row),
            c1: a.col.min(b.col),
            r2: a.row.max(b.row),
            c2: a.col.max(b.col),
        }
    }

    /// The range of one cell.
    pub const fn cell(c: CellRef) -> Self {
        Self {
            r1: c.row,
            c1: c.col,
            r2: c.row,
            c2: c.col,
        }
    }

    /// Reads `A1`, `A1:C5`, `B:D` or `2:7`, with or without `$`.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        match s.split_once(':') {
            None => CellRef::parse(s).map(Self::cell),
            Some((a, b)) => {
                if let (Some(a), Some(b)) = (CellRef::parse(a), CellRef::parse(b)) {
                    return Some(Self::new(a, b));
                }
                if let (Some(a), Some(b)) = (parse_col(a), parse_col(b)) {
                    return Some(Self {
                        r1: 0,
                        c1: a.min(b),
                        r2: MAX_ROWS - 1,
                        c2: a.max(b),
                    });
                }
                if let (Some(a), Some(b)) = (parse_row(a), parse_row(b)) {
                    return Some(Self {
                        r1: a.min(b),
                        c1: 0,
                        r2: a.max(b),
                        c2: MAX_COLS - 1,
                    });
                }
                None
            }
        }
    }

    /// The number of rows.
    pub const fn rows(&self) -> u32 {
        self.r2 - self.r1 + 1
    }

    /// The number of columns.
    pub const fn cols(&self) -> u32 {
        self.c2 - self.c1 + 1
    }

    /// The number of cells.
    pub const fn area(&self) -> u64 {
        self.rows() as u64 * self.cols() as u64
    }

    /// The top left cell.
    pub const fn first(&self) -> CellRef {
        CellRef::new(self.r1, self.c1)
    }

    /// The bottom right cell.
    pub const fn last(&self) -> CellRef {
        CellRef::new(self.r2, self.c2)
    }

    /// Whether the cell lies in the range.
    pub const fn contains(&self, c: CellRef) -> bool {
        c.row >= self.r1 && c.row <= self.r2 && c.col >= self.c1 && c.col <= self.c2
    }

    /// Whether the two ranges share a cell.
    pub const fn overlaps(&self, o: &Self) -> bool {
        self.r1 <= o.r2 && o.r1 <= self.r2 && self.c1 <= o.c2 && o.c1 <= self.c2
    }

    /// The cells both ranges share.
    pub fn intersect(&self, o: &Self) -> Option<Self> {
        self.overlaps(o).then(|| Self {
            r1: self.r1.max(o.r1),
            c1: self.c1.max(o.c1),
            r2: self.r2.min(o.r2),
            c2: self.c2.min(o.c2),
        })
    }

    /// The range written with `$` on every part, as defined names need it.
    pub fn absolute(&self) -> String {
        let mut s = String::new();
        let _ = write!(s, "${}${}", col_name(self.c1), self.r1 + 1);
        if self.r1 != self.r2 || self.c1 != self.c2 {
            let _ = write!(s, ":${}${}", col_name(self.c2), self.r2 + 1);
        }
        s
    }
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.r1 == self.r2 && self.c1 == self.c2 {
            write!(f, "{}", self.first())
        } else {
            write!(f, "{}:{}", self.first(), self.last())
        }
    }
}

/// The letters of a column: 0 is `A`, 26 is `AA`.
pub fn col_name(mut col: u32) -> String {
    let mut buf = [0u8; 8];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'A' + (col % 26) as u8;
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    String::from_utf8_lossy(&buf[i..]).into_owned()
}

/// Reads column letters such as `AB` or `$AB`.
pub fn parse_col(s: &str) -> Option<u32> {
    let s = s.strip_prefix('$').unwrap_or(s);
    if s.is_empty() || s.len() > 3 {
        return None;
    }
    let mut n: u32 = 0;
    for b in s.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        n = n * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1;
    }
    (n <= MAX_COLS).then(|| n - 1)
}

/// Reads a row number such as `12` or `$12`.
pub fn parse_row(s: &str) -> Option<u32> {
    let s = s.strip_prefix('$').unwrap_or(s);
    if s.is_empty() || s.len() > 7 || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = s.parse().ok()?;
    (1..=MAX_ROWS).contains(&n).then(|| n - 1)
}

/// Reads a cell at the start of `s`. Returns the cell, whether the column and
/// the row are absolute, and the rest of the text.
pub fn parse_cell_prefix(s: &str) -> Option<((CellRef, bool, bool), &str)> {
    let b = s.as_bytes();
    let mut i = 0;
    let abs_col = b.first() == Some(&b'$');
    if abs_col {
        i += 1;
    }
    let cs = i;
    while i < b.len() && b[i].is_ascii_alphabetic() {
        i += 1;
    }
    if i == cs || i - cs > 3 {
        return None;
    }
    let col = parse_col(&s[cs..i])?;
    let abs_row = b.get(i) == Some(&b'$');
    if abs_row {
        i += 1;
    }
    let rs = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let row = parse_row(&s[rs..i])?;
    Some(((CellRef::new(row, col), abs_col, abs_row), &s[i..]))
}

/// Whether a sheet name must be quoted in a formula.
pub fn sheet_needs_quotes(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return true;
    };
    if !(first.is_alphabetic() || first == '_') {
        return true;
    }
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
    {
        return true;
    }
    // Names that read as a cell (`A1`, `R1C1`) or as a boolean need quotes.
    if parse_cell_prefix(name).is_some_and(|(_, rest)| rest.is_empty()) {
        return true;
    }
    let upper = name.to_ascii_uppercase();
    upper == "TRUE" || upper == "FALSE" || looks_like_r1c1(&upper)
}

fn looks_like_r1c1(upper: &str) -> bool {
    let rest = match upper.strip_prefix('R') {
        Some(r) => r.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => {
            return upper
                .strip_prefix('C')
                .is_some_and(|r| r.bytes().all(|b| b.is_ascii_digit()));
        }
    };
    rest.is_empty()
        || rest
            .strip_prefix('C')
            .is_some_and(|r| r.bytes().all(|b| b.is_ascii_digit()))
}

/// A sheet name as it is written in front of a `!` in a formula.
pub fn quote_sheet(name: &str) -> String {
    if sheet_needs_quotes(name) {
        format!("'{}'", name.replace('\'', "''"))
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_round_trip() {
        for (n, s) in [
            (0, "A"),
            (25, "Z"),
            (26, "AA"),
            (701, "ZZ"),
            (702, "AAA"),
            (16383, "XFD"),
        ] {
            assert_eq!(col_name(n), s);
            assert_eq!(parse_col(s), Some(n));
        }
        assert_eq!(parse_col("XFE"), None);
        assert_eq!(parse_col(""), None);
    }

    #[test]
    fn cells_and_ranges() {
        assert_eq!(CellRef::parse("B7"), Some(CellRef::new(6, 1)));
        assert_eq!(CellRef::parse("$b$7"), Some(CellRef::new(6, 1)));
        assert_eq!(CellRef::parse("B0"), None);
        assert_eq!(CellRef::parse("B1048577"), None);
        assert_eq!(
            CellRef::parse("XFD1048576"),
            Some(CellRef::new(MAX_ROWS - 1, MAX_COLS - 1))
        );
        let r = Range::parse("C5:A1").unwrap();
        assert_eq!(r.to_string(), "A1:C5");
        assert_eq!(Range::parse("B:D").unwrap().cols(), 3);
        assert_eq!(Range::parse("2:7").unwrap().rows(), 6);
        assert_eq!(Range::parse("A1:"), None);
        assert_eq!(r.absolute(), "$A$1:$C$5");
    }

    #[test]
    fn sheet_quotes() {
        assert_eq!(quote_sheet("Budget"), "Budget");
        assert_eq!(quote_sheet("My Sheet"), "'My Sheet'");
        assert_eq!(quote_sheet("It's"), "'It''s'");
        assert_eq!(quote_sheet("A1"), "'A1'");
        assert_eq!(quote_sheet("2026"), "'2026'");
    }
}
