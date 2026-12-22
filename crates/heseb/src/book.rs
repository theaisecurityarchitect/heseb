//! An existing workbook, read.
//!
//! Only what is needed to change cells and to calculate formulas is read:
//! the sheets with their cells, the shared texts, the defined names and
//! the tables. For every cell the place in the text of its part is kept,
//! so that a change touches that cell and nothing else.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::addr::{CellRef, MAX_COLS, MAX_ROWS, Range};
use crate::package::{Package, PackageLimits, is_external, leads_away, rels_of, resolve};
use crate::xml::{Reader, Token, attr, attr_local, local};

/// The bounds for a workbook that is read.
#[derive(Debug, Clone)]
pub struct ReadLimits {
    /// The bounds of the file as a package.
    pub package: PackageLimits,
    /// The most sheets.
    pub sheets: usize,
    /// The most cells in all sheets that are read.
    pub cells: u64,
    /// The most shared texts.
    pub strings: usize,
    /// The most defined names.
    pub names: usize,
    /// The most tables.
    pub tables: usize,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            package: PackageLimits::default(),
            sheets: 1000,
            cells: 4_000_000,
            strings: 4_000_000,
            names: 50_000,
            tables: 5000,
        }
    }
}

/// What kind of file the workbook is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookKind {
    /// A workbook, `.xlsx`.
    Workbook,
    /// A template, `.xltx`.
    Template,
    /// A workbook with macros, `.xlsm`.
    Macros,
    /// A template with macros, `.xltm`.
    MacroTemplate,
}

const CT_BOOK: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const CT_TEMPLATE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml";
const CT_MACROS: &str = "application/vnd.ms-excel.sheet.macroEnabled.main+xml";
const CT_MACRO_TEMPLATE: &str = "application/vnd.ms-excel.template.macroEnabled.main+xml";

/// A sheet of the workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetEntry {
    /// The name on the tab.
    pub name: String,
    /// The part that holds it.
    pub part: String,
    /// Whether it is a sheet of cells; chart sheets and others are not.
    pub cells: bool,
    /// `visible`, `hidden` or `veryHidden`.
    pub state: String,
}

/// A defined name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookName {
    /// The name.
    pub name: String,
    /// The sheet it belongs to, as an index, or the whole workbook.
    pub scope: Option<usize>,
    /// What it stands for, as stored in the file.
    pub refers: String,
}

/// A table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookTable {
    /// The name formulas use.
    pub name: String,
    /// The sheet, as an index.
    pub sheet: usize,
    /// All its cells.
    pub range: Range,
    /// Whether it has a header row.
    pub header: bool,
    /// Whether it has a totals row.
    pub totals: bool,
    /// The names of its columns.
    pub columns: Vec<String>,
    /// The formulas of the columns that are calculated, as stored.
    pub calculated: Vec<Option<String>>,
    /// The cells of its filter, if the filter hides rows.
    pub filter: Option<Range>,
    /// The part that holds it.
    pub part: String,
}

/// A pivot table.
#[derive(Debug, Clone)]
pub struct BookPivot {
    /// The sheet it stands on.
    pub sheet: usize,
    /// The cells it may fill.
    pub place: Range,
    /// Whether Excel fills it anew when it opens the file.
    pub on_opening: bool,
    /// The part that says where its numbers come from.
    pub cache: String,
    /// Its source as the file names it: a sheet, a range, a name.
    source: Option<(Option<String>, Option<String>, Option<String>)>,
}

impl BookPivot {
    /// The cells it counts, if that can be told.
    pub fn source_in(&self, book: &Book<'_>) -> Option<(usize, Range)> {
        match self.source.as_ref()? {
            (Some(sheet), Some(range), None) => {
                Some((book.sheet_by_name(sheet)?, Range::parse(range)?))
            }
            (_, None, Some(name)) => {
                let name = name.to_lowercase();
                let t = book.tables.iter().find(|t| t.name.to_lowercase() == name)?;
                let mut range = t.range;
                if t.totals && range.r2 > range.r1 {
                    range.r2 -= 1;
                }
                Some((t.sheet, range))
            }
            _ => None,
        }
    }
}

/// A shared text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedString {
    /// The text, without formatting.
    pub text: String,
    /// The bytes of the whole `<si>` element in the part.
    pub span: (u32, u32),
}

/// How the value of a cell is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    /// A number, or nothing.
    Number,
    /// An index into the shared texts.
    Shared,
    /// A text that is the result of a formula.
    Str,
    /// A text written into the cell.
    Inline,
    /// `1` or `0` for true or false.
    Bool,
    /// An error value.
    Error,
    /// A date as text.
    Date,
}

/// What kind of formula a cell carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormulaKind {
    /// An ordinary formula.
    Normal,
    /// The formula of a group that shares it, with the cells of the group.
    SharedMaster {
        /// The number of the group.
        group: u32,
        /// The cells of the group.
        range: Option<Range>,
    },
    /// A cell that uses the formula of a group.
    SharedUse {
        /// The number of the group.
        group: u32,
    },
    /// An array formula, with the cells it fills.
    Array {
        /// The cells it fills.
        range: Option<Range>,
    },
    /// A data table, with the cells it fills; left alone.
    DataTable {
        /// The cells it fills.
        range: Option<Range>,
    },
}

/// The formula of a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaIx {
    /// Its kind.
    pub kind: FormulaKind,
    /// Its text, without a leading `=`. Empty for a cell that uses the
    /// formula of a group.
    pub text: String,
    /// The bytes of the whole `<f>` element.
    pub span: (u32, u32),
}

/// A cell and where it stands in the text of its part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellIx {
    /// The row, from 0.
    pub row: u32,
    /// The column, from 0.
    pub col: u32,
    /// The bytes of the whole `<c>` element.
    pub span: (u32, u32),
    /// The bytes of the attributes of its start tag.
    pub attrs: (u32, u32),
    /// The index of its style, if it has one.
    pub style: Option<u32>,
    /// Whether it says more about its formula, such as that the result may
    /// fill as many cells as it needs.
    pub dynamic: bool,
    /// How its value is stored.
    pub kind: CellKind,
    /// The bytes of the text of its `<v>`, as written.
    pub value: Option<(u32, u32)>,
    /// Its formula.
    pub formula: Option<Box<FormulaIx>>,
    /// The text written into it, for [`CellKind::Inline`].
    pub inline: Option<Box<str>>,
}

