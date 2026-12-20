//! What charts keep of the cells they draw.
//!
//! A chart names its cells and has a copy of what stands in them. Excel
//! reads the cells again when it opens the file; other programs and
//! previews show the copy. It is written here as Excel writes it: what is
//! hidden is left out unless the chart shows it, labels are texts as the
//! cells show them, and labels that are all numbers stay numbers.

use std::collections::BTreeMap;

use crate::addr::Range;
use crate::build::value_text;
use crate::edit::patch::{coded, number_text};
use crate::formula::Value;
use crate::formula::ast::{BinOp, Expr, SheetRef};
use crate::formula::parse::parse_stored;
use crate::numfmt::{Locale, as_stored};
use crate::xml::{Reader, Token, XmlError, attr, escape_attr, escape_text, local, unescape};

/// The most cells read for the charts of a workbook.
const MAX_CELLS: u64 = 4_000_000;
/// The most bytes all copies may have together.
const MAX_BYTES: usize = 128 << 20;

/// What a cell shows.
pub(crate) struct Shown {
    /// Its value; `None` if nobody knows it, as that of a formula left to
    /// Excel.
    pub(crate) value: Option<Value>,
    /// Its number format. `None` for one that depends on the language of
    /// the reader.
    pub(crate) code: Option<String>,
    /// Whether it may show something else than before.
    pub(crate) touched: bool,
}

/// The cells charts read.
pub(crate) trait Cells {
    /// The index of a sheet.
    fn sheet(&mut self, name: &str) -> Option<usize>;
    /// What a defined name stands for, as stored.
    fn name(&mut self, name: &str, sheet: Option<usize>) -> Option<String>;
    /// What a cell shows.
    fn cell(&mut self, sheet: usize, row: u32, col: u32) -> Result<Shown, String>;
    /// Whether a row is hidden.
    fn row_hidden(&mut self, sheet: usize, row: u32) -> Result<bool, String>;
    /// Whether a column is hidden.
    fn col_hidden(&mut self, sheet: usize, col: u32) -> Result<bool, String>;
}

/// Writes the copies in charts anew.
pub(crate) struct Caches<'a> {
    pub(crate) cells: &'a mut dyn Cells,
    pub(crate) locale: &'a Locale,
    /// Whether a copy is written also if it says the same as the cells.
    pub(crate) all: bool,
    /// Whether days are counted from 1904.
    pub(crate) from_1904: bool,
    read: u64,
    bytes: usize,
}

/// The kinds of copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Numbers,
    Texts,
    Levels,
}

impl Kind {
    const fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Numbers => ("numRef", "numCache"),
            Self::Texts => ("strRef", "strCache"),
            Self::Levels => ("multiLvlStrRef", "multiLvlStrCache"),
        }
    }
}

/// A reference to cells as it stands in a chart.
#[derive(Default)]
struct Old {
    /// The formula as written in the file.
    formula: String,
    /// The number of points the copy says it has.
    count: Option<usize>,
    /// The points by place, level after level.
    levels: Vec<BTreeMap<usize, String>>,
    /// The format of the copy.
    code: Option<String>,
    /// What else it holds, as written.
    more: String,
}

/// A point of a copy: what it says, and a number format of its own.
type Point = (String, Option<String>);

fn same_number(a: &str, b: &str) -> bool {
    a == b
        || matches!((a.trim().parse::<f64>(), b.trim().parse::<f64>()),
            (Ok(a), Ok(b)) if a == b || (a - b).abs() <= 1e-14 * a.abs().max(b.abs()))
}

/// A format code without the marks that programs write in one way or
/// another.
fn bare(code: &str) -> String {
    let kept = code.chars().filter(|c| !matches!(c, '\\' | '"'));
    kept.collect::<String>().to_lowercase()
}