/// A row and where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowIx {
    /// The row, from 0.
    pub row: u32,
    /// The bytes of the whole `<row>` element.
    pub span: (u32, u32),
    /// The bytes of the attributes of its start tag.
    pub attrs: (u32, u32),
    /// Where its cells go: right after its start tag. `None` for a row
    /// written as an empty tag.
    pub inner: Option<(u32, u32)>,
    /// Its cells, as a span of indexes into [`SheetIndex::cells`].
    pub cells: (u32, u32),
    /// Whether it is hidden.
    pub hidden: bool,
}

/// Where the rows of a sheet stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetData {
    /// `<sheetData>…</sheetData>`: the bytes between the tags.
    Open(u32, u32),
    /// `<sheetData/>`: the bytes of the tag.
    Empty(u32, u32),
}

/// A sheet, with the place of every row and cell in its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetIndex {
    /// The text of the part.
    pub text: String,
    /// The prefix its elements carry, such as `x:`; usually none.
    pub prefix: String,
    /// Where the rows stand.
    pub data: SheetData,
    /// The rows, in the order of the file.
    pub rows: Vec<RowIx>,
    /// The cells, row after row.
    pub cells: Vec<CellIx>,
    /// The bytes of the value of the `ref` of `<dimension>`.
    pub dimension: Option<(u32, u32)>,
    /// The merged ranges.
    pub merges: Vec<Range>,
    /// The cells of the filter of the sheet, if the filter hides rows.
    pub filter: Option<Range>,
    /// Whether rows and cells stand in rising order, as they should.
    pub ordered: bool,
}

impl SheetIndex {
    /// A piece of the text.
    pub fn slice(&self, span: (u32, u32)) -> &str {
        &self.text[span.0 as usize..span.1 as usize]
    }

    /// The cell at a place, if the sheet has one there.
    pub fn cell(&self, row: u32, col: u32) -> Option<&CellIx> {
        if !self.ordered {
            let r = self.rows.iter().find(|r| r.row == row)?;
            return self.cells[r.cells.0 as usize..r.cells.1 as usize]
                .iter()
                .find(|c| c.col == col);
        }
        let r = &self.rows[self.rows.binary_search_by_key(&row, |r| r.row).ok()?];
        let cells = &self.cells[r.cells.0 as usize..r.cells.1 as usize];
        cells
            .binary_search_by_key(&col, |c| c.col)
            .ok()
            .map(|i| &cells[i])
    }

    /// The rows of a range that the file has. Only for a sheet in order.
    pub fn rows_in(&self, r: Range) -> &[RowIx] {
        let from = self.rows.partition_point(|x| x.row < r.r1);
        let to = self.rows.partition_point(|x| x.row <= r.r2);
        self.rows.get(from..to).unwrap_or_default()
    }

    /// The cells of a row that stand between two columns. Only for a sheet
    /// in order.
    pub fn cells_in(&self, row: &RowIx, c1: u32, c2: u32) -> &[CellIx] {
        let cells = &self.cells[row.cells.0 as usize..row.cells.1 as usize];
        let from = cells.partition_point(|x| x.col < c1);
        let to = cells.partition_point(|x| x.col <= c2);
        cells.get(from..to).unwrap_or_default()
    }
}

/// An existing workbook.
#[derive(Debug, Clone)]
pub struct Book<'a> {
    /// The file.
    pub pkg: Package<'a>,
    /// The bounds it is read within.
    pub limits: ReadLimits,
    /// What kind of file it is.
    pub kind: BookKind,
    /// The part of the workbook itself.
    pub workbook_part: String,
    /// The sheets, in the order of the tabs.
    pub sheets: Vec<SheetEntry>,
    /// The defined names.
    pub names: Vec<BookName>,
    /// Whether dates count from 1904.
    pub date1904: bool,
    /// Whether formulas in a circle run round it until they settle.
    pub iterates: bool,
    /// Whether formulas calculate with the numbers as they are shown.
    pub as_shown: bool,
    /// The part of the shared texts.
    pub strings_part: Option<String>,
    /// The part of the styles.
    pub styles_part: Option<String>,
    /// The part that lists the order of calculation.
    pub chain_part: Option<String>,
    /// The shared texts.
    pub strings: Vec<SharedString>,
    /// The tables.
    pub tables: Vec<BookTable>,
    /// The cells read so far.
    cells_read: u64,
}

fn bad(part: &str, e: impl std::fmt::Display) -> String {
    format!("the part {part} cannot be read: {e}")
}

/// The relationships of a part: id, type and the part pointed at.
/// Relationships that lead out of the file are left out.
pub fn relationships(
    pkg: &mut Package<'_>,
    part: &str,
) -> Result<Vec<(String, String, String)>, String> {
    let rels = rels_of(part);
    if !pkg.has(&rels) {
        return Ok(Vec::new());
    }
    let text = pkg.read_text(&rels)?;
    let mut out = Vec::new();
    let mut r = Reader::new(&text);
    while let Some((t, _)) = r.next_token().map_err(|e| bad(&rels, e))? {
        if let Token::Start { name, attrs, .. } = t {
            if local(name) != "Relationship" {
                continue;
            }
            if is_external(attrs) {
                continue;
            }
            let (Some(id), Some(kind), Some(target)) = (
                attr(attrs, "Id"),
                attr(attrs, "Type"),
                attr(attrs, "Target"),
            ) else {
                continue;
            };
            if let Some(target) = resolve(part, &target) {
                out.push((id.into_owned(), kind.into_owned(), target));
            }
            if out.len() > 100_000 {
                return Err(bad(&rels, "too many relationships"));
            }
        }
    }
    Ok(out)
}

/// What in a workbook reaches out of it or brings something to run, by its
/// name, and how often.
pub type Outside = BTreeMap<String, usize>;

/// Goes over what in a stored formula reaches out of the workbook or runs
/// something: functions, other workbooks, other programs.
fn each_outside(formula: &str, found: &mut dyn FnMut(&'static str)) {
    let in_word = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '\\');
    let mut rest = formula;
    // Whether a [ would belong to the table named before it.
    let mut after_word = false;
    while let Some(c) = rest.chars().next() {
        if in_word(c) {
            let end = rest.find(|c| !in_word(c)).unwrap_or(rest.len());
            let word = &rest[..end];
            rest = &rest[end..];
            after_word = true;
            if rest.starts_with('!') && word.contains('\\') {
                found("references to other workbooks");
            }
            // The longest name has 19 characters, with its prefixes 31.
            if end > 40 || rest.starts_with('!') {
                continue;
            }
            let name = word.to_ascii_uppercase();
            let mut name = name.as_str();
            let marks = ["_XLFN.", "_XLWS.", "_XLETA."];
            while let Some(rest) = marks.iter().find_map(|m| name.strip_prefix(m)) {
                name = rest;
            }
            let called = || rest.trim_start().starts_with('(');
            if let Some(what) = crate::formula::functions::reaches_out(name) {
                found(what);
            } else if name == "HYPERLINK" {
                found("HYPERLINK");
            } else if let Some(what) = crate::formula::functions::runs(name).filter(|_| called()) {
                found(what);
            }
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            // A text, or the name of a sheet. A doubled quote in it only
            // looks like the end of one and the start of the next.
            '"' | '\'' => {
                let end = rest.find(c).unwrap_or(rest.len());
                // No sheet has one of these in its name, but a path has.
                if c == '\'' && rest[..end].contains(['[', '\\', '/']) {
                    found("references to other workbooks");
                }
                rest = rest.get(end + 1..).unwrap_or("");
            }
            '[' => {
                let mut depth = 1usize;
                let mut escaped = false;
                let end = rest.find(|c| {
                    match c {
                        _ if escaped => escaped = false,
                        '\'' => escaped = true,
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                });
                // [0]!Name is a name of this workbook.
                let own =
                    end.is_some_and(|e| rest[..e].trim() == "0" && rest[e + 1..].starts_with('!'));
                rest = end.map_or("", |e| &rest[e + 1..]);
                // [1]Sheet!A1 and [1]!Name, but not the [Column] of a table.
                let other = rest.starts_with(|c| in_word(c) || matches!(c, '!' | '\''));
                if !after_word && other && !own {
                    found("references to other workbooks");
                }
            }
            '|' => {
                found("links to programs (DDE)");
                // What it is about is no other workbook as well.
                if let Some(topic) = rest.strip_prefix('\'') {
                    rest = topic.split_once('\'').map_or("", |(_, r)| r);
                }
            }
            _ => {}
        }
        after_word = false;
    }
}

/// The names that stand where a formula, or the place a link leads to, names
/// a sheet: `Data` in `Data!A1`, `a b` in `'a b'!A1`.
pub fn sheets_in(formula: &str, found: &mut dyn FnMut(&str)) {
    let in_word = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '\\');
    let mut rest = formula;
    while let Some(c) = rest.chars().next() {
        if in_word(c) {
            let end = rest.find(|c| !in_word(c)).unwrap_or(rest.len());
            if rest[end..].starts_with('!') {
                found(&rest[..end]);
            }
            rest = &rest[end..];
            continue;
        }
        let from = rest;
        rest = &rest[c.len_utf8()..];
        match c {
            '"' => rest = rest.split_once('"').map_or("", |(_, r)| r),
            '\'' => {
                let mut name = String::new();
                loop {
                    let Some((part, after)) = rest.split_once('\'') else {
                        return;
                    };
                    name.push_str(part);
                    rest = after;
                    match rest.strip_prefix('\'') {
                        Some(after) => {
                            name.push('\'');
                            rest = after;
                        }
                        None => break,
                    }
                }
                if rest.starts_with('!') {
                    // 'Jan:Mar'!A1 stands for several sheets.
                    name.split(':').for_each(&mut *found);
                }
            }
            '[' => {
                let end = end_of_brackets(from).unwrap_or(from.len());
                rest = &from[end..];
            }
            // An error value ends with a ! as well.
            '#' => {
                let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '/'));
                rest = end.map_or(rest, |e| &rest[e..]);
                rest = rest.strip_prefix('!').unwrap_or(rest);
            }
            _ => {}
        }
    }
}

/// Where the brackets end with which a text starts. A ' makes the next sign
/// one of the name between them.
pub fn end_of_brackets(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\'' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// Whether what follows the # of an address is a place in the workbook,
/// however its signs are written.
fn is_here(place: &str) -> bool {
    use crate::formula::check::is_inside;
    let mut bytes = Vec::with_capacity(place.len());
    let mut rest = place.as_bytes();
    while let Some((b, after)) = rest.split_first() {
        let hex = (after.get(..2).filter(|_| *b == b'%'))
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        bytes.push(hex.unwrap_or(*b));
        rest = if hex.is_some() { &after[2..] } else { after };
    }
    is_inside(place) && is_inside(&unescape_x(place)) && is_inside(&String::from_utf8_lossy(&bytes))
}

/// Counts what in a stored formula reaches out of the workbook.
pub fn outside_calls(formula: &str, out: &mut Outside) {
    each_outside(formula, &mut |what| {
        *out.entry(what.to_owned()).or_default() += 1;
    });
}

/// Counts what in the formula of a cell or a rule reaches out of the
/// workbook, but for calls of names of its own.
pub fn calls_in_cell(formula: &str, own: &[&str], out: &mut Outside) {
    each_outside(formula, &mut |what| {
        if !own.contains(&what) {
            *out.entry(what.to_owned()).or_default() += 1;
        }
    });
}

/// The first of it.
pub fn calls_out(formula: &str) -> Option<&'static str> {
    let mut first = None;
    each_outside(formula, &mut |what| {
        first.get_or_insert(what);
    });
    first
}

/// The last word of the type of a relationship, in small letters.
fn last_of(kind: &str) -> String {
    let kind = kind.trim();
    kind.rsplit('/').next().unwrap_or(kind).to_ascii_lowercase()
}