/// Reads what stands inside a reference whose start tag was just read, and
/// gives the place after it.
fn old(r: &mut Reader<'_>, text: &str) -> Result<(Old, usize), XmlError> {
    let depth = r.depth();
    let mut out = Old::default();
    let mut index = 0;
    while let Some((t, span)) = r.next_token()? {
        match t {
            Token::Start { name, attrs, empty } => match local(name) {
                "f" if !empty => out.formula = r.text()?,
                "ptCount" => {
                    let n = attr(attrs, "val").and_then(|v| v.trim().parse().ok());
                    out.count = out.count.or(n);
                }
                "formatCode" if !empty => out.code = Some(r.text()?),
                "lvl" => out.levels.push(BTreeMap::new()),
                "pt" => {
                    let n = attr(attrs, "idx").and_then(|v| v.trim().parse().ok());
                    index = n.unwrap_or(index);
                }
                "v" => {
                    let v = if empty { String::new() } else { r.text()? };
                    if out.levels.is_empty() {
                        out.levels.push(BTreeMap::new());
                    }
                    if let Some(l) = out.levels.last_mut() {
                        l.insert(index, v);
                    }
                }
                "extLst" if !empty && r.depth() == depth + 1 => {
                    let end = r.skip_element()?.1;
                    out.more.push_str(&text[span.start..end]);
                }
                _ => {}
            },
            Token::End { .. } if r.depth() < depth => return Ok((out, span.end)),
            _ => {}
        }
    }
    Ok((out, text.len()))
}

impl<'a> Caches<'a> {
    pub(crate) fn new(cells: &'a mut dyn Cells, locale: &'a Locale, all: bool) -> Self {
        Self {
            cells,
            locale,
            all,
            from_1904: false,
            read: 0,
            bytes: 0,
        }
    }

    /// The cells a formula of a chart names. `None` if it does more than
    /// naming cells.
    fn areas(&mut self, formula: &str) -> Option<Vec<(usize, Range)>> {
        let mut out = Vec::new();
        let mut waiting = vec![(formula.trim().to_owned(), 0)];
        while let Some((f, depth)) = waiting.pop() {
            let f = f.strip_prefix('=').unwrap_or(&f);
            // A name of the workbook itself.
            let f = f.strip_prefix("[0]!").unwrap_or(f);
            if let Some((sheet, range)) = self.named_by_sheet(f) {
                let says = self.cells.name(range, sheet)?;
                if depth > 8 {
                    return None;
                }
                waiting.push((says, depth + 1));
                continue;
            }
            let e = parse_stored(f).ok()?;
            let mut open = vec![e.unparen()];
            while let Some(e) = open.pop() {
                match e {
                    Expr::Binary(BinOp::Union, a, b) => {
                        open.push(b.unparen());
                        open.push(a.unparen());
                    }
                    Expr::Ref(r) => {
                        let Some(SheetRef::One(s)) = &r.sheet else {
                            return None;
                        };
                        out.push((self.cells.sheet(s)?, r.area.range));
                    }
                    _ => return None,
                }
                if out.len() > 1000 {
                    return None;
                }
            }
        }
        Some(out)
    }