/// Whether Heseb knows what a relationship within the file stands for. Of
/// others nobody can tell what a program does with the part.
pub(crate) fn is_known_kind(kind: &str) -> bool {
    matches!(
        last_of(kind).as_str(),
        "calcchain"
            | "cellimage"
            | "cellimages"
            | "certificate"
            | "chart"
            | "chartcolorstyle"
            | "chartex"
            | "chartsheet"
            | "chartstyle"
            | "chartusershapes"
            | "classificationlabels"
            | "comments"
            | "core-properties"
            | "coreproperties"
            | "audio"
            | "custom-properties"
            | "customproperties"
            | "customproperty"
            | "customxml"
            | "customxmlprops"
            | "diagramcolors"
            | "diagramdata"
            | "diagramdrawing"
            | "diagramlayout"
            | "diagramquickstyle"
            | "documenttask"
            | "documenttasks"
            | "drawing"
            | "extended-properties"
            | "extendedproperties"
            | "featurepropertybag"
            | "hdphoto"
            | "hyperlink"
            | "image"
            | "ink"
            | "legacydrawinghf"
            | "media"
            | "metadata"
            | "model3d"
            | "namedsheetview"
            | "officedocument"
            | "origin"
            | "person"
            | "pivotcachedefinition"
            | "pivotcacherecords"
            | "pivottable"
            | "printersettings"
            | "rdarray"
            | "rdrichvalue"
            | "rdrichvaluestructure"
            | "rdrichvaluetypes"
            | "rdsupportingpropertybag"
            | "rdsupportingpropertybagstructure"
            | "revisionheaders"
            | "revisionlog"
            | "richstyles"
            | "richvaluerel"
            | "sharedstrings"
            | "sheetmetadata"
            | "signature"
            | "slicer"
            | "slicercache"
            | "styles"
            | "table"
            | "tablesinglecells"
            | "theme"
            | "themeoverride"
            | "threadedcomment"
            | "thumbnail"
            | "timeline"
            | "timelinecache"
            | "usernames"
            | "video"
            | "vmldrawing"
            | "volatiledependencies"
            | "workbookmetadata"
            | "worksheet"
            | "wssortmap"
            | "xmlmaps"
    )
}

/// What a relationship of a part stands for, if that reaches out of the
/// workbook or brings something to run.
pub(crate) fn outside_kind(kind: &str, external: bool, target: &str) -> Option<String> {
    let lower = last_of(kind);
    let what = match lower.as_str() {
        "hyperlink" => {
            let to = target.trim_start().to_ascii_lowercase();
            let web = ["https://", "http://", "mailto:"];
            // Any other is no part of the file either, whatever is said of it.
            let here = to.strip_prefix('#').is_some_and(is_here);
            if here || web.iter().any(|w| to.starts_with(w)) {
                return None;
            }
            "links to files or programs"
        }
        "vbaproject" | "xlmacrosheet" | "xlintlmacrosheet" | "dialogsheet" | "attachedtoolbars" => {
            "macros"
        }
        "externallink" | "externallinkpath" | "xlexternallinkpath" | "xlpathmissing"
        | "xlstartup" | "xlalternatestartup" | "xllibrary" => {
            "links to other workbooks or programs"
        }
        "connections" | "querytable" => "data connections",
        "oleobject" | "package" => "embedded files",
        "control" | "activexcontrol" | "activexcontrolbinary" | "ctrlprop" => "controls",
        "webextension" | "webextensiontaskpanes" => "add-ins",
        "extensibility" | "usercustomization" => "buttons of its own",
        "rdrichvaluewebimage" => "pictures from the web",
        "powerpivotdata" => "a data model",
        "python" | "externalcodeservice" => "programs in Python",
        "jsaproject" => "macros",
        _ if external => "other parts from outside",
        _ => return None,
    };
    Some(what.to_owned())
}

fn flag(attrs: &str, name: &str) -> Option<bool> {
    attr(attrs, name).map(|v| matches!(v.as_ref(), "1" | "true" | "on"))
}

impl<'a> Book<'a> {
    /// The functions that run something after which the workbook has named
    /// something of its own.
    pub fn names_like_functions(&self) -> Vec<&'static str> {
        let like = |n: &BookName| crate::formula::functions::runs(&n.name.to_ascii_uppercase());
        let mut out: Vec<&str> = self.names.iter().filter_map(like).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// What the file holds that reaches out of it or could run, except for
    /// the formulas in its cells. Heseb follows and runs none of it.
    pub fn outside(&mut self) -> Result<Outside, String> {
        let mut out = Outside::new();
        let own = self.names_like_functions();
        let all: Vec<String> = self.pkg.names().map(str::to_owned).collect();
        for part in all {
            if !part.to_ascii_lowercase().ends_with(".rels") {
                continue;
            }
            let text = self.pkg.read_text(&part)?;
            let mut r = Reader::new(&text);
            while let Some((t, _)) = r.next_token().map_err(|e| bad(&part, e))? {
                let Token::Start { name, attrs, .. } = t else {
                    continue;
                };
                if local(name) != "Relationship" {
                    continue;
                }
                let kind = attr(attrs, "Type").unwrap_or_default();
                let target = attr(attrs, "Target").unwrap_or_default();
                let external = is_external(attrs) || leads_away(&target);
                if let Some(what) = outside_kind(&kind, external, &target) {
                    *out.entry(what).or_default() += 1;
                }
            }
        }
        for n in &self.names {
            outside_calls(&n.refers, &mut out);
        }
        // The formulas of rules and of the columns of tables.
        let sheets = self.sheets.iter().filter(|s| s.cells).map(|s| &s.part);
        let tables = self.tables.iter().map(|t| &t.part);
        let parts: Vec<String> = sheets.chain(tables).cloned().collect();
        for part in parts {
            let text = self.pkg.read_text(&part)?;
            let mut r = Reader::new(&text);
            let mut in_cells = false;
            while let Some((t, _)) = r.next_token().map_err(|e| bad(&part, e))? {
                let (name, empty) = match t {
                    // The values of a scale of colours may be formulas.
                    Token::Start { name, attrs, .. } if local(name) == "cfvo" => {
                        if let Some(v) = attr(attrs, "val") {
                            calls_in_cell(&v, &own, &mut out);
                        }
                        continue;
                    }
                    Token::Start { name, empty, .. } => (name, empty),
                    Token::End { name } => {
                        in_cells &= local(name) != "sheetData";
                        continue;
                    }
                    _ => continue,
                };
                in_cells |= local(name) == "sheetData" && !empty;
                // <f> in a cell is counted there; elsewhere it belongs to a
                // rule.
                let rule = match local(name) {
                    "formula"
                    | "formula1"
                    | "formula2"
                    | "calculatedColumnFormula"
                    | "totalsRowFormula" => true,
                    "f" => !in_cells,
                    _ => false,
                };
                if rule && !empty {
                    let formula = r.whole_text().map_err(|e| bad(&part, e))?;
                    calls_in_cell(&formula, &own, &mut out);
                }
            }
        }
        Ok(out)
    }