    /// The sheet and the name in `Sheet!Name` or `Name`.
    fn named_by_sheet<'f>(&mut self, f: &'f str) -> Option<(Option<usize>, &'f str)> {
        let (sheet, name) = match f.rsplit_once('!') {
            Some((s, n)) => (Some(s), n),
            None => (None, f),
        };
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?');
        if name.is_empty() || !name.chars().all(word) || Range::parse(name).is_some() {
            return None;
        }
        let sheet = match sheet {
            Some(s) => {
                let s = s.strip_prefix('\'').and_then(|s| s.strip_suffix('\''));
                let s = s.map_or_else(
                    || f.rsplit_once('!').map_or("", |x| x.0).to_owned(),
                    |s| s.replace("''", "'"),
                );
                // Or the name of the workbook itself.
                self.cells.sheet(&s)
            }
            None => None,
        };
        Some((sheet, name))
    }

    /// The places of the cells that count, by row and column.
    fn places(
        &mut self,
        sheet: usize,
        r: Range,
        hidden: bool,
    ) -> Result<Option<(Vec<u32>, Vec<u32>)>, String> {
        self.read = self.read.saturating_add(r.area());
        if self.read > MAX_CELLS {
            return Ok(None);
        }
        let (mut rows, mut cols) = (Vec::new(), Vec::new());
        for row in r.r1..=r.r2 {
            if hidden || !self.cells.row_hidden(sheet, row)? {
                rows.push(row);
            }
        }
        for col in r.c1..=r.c2 {
            if hidden || !self.cells.col_hidden(sheet, col)? {
                cols.push(col);
            }
        }
        Ok(Some((rows, cols)))
    }

    fn label(&self, c: &Shown) -> Option<String> {
        let v = c.value.as_ref()?;
        let text = match v {
            Value::Empty => return None,
            Value::Text(t) => t.to_string(),
            v => {
                let code = c.code.as_deref().unwrap_or("General");
                value_text(v, code, self.locale, self.from_1904)
            }
        };
        (!text.is_empty()).then_some(text)
    }

    /// A reference with its copy written anew; `None` if it can stay.
    fn anew(
        &mut self,
        p: &str,
        was: Kind,
        old: &Old,
        free: bool,
        hidden: bool,
    ) -> Result<Option<String>, String> {
        let Some(areas) = self.areas(&old.formula) else {
            return Ok(None);
        };
        let mut cells: Vec<Shown> = Vec::new();
        let mut shape = (0, 0);
        for (sheet, r) in &areas {
            let Some((rows, cols)) = self.places(*sheet, *r, hidden)? else {
                return Ok(None);
            };
            shape = (rows.len(), cols.len());
            for row in &rows {
                for col in &cols {
                    cells.push(self.cells.cell(*sheet, *row, *col)?);
                }
            }
        }
        let kind = match was {
            Kind::Levels if areas.len() == 1 && shape.0 > 0 && shape.1 > 0 => Kind::Levels,
            Kind::Levels => return Ok(None),
            was if !free => was,
            was => {
                let mut full = (cells.iter())
                    .filter(|c| !matches!(c.value, None | Some(Value::Empty)))
                    .peekable();
                match full.peek() {
                    None => was,
                    Some(_) => match full.all(|c| matches!(c.value, Some(Value::Num(_)))) {
                        true => Kind::Numbers,
                        false => Kind::Texts,
                    },
                }
            }
        };
        let mut levels: Vec<BTreeMap<usize, Point>> = Vec::new();
        let mut count = cells.len();
        let mut code = None;
        match kind {
            Kind::Numbers => {
                let mut points = BTreeMap::new();
                let mut first: Option<&str> = None;
                for (i, c) in cells.iter().enumerate() {
                    let text = match &c.value {
                        None | Some(Value::Empty) => continue,
                        Some(Value::Num(n)) => number_text(*n),
                        Some(Value::Bool(b)) => u8::from(*b).to_string(),
                        Some(Value::Err(k)) => k.stored().to_owned(),
                        Some(_) => "0".to_owned(),
                    };
                    let own = c.code.as_deref();
                    let first = *first.get_or_insert(own.unwrap_or("General"));
                    let own = own.filter(|o| *o != first).map(str::to_owned);
                    points.insert(i, (text, own));
                }
                code = first.map(str::to_owned);
                let sure = cells
                    .iter()
                    .find(|c| !matches!(c.value, None | Some(Value::Empty)));
                if sure.is_some_and(|c| c.code.is_none()) {
                    code = old.code.clone();
                }
                levels.push(points);
            }
            Kind::Texts => {
                let labels = cells.iter().map(|c| self.label(c));
                let points: BTreeMap<_, _> = (labels.enumerate())
                    .filter_map(|(i, l)| Some((i, (l?, None))))
                    .collect();
                // Empty cells at the end do not count for labels.
                count = points.last_key_value().map_or(0, |l| l.0 + 1);
                levels.push(points);
            }
            Kind::Levels => {
                let (rows, cols) = shape;
                let by_cols = match old.levels.len() {
                    0 => cols <= rows,
                    n if n == cols => true,
                    n if n == rows => false,
                    _ => cols <= rows,
                };
                count = if by_cols { rows } else { cols };
                let depth = if by_cols { cols } else { rows };
                // The innermost stands first.
                for level in (0..depth).rev() {
                    let points = (0..count).filter_map(|i| {
                        let at = if by_cols {
                            i * cols + level
                        } else {
                            level * cols + i
                        };
                        Some((i, (self.label(&cells[at])?, None)))
                    });
                    levels.push(points.collect());
                }
            }
        }
        if !self.all && self.says_the_same(kind, was, old, &levels, count, &cells, code.as_deref())
        {
            return Ok(None);
        }
        let (outer, inner) = kind.names();
        let mut out = format!(
            "<{p}{outer}><{p}f>{}</{p}f><{p}{inner}>",
            escape_text(&old.formula)
        );
        if kind == Kind::Numbers {
            let code = as_stored(code.as_deref().unwrap_or("General"));
            let code = escape_text(&code);
            out.push_str(&format!("<{p}formatCode>{code}</{p}formatCode>"));
        }
        out.push_str(&format!("<{p}ptCount val=\"{count}\"/>"));
        for points in &levels {
            if kind == Kind::Levels {
                out.push_str(&format!("<{p}lvl>"));
            }
            for (i, (text, own)) in points {
                let own = own.as_ref().map(|c| as_stored(c));
                let own = own.map(|c| format!(" formatCode=\"{}\"", escape_attr(&c)));
                out.push_str(&format!(
                    "<{p}pt idx=\"{i}\"{}><{p}v>{}</{p}v></{p}pt>",
                    own.unwrap_or_default(),
                    escape_text(&coded(text))
                ));
            }
            if kind == Kind::Levels {
                out.push_str(&format!("</{p}lvl>"));
            }
        }
        out.push_str(&format!("</{p}{inner}>{}</{p}{outer}>", old.more));
        self.bytes += out.len();
        if self.bytes > MAX_BYTES {
            return Err("the charts of the workbook draw too many cells".into());
        }
        Ok(Some(out))
    }

    /// Whether the copy there was says what the cells say. Programs show
    /// numbers in labels in their own language: such a difference counts
    /// only if the cell was changed.
    #[allow(clippy::too_many_arguments)]
    fn says_the_same(
        &self,
        kind: Kind,
        was: Kind,
        old: &Old,
        new: &[BTreeMap<usize, Point>],
        count: usize,
        cells: &[Shown],
        code: Option<&str>,
    ) -> bool {
        let touched = cells.iter().any(|c| c.touched);
        if kind != was && touched {
            return false;
        }
        if kind != was {
            return true;
        }
        let full = old.levels.iter().any(|l| !l.is_empty());
        if old.count.is_some_and(|c| c != count) && (full || touched) && kind != Kind::Texts {
            return false;
        }
        if old.levels.len() > new.len() {
            return false;
        }
        let none = BTreeMap::new();
        for (li, level) in new.iter().enumerate() {
            let before = old.levels.get(li).unwrap_or(&none);
            let gone = before
                .iter()
                .any(|(i, v)| !v.is_empty() && !level.contains_key(i));
            if gone {
                return false;
            }
            for (i, (text, _)) in level {
                // In a copy of levels it is not looked which cell it is.
                let cell = cells.get(*i).filter(|_| kind != Kind::Levels);
                let plain = cell.is_some_and(|c| matches!(c.value, Some(Value::Text(_))));
                match before.get(i) {
                    Some(o) if kind == Kind::Numbers && same_number(o, text) => {}
                    Some(o) if o == text => {}
                    Some(_) if kind == Kind::Texts && !plain => {
                        if cell.is_some_and(|c| c.touched) {
                            return false;
                        }
                    }
                    Some(_) if kind == Kind::Levels && !touched => {}
                    _ => return false,
                }
            }
        }
        // A new number format.
        let other = match (code, &old.code) {
            (Some(new), Some(old)) => bare(new) != bare(old),
            _ => false,
        };
        !(kind == Kind::Numbers && touched && other)
    }

    /// The text of a chart with the copies of its cells written anew;
    /// `None` if they may stay. `part` is for messages.
    pub(crate) fn chart(&mut self, xml: &str, part: &str) -> Result<Option<String>, String> {
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        // What is hidden is drawn unless the chart says otherwise.
        let mut hidden = true;
        let mut r = Reader::new(xml);
        while let Some((t, _)) = r.next_token().map_err(bad)? {
            if let Token::Start { name, attrs, .. } = t {
                if local(name) == "plotVisOnly" {
                    let v = attr(attrs, "val");
                    hidden = v.is_some_and(|v| matches!(v.trim(), "0" | "false"));
                }
            }
        }
        let mut out = String::new();
        let mut pos = 0;
        let mut around: Vec<String> = Vec::new();
        let mut r = Reader::new(xml);
        while let Some((t, span)) = r.next_token().map_err(bad)? {
            match t {
                Token::Start { name, empty, .. } => {
                    let kind = match local(name) {
                        "numRef" => Kind::Numbers,
                        "strRef" => Kind::Texts,
                        "multiLvlStrRef" => Kind::Levels,
                        other => {
                            if !empty {
                                around.push(other.to_owned());
                            }
                            continue;
                        }
                    };
                    if empty {
                        continue;
                    }
                    let prefix = name.rsplit_once(':').map_or("", |x| x.0);
                    let prefix = match prefix {
                        "" => String::new(),
                        p => format!("{p}:"),
                    };
                    let (old, end) = old(&mut r, xml).map_err(bad)?;
                    let home = around.last().map_or("", String::as_str);
                    let free = matches!(home, "cat" | "xVal");
                    // Names of series are shown also if their cells are not.
                    let hidden = hidden || home == "tx";
                    if let Some(new) = self.anew(&prefix, kind, &old, free, hidden)? {
                        out.push_str(&xml[pos..span.start]);
                        out.push_str(&new);
                        pos = end;
                    }
                }
                Token::End { .. } => {
                    around.pop();
                }
                _ => {}
            }
        }
        if pos == 0 {
            return Ok(None);
        }
        out.push_str(&xml[pos..]);
        Ok(Some(out))
    }

    /// The text of a chart of the kinds of 2016: names are written anew, and
    /// old copies of numbers and texts go, as Excel keeps none. `None` if it
    /// may stay.
    pub(crate) fn newer(&mut self, xml: &str, part: &str) -> Result<Option<String>, String> {
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        let mut out = String::new();
        let mut pos = 0;
        let mut r = Reader::new(xml);
        // Whether the cells named last may say something else than before,
        // and what the first of them shows.
        let mut other = false;
        let mut says: Option<String> = None;
        while let Some((t, span)) = r.next_token().map_err(bad)? {
            let Token::Start { name, empty, .. } = t else {
                if matches!(&t, Token::End { name } if matches!(local(name), "txData" | "strDim" | "numDim"))
                {
                    (other, says) = (false, None);
                }
                continue;
            };
            match local(name) {
                "f" if !empty => {
                    let formula = r.text().map_err(bad)?;
                    (other, says) = match self.areas(&formula) {
                        Some(areas) => self.look(&areas)?,
                        None => (true, None),
                    };
                }
                "lvl" if other => {
                    let end = if empty {
                        span.end
                    } else {
                        r.skip_element().map_err(bad)?.1
                    };
                    out.push_str(&xml[pos..span.start]);
                    pos = end;
                }
                "v" if !empty => {
                    let Some(text) = says.take() else { continue };
                    let (inner, _) = r.skip_element().map_err(bad)?;
                    if unescape(&xml[inner.clone()]) != coded(&text) {
                        out.push_str(&xml[pos..inner.start]);
                        out.push_str(&escape_text(&coded(&text)));
                        pos = inner.end;
                    }
                }
                _ => {}
            }
        }
        if pos == 0 {
            return Ok(None);
        }
        out.push_str(&xml[pos..]);
        Ok(Some(out))
    }

    /// Whether one of some cells may have changed, and what the first shows
    /// if it has.
    fn look(&mut self, areas: &[(usize, Range)]) -> Result<(bool, Option<String>), String> {
        let mut says = None;
        for (i, (sheet, r)) in areas.iter().enumerate() {
            self.read = self.read.saturating_add(r.area());
            if self.read > MAX_CELLS {
                return Ok((true, says));
            }
            for row in r.r1..=r.r2 {
                for col in r.c1..=r.c2 {
                    let c = self.cells.cell(*sheet, row, col)?;
                    if (i, row, col) == (0, r.r1, r.c1) && c.touched {
                        says = c
                            .value
                            .is_some()
                            .then(|| self.label(&c).unwrap_or_default());
                    }
                    if c.touched {
                        return Ok((true, says));
                    }
                }
            }
        }
        Ok((false, says))
    }

    /// The text of a drawing with the texts of its shapes that show a cell
    /// written anew; `None` if they may stay.
    pub(crate) fn drawing(&mut self, xml: &str, part: &str) -> Result<Option<String>, String> {
        if !xml.contains("textlink=") {
            return Ok(None);
        }
        let bad = |e: XmlError| format!("the part {part} cannot be read: {e}");
        let mut out = String::new();
        let mut pos = 0;
        let mut r = Reader::new(xml);
        // The text of the shape that is open, and how deep it stands.
        let mut shape: Option<(String, usize)> = None;
        let mut field = false;
        while let Some((t, span)) = r.next_token().map_err(bad)? {
            match t {
                Token::Start { name, attrs, empty } => match local(name) {
                    "sp" if !empty => {
                        shape = None;
                        let link = attr(attrs, "textlink").filter(|l| !l.trim().is_empty());
                        let Some(link) = link else { continue };
                        let Some(areas) = self.areas(&link) else {
                            continue;
                        };
                        let Some((sheet, range)) = areas.first().copied() else {
                            continue;
                        };
                        self.read += 1;
                        let c = self.cells.cell(sheet, range.r1, range.c1)?;
                        let same = matches!(c.value, Some(Value::Text(_)));
                        if self.all || c.touched || same || c.value.is_none() {
                            shape = Some((self.label(&c).unwrap_or_default(), r.depth()));
                        }
                    }
                    "fld" if !empty => {
                        field = attr(attrs, "type").is_some_and(|t| t == "TxLink");
                    }
                    "t" if !empty && field => {
                        let Some((text, _)) = &shape else { continue };
                        let (inner, _) = r.skip_element().map_err(bad)?;
                        if unescape(&xml[inner.clone()]) != *text {
                            out.push_str(&xml[pos..inner.start]);
                            out.push_str(&escape_text(text));
                            pos = inner.end;
                        }
                        field = false;
                        let _ = span;
                    }
                    _ => {}
                },
                Token::End { name } => {
                    if local(name) == "fld" {
                        field = false;
                    }
                    if shape.as_ref().is_some_and(|s| r.depth() < s.1) {
                        shape = None;
                    }
                }
                _ => {}
            }
        }
        if pos == 0 {
            return Ok(None);
        }
        out.push_str(&xml[pos..]);
        Ok(Some(out))
    }
}