    /// Opens a workbook and reads its outline: sheets, names, shared texts
    /// and tables. Cells are read sheet by sheet with [`Book::sheet`].
    pub fn open(source: &'a [u8], limits: &ReadLimits) -> Result<Self, String> {
        Self::of(Package::open(source, &limits.package)?, limits)
    }

    /// The same from a package that is open, with the changes made to it.
    pub(crate) fn of(mut pkg: Package<'a>, limits: &ReadLimits) -> Result<Self, String> {
        if !pkg.has("[Content_Types].xml") {
            return Err("the file is a zip archive but not a workbook".into());
        }
        // The workbook part, from the relationships of the package.
        let root = relationships(&mut pkg, "")?;
        let workbook_part = root
            .iter()
            .find(|(_, kind, _)| kind.ends_with("/officeDocument"))
            .map(|(_, _, target)| target.clone())
            .ok_or("the file does not say which part is the workbook")?;
        if !pkg.has(&workbook_part) {
            return Err(format!("the file has no part {workbook_part}"));
        }
        let types = pkg.read_text("[Content_Types].xml")?;
        let mut kind = None;
        let mut r = Reader::new(&types);
        while let Some((t, _)) = r.next_token().map_err(|e| bad("[Content_Types].xml", e))? {
            if let Token::Start { name, attrs, .. } = t {
                if local(name) == "Override"
                    && attr(attrs, "PartName").is_some_and(|p| {
                        p.trim_start_matches('/')
                            .eq_ignore_ascii_case(&workbook_part)
                    })
                {
                    kind = match attr(attrs, "ContentType").as_deref() {
                        Some(CT_BOOK) => Some(BookKind::Workbook),
                        Some(CT_TEMPLATE) => Some(BookKind::Template),
                        Some(CT_MACROS) => Some(BookKind::Macros),
                        Some(CT_MACRO_TEMPLATE) => Some(BookKind::MacroTemplate),
                        _ => None,
                    };
                }
            }
        }
        let Some(kind) = kind else {
            return Err(
                "the file is not a workbook Heseb reads: .xlsx, .xltx, .xlsm and .xltm are read, .xlsb and others are not"
                    .into(),
            );
        };

        let rels = relationships(&mut pkg, &workbook_part)?;
        let by_id: HashMap<&str, (&str, &str)> = rels
            .iter()
            .map(|(id, kind, target)| (id.as_str(), (kind.as_str(), target.as_str())))
            .collect();
        let find = |suffix: &str| {
            rels.iter()
                .find(|(_, kind, target)| kind.ends_with(suffix) && pkg.has(target))
                .map(|(_, _, target)| target.clone())
        };
        let strings_part = find("/sharedStrings");
        let styles_part = find("/styles");
        let chain_part = find("/calcChain");

        let text = pkg.read_text(&workbook_part)?;
        let mut sheets: Vec<SheetEntry> = Vec::new();
        let mut names: Vec<BookName> = Vec::new();
        let mut date1904 = false;
        let mut iterates = false;
        let mut as_shown = false;
        let mut r = Reader::new(&text);
        while let Some((t, _)) = r.next_token().map_err(|e| bad(&workbook_part, e))? {
            let Token::Start { name, attrs, empty } = t else {
                continue;
            };
            match local(name) {
                "workbookPr" => date1904 = flag(attrs, "date1904").unwrap_or(false),
                "calcPr" => {
                    iterates = flag(attrs, "iterate").unwrap_or(false);
                    as_shown = flag(attrs, "fullPrecision") == Some(false);
                }
                "sheet" if r.depth() == 2 + usize::from(!empty) => {
                    let (Some(sheet_name), Some(id)) =
                        (attr(attrs, "name"), attr_local(attrs, "id"))
                    else {
                        return Err(bad(&workbook_part, "a sheet has no name or no part"));
                    };
                    let Some((kind, target)) = by_id.get(id.as_ref()) else {
                        return Err(bad(
                            &workbook_part,
                            "a sheet points at a part that is not there",
                        ));
                    };
                    if sheets.len() >= limits.sheets {
                        return Err(format!(
                            "the workbook has more than {} sheets",
                            limits.sheets
                        ));
                    }
                    sheets.push(SheetEntry {
                        name: sheet_name.into_owned(),
                        part: (*target).to_owned(),
                        cells: kind.ends_with("/worksheet") && pkg.has(target),
                        state: attr(attrs, "state")
                            .map_or_else(|| "visible".to_owned(), |s| s.into_owned()),
                    });
                }
                "definedName" if !empty => {
                    let name = attr(attrs, "name").map(|n| n.into_owned());
                    let scope = attr(attrs, "localSheetId").and_then(|s| s.parse::<usize>().ok());
                    let refers = r.whole_text().map_err(|e| bad(&workbook_part, e))?;
                    if let Some(name) = name {
                        if names.len() >= limits.names {
                            return Err(format!(
                                "the workbook has more than {} defined names",
                                limits.names
                            ));
                        }
                        names.push(BookName {
                            name,
                            scope,
                            refers,
                        });
                    }
                }
                _ => {}
            }
        }
        if sheets.is_empty() {
            return Err("the workbook has no sheets".into());
        }
        for n in &mut names {
            if n.scope.is_some_and(|s| s >= sheets.len()) {
                n.scope = None;
            }
        }

        let mut book = Self {
            pkg,
            limits: limits.clone(),
            kind,
            workbook_part,
            sheets,
            names,
            date1904,
            iterates,
            as_shown,
            strings_part,
            styles_part,
            chain_part,
            strings: Vec::new(),
            tables: Vec::new(),
            cells_read: 0,
        };
        book.read_strings()?;
        book.read_tables()?;
        book.check_roles()?;
        Ok(book)
    }

    /// Every part has one role. In a file where one part is two things,
    /// changing it as the one would break it as the other.
    fn check_roles(&self) -> Result<(), String> {
        let mut seen = HashSet::new();
        let all = [
            Some(&self.workbook_part),
            self.strings_part.as_ref(),
            self.styles_part.as_ref(),
            self.chain_part.as_ref(),
        ]
        .into_iter()
        .flatten()
        .chain(self.sheets.iter().map(|s| &s.part))
        .chain(self.tables.iter().map(|t| &t.part));
        for part in all {
            let part_lower = part.to_ascii_lowercase();
            if part_lower == "[content_types].xml" || part_lower.ends_with(".rels") {
                return Err(format!("the file uses the part {part} for something else"));
            }
            if !seen.insert(part_lower) {
                return Err(format!("the file uses the part {part} for two things"));
            }
        }
        Ok(())
    }

    /// The pivot tables. Those that cannot be read are left out, but a file
    /// that unpacks to more than the limit is an error here as elsewhere.
    pub fn pivots(&mut self) -> Result<Vec<BookPivot>, String> {
        let mut out = Vec::new();
        let parts: Vec<String> = self.sheets.iter().map(|s| s.part.clone()).collect();
        for (sheet, part) in parts.iter().enumerate() {
            let rels = match relationships(&mut self.pkg, part) {
                Ok(rels) => rels,
                Err(e) if self.pkg.spent_all() => return Err(e),
                Err(_) => continue,
            };
            for (_, kind, target) in rels {
                if kind.ends_with("/pivotTable") && out.len() < 10_000 {
                    match self.read_pivot(sheet, &target) {
                        Ok(pivot) => out.extend(pivot),
                        Err(e) if self.pkg.spent_all() => return Err(e),
                        Err(_) => {}
                    }
                }
            }
        }
        Ok(out)
    }

    fn read_pivot(&mut self, sheet: usize, part: &str) -> Result<Option<BookPivot>, String> {
        let cache = relationships(&mut self.pkg, part)?
            .into_iter()
            .find(|r| r.1.ends_with("/pivotCacheDefinition"));
        let Some((_, _, cache)) = cache else {
            return Ok(None);
        };
        let first = |text: &str, wanted: &str| -> Option<String> {
            let mut r = Reader::new(text);
            while let Ok(Some((t, _))) = r.next_token() {
                if let Token::Start { name, attrs, .. } = t {
                    if local(name) == wanted {
                        return Some(attrs.to_owned());
                    }
                }
            }
            None
        };
        let text = self.pkg.read_text(&cache)?;
        let Some(head) = first(&text, "pivotCacheDefinition") else {
            return Ok(None);
        };
        let says = attr(&head, "refreshOnLoad");
        let on_opening = matches!(says.as_deref(), Some("1" | "true"));
        // With a link it lies in another file, also where a sheet here has
        // the same name.
        let own = first(&text, "worksheetSource").filter(|a| !a.contains(":id="));
        let source = own.map(|a| {
            let get = |name: &str| attr(&a, name).map(std::borrow::Cow::into_owned);
            (get("sheet"), get("ref"), get("name"))
        });
        let text = self.pkg.read_text(part)?;
        let place = first(&text, "location").and_then(|a| Range::parse(&attr(&a, "ref")?));
        let Some(place) = place else {
            return Ok(None);
        };
        // It may grow downwards.
        let place = Range {
            r2: MAX_ROWS - 1,
            ..place
        };
        Ok(Some(BookPivot {
            sheet,
            place,
            on_opening,
            cache,
            source,
        }))
    }

    /// The index of a sheet by its name, without regard to case.
    pub fn sheet_by_name(&self, name: &str) -> Option<usize> {
        let wanted = name.to_lowercase();
        self.sheets
            .iter()
            .position(|s| s.name.to_lowercase() == wanted)
    }

    fn read_strings(&mut self) -> Result<(), String> {
        let Some(part) = self.strings_part.clone() else {
            return Ok(());
        };
        let text = self.pkg.read_text(&part)?;
        let mut r = Reader::new(&text);
        while let Some((t, span)) = r.next_token().map_err(|e| bad(&part, e))? {
            let Token::Start { name, empty, .. } = t else {
                continue;
            };
            if local(name) != "si" || r.depth() != 1 + usize::from(!empty) {
                continue;
            }
            if self.strings.len() >= self.limits.strings {
                return Err(format!(
                    "the workbook has more than {} shared texts",
                    self.limits.strings
                ));
            }
            if empty {
                self.strings.push(SharedString {
                    text: String::new(),
                    span: (span.start as u32, span.end as u32),
                });
                continue;
            }
            let (value, end) = string_item(&mut r).map_err(|e| bad(&part, e))?;
            self.strings.push(SharedString {
                text: value,
                span: (span.start as u32, end as u32),
            });
        }
        Ok(())
    }

    fn read_tables(&mut self) -> Result<(), String> {
        for si in 0..self.sheets.len() {
            if !self.sheets[si].cells {
                continue;
            }
            let part = self.sheets[si].part.clone();
            let rels = relationships(&mut self.pkg, &part)?;
            for (_, kind, target) in rels {
                if !kind.ends_with("/table") || !self.pkg.has(&target) {
                    continue;
                }
                if self.tables.len() >= self.limits.tables {
                    return Err(format!(
                        "the workbook has more than {} tables",
                        self.limits.tables
                    ));
                }
                let text = self.pkg.read_text(&target)?;
                let mut r = Reader::new(&text);
                let mut table: Option<BookTable> = None;
                let mut filter = None;
                while let Some((t, _)) = r.next_token().map_err(|e| bad(&target, e))? {
                    let Token::Start { name, attrs, empty } = t else {
                        continue;
                    };
                    match local(name) {
                        "table" if table.is_none() => {
                            let range = attr(attrs, "ref").and_then(|v| Range::parse(&v));
                            let name = attr(attrs, "displayName").or_else(|| attr(attrs, "name"));
                            let (Some(range), Some(name)) = (range, name) else {
                                return Err(bad(&target, "the table has no name or no cells"));
                            };
                            let rows = |key: &str, default: u32| {
                                attr(attrs, key)
                                    .and_then(|v| v.parse::<u32>().ok())
                                    .unwrap_or(default)
                            };
                            table = Some(BookTable {
                                name: name.into_owned(),
                                sheet: si,
                                range,
                                header: rows("headerRowCount", 1) > 0,
                                totals: rows("totalsRowCount", 0) > 0,
                                columns: Vec::new(),
                                calculated: Vec::new(),
                                filter: None,
                                part: target.clone(),
                            });
                        }
                        "autoFilter" => {
                            filter = attr(attrs, "ref").and_then(|v| Range::parse(&v));
                        }
                        "filterColumn" => {
                            if let Some(t) = table.as_mut() {
                                t.filter = filter;
                            }
                        }
                        "tableColumn" => {
                            if let (Some(t), Some(n)) = (table.as_mut(), attr(attrs, "name")) {
                                if t.columns.len() < MAX_COLS as usize {
                                    // Line breaks in headers are stored as _x000a_.
                                    t.columns.push(unescape_x(&n));
                                    t.calculated.push(None);
                                }
                            }
                        }
                        "calculatedColumnFormula" if !empty => {
                            let text = r.text().map_err(|e| bad(&target, e))?;
                            if let Some(f) = table.as_mut().and_then(|t| t.calculated.last_mut()) {
                                *f = Some(text);
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(t) = table {
                    self.tables.push(t);
                }
            }
        }
        Ok(())
    }

    /// Reads a sheet: every row and cell, and where each stands.
    pub fn sheet(&mut self, index: usize) -> Result<SheetIndex, String> {
        let entry = &self.sheets[index];
        if !entry.cells {
            return Err(format!("\"{}\" is not a sheet of cells", entry.name));
        }
        let part = entry.part.clone();
        let text = self.pkg.read_text(&part)?;
        if text.len() > u32::MAX as usize {
            return Err(bad(&part, "the part is too large"));
        }
        let left = self.limits.cells.saturating_sub(self.cells_read);
        let sheet = index_sheet(text, left).map_err(|e| bad(&part, e))?;
        self.cells_read += sheet.cells.len() as u64;
        Ok(sheet)
    }

    /// Reads a sheet again whose part was changed. `cells` is how many
    /// cells it had when it was read before.
    pub(crate) fn sheet_again(&mut self, index: usize, cells: usize) -> Result<SheetIndex, String> {
        self.cells_read = self.cells_read.saturating_sub(cells as u64);
        self.sheet(index)
    }
}

/// Reads the inside of a `<si>` or `<is>` element whose start tag was just
/// read: the text of its `<t>` elements, without those of phonetic hints.
/// Gives the text and the place right after the end tag.
fn string_item(r: &mut Reader<'_>) -> Result<(String, usize), crate::xml::XmlError> {
    let depth = r.depth();
    let mut out = String::new();
    let mut phonetic = 0usize;
    loop {
        let Some((t, span)) = r.next_token()? else {
            return Ok((out, r.position()));
        };
        match t {
            Token::Start { name, empty, .. } => match local(name) {
                "rPh" | "phoneticPr" if !empty => phonetic = r.depth(),
                "t" if !empty && phonetic == 0 => out.push_str(&r.text()?),
                _ => {}
            },
            Token::End { .. } => {
                if r.depth() < depth {
                    return Ok((unescape_x(&out), span.end));
                }
                if phonetic != 0 && r.depth() < phonetic {
                    phonetic = 0;
                }
            }
            _ => {}
        }
        if out.len() > 1 << 20 {
            // A cell holds 32767 characters; anything far beyond is not a
            // text of a workbook.
            let mut end = 1 << 20;
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            out.truncate(end);
        }
    }
}

/// Excel stores characters XML cannot hold as `_xHHHH_`.
pub(crate) fn unescape_x(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let code = tail
            .get(2..6)
            .filter(|h| {
                h.bytes().all(|b| b.is_ascii_hexdigit()) && tail.as_bytes().get(6) == Some(&b'_')
            })
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32);
        match code {
            Some(c) => {
                out.push(c);
                rest = &tail[7..];
            }
            None => {
                out.push_str("_x");
                rest = &tail[2..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn index_sheet(text: String, cell_budget: u64) -> Result<SheetIndex, String> {
    let mut rows: Vec<RowIx> = Vec::new();
    let mut cells: Vec<CellIx> = Vec::new();
    let mut data: Option<SheetData> = None;
    let mut dimension = None;
    let mut merges: Vec<Range> = Vec::new();
    let mut filter_at = None;
    let mut filter = None;
    let mut prefix = String::new();
    let mut ordered = true;
    let mut next_row = 0u32;
    {
        let src = text.as_str();
        let mut r = Reader::new(src);
        let err = |e: crate::xml::XmlError| e.to_string();
        while let Some((t, span)) = r.next_token().map_err(err)? {
            let Token::Start { name, attrs, empty } = t else {
                continue;
            };
            let depth = r.depth() - usize::from(!empty);
            let attrs_at = |a: &str| {
                let start = a.as_ptr() as usize - src.as_ptr() as usize;
                (start as u32, (start + a.len()) as u32)
            };
            match (depth, local(name)) {
                (1, "dimension") => {
                    if let Some(a) = crate::xml::attr_raw(attrs, "ref") {
                        let base = attrs_at(attrs).0;
                        dimension =
                            Some((base + a.start as u32, base + (a.start + a.raw.len()) as u32));
                    }
                }
                (1, "autoFilter") => {
                    filter_at = attr(attrs, "ref").and_then(|v| Range::parse(&v));
                }
                (2, "filterColumn") => filter = filter_at,
                (2, "mergeCell") => {
                    if let Some(m) = attr(attrs, "ref").and_then(|v| Range::parse(&v)) {
                        if merges.len() < 1_000_000 {
                            merges.push(m);
                        }
                    }
                }
                (1, "sheetData") => {
                    if data.is_some() {
                        return Err("the sheet has its rows twice".into());
                    }
                    prefix = name
                        .rsplit_once(':')
                        .map_or_else(String::new, |(p, _)| format!("{p}:"));
                    if empty {
                        data = Some(SheetData::Empty(span.start as u32, span.end as u32));
                        continue;
                    }
                    let inner_start = span.end as u32;
                    // The rows.
                    loop {
                        let Some((t, span)) = r.next_token().map_err(err)? else {
                            break;
                        };
                        match t {
                            Token::End { .. } if r.depth() == 1 => {
                                data = Some(SheetData::Open(inner_start, span.start as u32));
                                break;
                            }
                            Token::Start { name, attrs, empty } if local(name) == "row" => {
                                let row = match attr(attrs, "r") {
                                    Some(v) => v
                                        .parse::<u32>()
                                        .ok()
                                        .and_then(|n| n.checked_sub(1))
                                        .filter(|n| *n < MAX_ROWS)
                                        .ok_or("a row has a number that is not a row")?,
                                    None => next_row,
                                };
                                if row >= MAX_ROWS {
                                    return Err("the sheet has more rows than a sheet holds".into());
                                }
                                if rows.last().is_some_and(|l| l.row >= row) {
                                    ordered = false;
                                }
                                next_row = row + 1;
                                let first_cell = cells.len() as u32;
                                let row_attrs = attrs_at(attrs);
                                let hidden = flag(attrs, "hidden").unwrap_or(false);
                                if empty {
                                    rows.push(RowIx {
                                        row,
                                        span: (span.start as u32, span.end as u32),
                                        attrs: row_attrs,
                                        inner: None,
                                        cells: (first_cell, first_cell),
                                        hidden,
                                    });
                                    continue;
                                }
                                let row_start = span.start as u32;
                                let row_inner = span.end as u32;
                                let mut next_col = 0u32;
                                loop {
                                    let Some((t, span)) = r.next_token().map_err(err)? else {
                                        break;
                                    };
                                    match t {
                                        Token::End { .. } if r.depth() == 2 => {
                                            rows.push(RowIx {
                                                row,
                                                span: (row_start, span.end as u32),
                                                attrs: row_attrs,
                                                inner: Some((row_inner, span.start as u32)),
                                                cells: (first_cell, cells.len() as u32),
                                                hidden,
                                            });
                                            break;
                                        }
                                        Token::Start { name, attrs, empty }
                                            if local(name) == "c" =>
                                        {
                                            if cells.len() as u64 >= cell_budget {
                                                return Err("the workbook has more cells than the limit allows".into());
                                            }
                                            let col = match attr(attrs, "r") {
                                                Some(v) => {
                                                    let at = CellRef::parse(&v).ok_or(
                                                        "a cell has a place that is not a cell",
                                                    )?;
                                                    if at.row != row {
                                                        return Err(
                                                            "a cell stands in the wrong row".into(),
                                                        );
                                                    }
                                                    at.col
                                                }
                                                None => next_col,
                                            };
                                            if col >= MAX_COLS {
                                                return Err(
                                                    "a row has more cells than a sheet has columns"
                                                        .into(),
                                                );
                                            }
                                            if cells.len() as u32 > first_cell
                                                && cells.last().is_some_and(|l| l.col >= col)
                                            {
                                                ordered = false;
                                            }
                                            next_col = col + 1;
                                            let kind = match attr(attrs, "t").as_deref() {
                                                None | Some("n") => CellKind::Number,
                                                Some("s") => CellKind::Shared,
                                                Some("str") => CellKind::Str,
                                                Some("inlineStr") => CellKind::Inline,
                                                Some("b") => CellKind::Bool,
                                                Some("e") => CellKind::Error,
                                                Some("d") => CellKind::Date,
                                                Some(_) => {
                                                    return Err(
                                                        "a cell has a kind Heseb does not know"
                                                            .into(),
                                                    );
                                                }
                                            };
                                            let mut cell = CellIx {
                                                row,
                                                col,
                                                span: (span.start as u32, span.end as u32),
                                                attrs: attrs_at(attrs),
                                                style: attr(attrs, "s")
                                                    .and_then(|v| v.parse().ok()),
                                                dynamic: attr(attrs, "cm").is_some(),
                                                kind,
                                                value: None,
                                                formula: None,
                                                inline: None,
                                            };
                                            if !empty {
                                                // The children of the cell.
                                                loop {
                                                    let Some((t, span)) =
                                                        r.next_token().map_err(err)?
                                                    else {
                                                        break;
                                                    };
                                                    match t {
                                                        Token::End { .. } if r.depth() == 3 => {
                                                            cell.span.1 = span.end as u32;
                                                            break;
                                                        }
                                                        Token::Start { name, attrs, empty }
                                                            if r.depth()
                                                                == 4 + usize::from(!empty) =>
                                                        {
                                                            match local(name) {
                                                                "v" if !empty => {
                                                                    let (inner, _) = r
                                                                        .skip_element()
                                                                        .map_err(err)?;
                                                                    cell.value = Some((
                                                                        inner.start as u32,
                                                                        inner.end as u32,
                                                                    ));
                                                                }
                                                                // The empty text a formula gave.
                                                                "v" if cell.kind
                                                                    == CellKind::Str =>
                                                                {
                                                                    let at = span.end as u32;
                                                                    cell.value = Some((at, at));
                                                                }
                                                                "f" => {
                                                                    let f_start = span.start as u32;
                                                                    let range = attr(attrs, "ref")
                                                                        .and_then(|v| {
                                                                            Range::parse(&v)
                                                                        });
                                                                    let group = attr(attrs, "si")
                                                                        .and_then(|v| {
                                                                            v.parse::<u32>().ok()
                                                                        });
                                                                    let (body, f_end) = if empty {
                                                                        (String::new(), span.end)
                                                                    } else {
                                                                        let text = r
                                                                            .whole_text()
                                                                            .map_err(err)?;
                                                                        (text, r.position())
                                                                    };
                                                                    let kind = match attr(attrs, "t").as_deref() {
                                                                        Some("shared") => match (group, body.is_empty()) {
                                                                            (Some(group), false) => FormulaKind::SharedMaster { group, range },
                                                                            (Some(group), true) => FormulaKind::SharedUse { group },
                                                                            (None, _) => FormulaKind::Normal,
                                                                        },
                                                                        Some("array") => FormulaKind::Array { range },
                                                                        Some("dataTable") => FormulaKind::DataTable { range },
                                                                        _ => FormulaKind::Normal,
                                                                    };
                                                                    cell.formula =
                                                                        Some(Box::new(FormulaIx {
                                                                            kind,
                                                                            text: body,
                                                                            span: (
                                                                                f_start,
                                                                                f_end as u32,
                                                                            ),
                                                                        }));
                                                                }
                                                                "is" if !empty => {
                                                                    let (s, _) =
                                                                        string_item(&mut r)
                                                                            .map_err(err)?;
                                                                    cell.inline =
                                                                        Some(s.into_boxed_str());
                                                                }
                                                                _ if !empty => {
                                                                    r.skip_element()
                                                                        .map_err(err)?;
                                                                }
                                                                _ => {}
                                                            }
                                                        }
                                                        _ => {}
                                                    }
                                                }
                                            }
                                            cells.push(cell);
                                        }
                                        Token::Start { empty: false, .. } => {
                                            r.skip_element().map_err(err)?;
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            Token::Start { empty: false, .. } => {
                                r.skip_element().map_err(err)?;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let Some(data) = data else {
        return Err("the sheet has no place for rows".into());
    };
    Ok(SheetIndex {
        text,
        prefix,
        data,
        rows,
        cells,
        dimension,
        merges,
        filter,
        ordered,
    })
}
