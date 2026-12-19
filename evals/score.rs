//! Looks into a workbook that somebody made for one of the tasks, and says
//! what is wrong, a line for each: `score <task> <file.xlsx>`.
//! `evals/check.py` calls it for all of them.
//!
//! Counting parts and looking for words lets nearly every wrong answer
//! through. So each task has a rule of its own that asks what the workbook
//! means: which number belongs to which label, what a chart draws, and what
//! comes out when somebody changes a cell. Where things stand and what they
//! are called is left open. `evals/answers` holds right and wrong answers.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::process::ExitCode;

use heseb::addr::{CellRef, Range, col_name, parse_cell_prefix};
use heseb::xml::{Reader, Token, attr, local, unescape};
use heseb::{Limits, parts};
use serde_json::{Value, json};

const TASKS: &str = include_str!("tasks.json");
const MOST: u64 = 50_000_000;

type Faults = Result<Vec<String>, String>;
type At = (u32, u32);

/// The tasks.
pub fn tasks() -> Vec<Value> {
    let all: Value = serde_json::from_str(TASKS).expect("the tasks are JSON");
    all["tasks"].as_array().expect("a list").clone()
}

// ----- reading -----

/// An element with what is in it.
#[derive(Default)]
struct Node {
    name: String,
    attrs: String,
    text: String,
    inner: Vec<Node>,
}

impl Node {
    fn read(src: &str) -> Result<Self, String> {
        let mut reader = Reader::new(src);
        let mut open = vec![Self::default()];
        while let Some((token, _)) = reader.next_token().map_err(|e| format!("{e:?}"))? {
            match token {
                Token::Start { name, attrs, empty } => {
                    open.push(Self {
                        name: local(name).to_owned(),
                        attrs: attrs.to_owned(),
                        ..Self::default()
                    });
                    if open.len() > 200 {
                        return Err("nested too deeply".into());
                    }
                    if empty {
                        Self::close(&mut open);
                    }
                }
                Token::End { .. } => Self::close(&mut open),
                Token::Text(t) => {
                    if let Some(n) = open.last_mut() {
                        n.text.push_str(&unescape(t));
                    }
                }
                Token::CData(t) => {
                    if let Some(n) = open.last_mut() {
                        n.text.push_str(t);
                    }
                }
                Token::Other => {}
            }
        }
        Ok(open.swap_remove(0))
    }

    fn close(open: &mut Vec<Self>) {
        if open.len() > 1 {
            if let Some(done) = open.pop() {
                if let Some(around) = open.last_mut() {
                    around.inner.push(done);
                }
            }
        }
    }

    fn attr(&self, name: &str) -> Option<String> {
        attr(&self.attrs, name).map(|a| a.into_owned())
    }

    fn child(&self, name: &str) -> Option<&Self> {
        self.inner.iter().find(|n| n.name == name)
    }

    /// All elements of a name within, in order.
    fn all(&self, name: &str) -> Vec<&Self> {
        let mut out = Vec::new();
        for n in &self.inner {
            if n.name == name {
                out.push(n);
            }
            out.extend(n.all(name));
        }
        out
    }

    fn said(&self) -> String {
        let inner: String = self.inner.iter().map(Self::said).collect();
        self.text.clone() + &inner
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Cell {
    number: Option<f64>,
    text: String,
    formula: bool,
    format: String,
    bold: bool,
}

struct Table {
    name: String,
    range: Range,
    totals: bool,
    style: String,
}

struct Chart {
    kind: String,
    upright: bool,
    /// For each series its categories with their values, as far as both go.
    series: Vec<Vec<(String, Option<f64>)>>,
    percent: bool,
    from: At,
}

struct Pivot {
    source: Option<(String, Range)>,
    fields: Vec<String>,
    /// The fields down the side and across the top.
    by: Vec<String>,
    /// Each field summed up, and how.
    values: Vec<(String, String)>,
}

#[derive(Default)]
struct Sheet {
    name: String,
    cells: BTreeMap<At, Cell>,
    tables: Vec<Table>,
    charts: Vec<Chart>,
    pivots: Vec<Pivot>,
    /// The element itself, for rules and lists.
    node: Node,
}

struct Book {
    sheets: Vec<Sheet>,
    names: BTreeMap<String, String>,
    /// The fill of each look of a conditional format.
    fills: Vec<Option<[u8; 3]>>,
}

struct Parts(BTreeMap<String, String>);

impl Parts {
    fn node(&self, name: &str) -> Result<Node, String> {
        let text = self.0.get(name).ok_or_else(|| format!("no {name}"))?;
        Node::read(text).map_err(|e| format!("{name}: {e}"))
    }

    /// What a part leads to: identifier, kind and target.
    fn links(&self, part: &str) -> Vec<(String, String, String)> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let Ok(node) = self.node(&format!("{dir}/_rels/{file}.rels")) else {
            return Vec::new();
        };
        let link = |r: &&Node| {
            let target = r.attr("Target")?;
            let mut at: Vec<&str> = dir.split('/').collect();
            if target.starts_with('/') {
                at.clear();
            }
            for step in target.split('/').filter(|s| !s.is_empty()) {
                if step == ".." {
                    at.pop();
                } else {
                    at.push(step);
                }
            }
            let kind = r.attr("Type")?.rsplit('/').next()?.to_owned();
            Some((r.attr("Id")?, kind, at.join("/")))
        };
        node.all("Relationship").iter().filter_map(link).collect()
    }
}

fn low(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Book {
    fn read(xlsx: &[u8]) -> Result<Self, String> {
        // Whatever Heseb itself refuses is refused here.
        heseb::edit::inspect(xlsx, &Limits::default()).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipArchive::new(Cursor::new(xlsx)).map_err(|e| e.to_string())?;
        let mut held = BTreeMap::new();
        for i in 0..zip.len() {
            let file = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = file.name().map_err(|e| e.to_string())?.into_owned();
            if !name.ends_with(".xml") && !name.ends_with(".rels") {
                continue;
            }
            let mut text = String::new();
            let read = file.take(MOST).read_to_string(&mut text);
            read.map_err(|e| format!("{name}: {e}"))?;
            held.insert(name, text);
        }
        let parts = Parts(held);
        let shared: Vec<String> = match parts.node("xl/sharedStrings.xml") {
            Ok(n) => n.all("si").iter().map(|s| s.said()).collect(),
            Err(_) => Vec::new(),
        };
        let styles = parts.node("xl/styles.xml")?;
        let looks = looks(&styles);
        let book = parts.node("xl/workbook.xml")?;
        let links = parts.links("xl/workbook.xml");
        let mut sheets = Vec::new();
        for s in book.all("sheet") {
            let id = heseb::xml::attr_local(&s.attrs, "id").unwrap_or_default();
            let Some((_, _, part)) = links.iter().find(|l| l.0 == id) else {
                continue;
            };
            let mut sheet = Sheet {
                name: s.attr("name").unwrap_or_default(),
                node: parts.node(part)?,
                ..Sheet::default()
            };
            sheet.fill(&shared, &looks);
            for (_, kind, target) in parts.links(part) {
                match kind.as_str() {
                    "table" => sheet.tables.extend(table(&parts.node(&target)?)),
                    "drawing" => sheet.charts.extend(charts(&parts, &target)?),
                    "pivotTable" => sheet.pivots.push(pivot(&parts, &target)?),
                    _ => {}
                }
            }
            sheets.push(sheet);
        }
        let names = book
            .all("definedName")
            .iter()
            .filter_map(|n| Some((n.attr("name")?.to_lowercase(), n.text.clone())))
            .collect();
        let theme = parts.node("xl/theme/theme1.xml").unwrap_or_default();
        let fills = styles
            .child("styleSheet")
            .and_then(|s| s.child("dxfs"))
            .map_or(&[][..], |d| &d.inner)
            .iter()
            .map(|d| fill(d, &theme))
            .collect();
        Ok(Self {
            sheets,
            names,
            fills,
        })
    }

    fn sheet(&self, name: &str) -> Option<&Sheet> {
        self.sheets.iter().find(|s| low(&s.name) == low(name))
    }

    /// The cells with a label that holds one of some words.
    fn labels<'a>(&'a self, words: &'a [&str]) -> impl Iterator<Item = (&'a Sheet, At)> {
        self.sheets.iter().flat_map(move |s| {
            let says = |c: &Cell| words.iter().any(|w| low(&c.text).contains(&low(w)));
            s.cells
                .iter()
                .filter(move |c| says(c.1))
                .map(move |c| (s, *c.0))
        })
    }

    /// The numbers that belong to a label: those to its right, as far as no
    /// other label of `others` comes, and those right below it.
    fn beside<'a>(&'a self, words: &'a [&str], others: &[&str]) -> Vec<(&'a Sheet, At, &'a Cell)> {
        let mut out = Vec::new();
        for (s, (row, col)) in self.labels(words) {
            for (at, c) in s.cells.range((row, col + 1)..(row + 1, 0)) {
                if c.number.is_some() {
                    out.push((s, *at, c));
                } else if others.iter().any(|w| low(&c.text).contains(&low(w))) {
                    break;
                }
            }
            for r in row + 1.. {
                match s.cells.get(&(r, col)) {
                    Some(c) if c.number.is_some() => out.push((s, (r, col), c)),
                    _ => break,
                }
            }
        }
        out
    }
}

/// The number format and whether it is bold, for each look of a cell.
fn looks(styles: &Node) -> Vec<(String, bool)> {
    let formats: BTreeMap<String, String> = styles
        .all("numFmt")
        .iter()
        .filter_map(|n| Some((n.attr("numFmtId")?, n.attr("formatCode")?)))
        .collect();
    let sheet = styles.child("styleSheet");
    let list = |name: &str| {
        sheet
            .and_then(|s| s.child(name))
            .map_or(&[][..], |n| &n.inner)
    };
    let bold: Vec<bool> = list("fonts")
        .iter()
        .map(|f| f.child("b").is_some_and(|b| on(b, "val", true)))
        .collect();
    list("cellXfs")
        .iter()
        .map(|x| {
            let id = x.attr("numFmtId").unwrap_or_default();
            let font = x.attr("fontId").and_then(|f| f.parse::<usize>().ok());
            (
                formats.get(&id).cloned().unwrap_or(id),
                font.and_then(|f| bold.get(f).copied()).unwrap_or(false),
            )
        })
        .collect()
}

fn on(n: &Node, name: &str, usual: bool) -> bool {
    n.attr(name).map_or(usual, |v| v == "1" || v == "true")
}

/// The colour a look fills a cell with.
fn fill(dxf: &Node, theme: &Node) -> Option<[u8; 3]> {
    let pattern = dxf.child("fill")?.child("patternFill")?;
    let c = pattern.child("bgColor").or(pattern.child("fgColor"))?;
    let code = match (c.attr("rgb"), c.attr("theme")) {
        (Some(rgb), _) => rgb,
        (_, Some(t)) => {
            // Light and dark stand the other way round than in the theme.
            let i: usize = t.parse().ok()?;
            let i = if i < 4 { i ^ 1 } else { i };
            let colour = theme
                .all("clrScheme")
                .first()?
                .inner
                .get(i)?
                .inner
                .first()?;
            colour.attr("lastClr").or(colour.attr("val"))?
        }
        _ => return None,
    };
    let n = u32::from_str_radix(code.get(code.len().checked_sub(6)?..)?, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

impl Sheet {
    fn fill(&mut self, shared: &[String], looks: &[(String, bool)]) {
        let mut cells = BTreeMap::new();
        for c in self.node.all("c") {
            let Some(at) = c.attr("r").and_then(|r| CellRef::parse(&r)) else {
                continue;
            };
            let value = c.child("v").map(|v| v.text.clone());
            let kind = c.attr("t").unwrap_or_default();
            let mut cell = Cell {
                formula: c.child("f").is_some(),
                ..Cell::default()
            };
            match (kind.as_str(), value) {
                ("s", Some(v)) => {
                    let text = v.trim().parse::<usize>().ok().and_then(|i| shared.get(i));
                    cell.text = text.cloned().unwrap_or_default();
                }
                ("inlineStr", _) => cell.text = c.child("is").map(Node::said).unwrap_or_default(),
                ("" | "n", Some(v)) => cell.number = v.trim().parse().ok(),
                (_, Some(v)) => cell.text = v,
                _ => {}
            }
            if cell.number.is_none() && cell.text.trim().is_empty() && !cell.formula {
                continue;
            }
            let look = c.attr("s").and_then(|s| s.parse::<usize>().ok());
            if let Some((format, bold)) = looks.get(look.unwrap_or(0)) {
                cell.format.clone_from(format);
                cell.bold = *bold;
            }
            cells.insert((at.row, at.col), cell);
        }
        self.cells = cells;
    }

    fn text(&self, at: At) -> String {
        self.cells
            .get(&at)
            .map(|c| low(&c.text))
            .unwrap_or_default()
    }

    fn number(&self, at: At) -> Option<f64> {
        self.cells.get(&at)?.number
    }
}

fn table(n: &Node) -> Option<Table> {
    let t = n.child("table")?;
    let style = t.child("tableStyleInfo").map(|s| s.attrs.clone());
    Some(Table {
        name: t.attr("displayName")?,
        range: Range::parse(&t.attr("ref")?)?,
        totals: t.attr("totalsRowCount").is_some_and(|c| c != "0"),
        style: style.unwrap_or_default(),
    })
}

fn charts(parts: &Parts, drawing: &str) -> Result<Vec<Chart>, String> {
    let links = parts.links(drawing);
    let node = parts.node(drawing)?;
    let mut out = Vec::new();
    for anchor in node.child("wsDr").map_or(&[][..], |n| &n.inner) {
        let number = |name: &str| -> Option<u32> {
            anchor.child("from")?.child(name)?.text.trim().parse().ok()
        };
        let Some(id) = anchor
            .all("chart")
            .first()
            .and_then(|c| heseb::xml::attr_local(&c.attrs, "id").map(|i| i.into_owned()))
        else {
            continue;
        };
        let Some((_, _, part)) = links.iter().find(|l| l.0 == id) else {
            continue;
        };
        let node = parts.node(part)?;
        let areas = node.all("plotArea");
        let plots = areas.iter().flat_map(|a| &a.inner);
        for plot in plots.filter(|p| p.name.ends_with("Chart")) {
            let points = |ser: &Node, name: &str| -> BTreeMap<u32, String> {
                let Some(list) = ser.child(name) else {
                    return BTreeMap::new();
                };
                let point = |p: &&Node| {
                    let said = p.child("v").map(|v| v.text.clone());
                    Some((p.attr("idx")?.parse().ok()?, said?))
                };
                list.all("pt").iter().filter_map(point).collect()
            };
            let series = plot
                .inner
                .iter()
                .filter(|s| s.name == "ser")
                .map(|s| {
                    let (cats, vals) = (points(s, "cat"), points(s, "val"));
                    let last = cats.keys().chain(vals.keys()).max().map_or(0, |m| m + 1);
                    (0..last.min(1000))
                        .map(|i| {
                            let value = vals.get(&i).and_then(|v| v.trim().parse().ok());
                            (low(cats.get(&i).map_or("", String::as_str)), value)
                        })
                        .collect()
                })
                .collect();
            out.push(Chart {
                kind: plot
                    .name
                    .trim_end_matches("Chart")
                    .trim_end_matches("3D")
                    .into(),
                upright: plot
                    .child("barDir")
                    .is_some_and(|d| d.attr("val").is_none_or(|v| v == "col")),
                series,
                percent: plot.all("showPercent").iter().any(|p| on(p, "val", true)),
                from: (number("row").unwrap_or(0), number("col").unwrap_or(0)),
            });
        }
    }
    Ok(out)
}

fn pivot(parts: &Parts, part: &str) -> Result<Pivot, String> {
    let node = parts.node(part)?;
    let links = parts.links(part);
    let cache = links.iter().find(|l| l.1 == "pivotCacheDefinition");
    let cache = parts.node(&cache.ok_or("a pivot table without its data")?.2)?;
    let fields: Vec<String> = cache
        .all("cacheField")
        .iter()
        .map(|f| low(&f.attr("name").unwrap_or_default()))
        .collect();
    let name =
        |i: Option<String>| -> Option<String> { fields.get(i?.parse::<usize>().ok()?).cloned() };
    let axes = ["rowFields", "colFields"].iter().flat_map(|a| node.all(a));
    let by = axes
        .flat_map(|a| a.all("field"))
        .filter_map(|f| name(f.attr("x")))
        .collect();
    let values = node
        .all("dataField")
        .iter()
        .filter_map(|d| {
            let how = d.attr("subtotal").unwrap_or_else(|| "sum".into());
            Some((name(d.attr("fld"))?, how))
        })
        .collect();
    let source = cache
        .all("worksheetSource")
        .first()
        .and_then(|s| Some((s.attr("sheet")?, Range::parse(&s.attr("ref")?)?)));
    Ok(Pivot {
        source,
        fields,
        by,
        values,
    })
}

// ----- asking -----

fn near(a: Option<f64>, b: f64, off: f64) -> bool {
    a.is_some_and(|a| (a - b).abs() <= off)
}

fn place(at: At) -> String {
    format!("{}{}", col_name(at.1), at.0 + 1)
}

/// A result that is asked for: the words of its label, the number and how
/// far it may be off.
type Wanted<'a> = (&'a [&'a str], f64, f64);

/// Whether a formula beside the label gives the number. Money paid may be
/// shown below zero where `signs` says so.
fn gives(book: &Book, others: &[&str], want: &Wanted<'_>, signs: bool) -> bool {
    let fits = |n: Option<f64>| near(if signs { n.map(f64::abs) } else { n }, want.1, want.2);
    let found = book.beside(want.0, others);
    found.iter().any(|(_, _, c)| c.formula && fits(c.number))
}

/// The workbook after some cells of a sheet were set.
fn changed(xlsx: &[u8], sheet: &str, cells: Value) -> Result<Book, String> {
    let change = json!({ "heseb": 1, "cells": { sheet: cells } }).to_string();
    let done = heseb::edit::edit(xlsx, &change, &Limits::default());
    Book::read(&done.map_err(|e| e.to_string())?.xlsx)
}

struct Sum<'a> {
    xlsx: &'a [u8],
    book: &'a Book,
    /// All the labels that matter.
    labels: &'a [&'a str],
    signs: bool,
}

impl Sum<'_> {
    /// The results as they are.
    fn results(&self, wanted: &[Wanted<'_>], out: &mut Vec<String>) {
        for w in wanted {
            if !gives(self.book, self.labels, w, self.signs) {
                out.push(format!("no formula beside {:?} gives {}", w.0[0], w.1));
            }
        }
    }

    /// An amount typed in beside its label, and what comes out when it is
    /// another one.
    fn input(
        &self,
        label: &[&str],
        now: f64,
        then: f64,
        wanted: &[Wanted<'_>],
        out: &mut Vec<String>,
    ) {
        let found = self.book.beside(label, self.labels);
        let typed: Vec<_> = found
            .iter()
            .filter(|(_, _, c)| !c.formula && near(c.number, now, 1e-9))
            .collect();
        if typed.is_empty() {
            out.push(format!("{now} does not stand beside {:?}", label[0]));
            return;
        }
        let follows = typed.iter().take(20).any(|(s, at, _)| {
            changed(self.xlsx, &s.name, json!({ place(*at): then }))
                .is_ok_and(|b| wanted.iter().all(|w| gives(&b, self.labels, w, self.signs)))
        });
        if !follows {
            out.push(format!(
                "the results are not right when {:?} is {then} instead of {now}",
                label[0]
            ));
        }
    }
}

// ----- the tasks -----

fn budget(xlsx: &[u8], book: &Book) -> Faults {
    let mut out = Vec::new();
    let labels = ["rent", "food", "transport", "total"];
    let s = Sum {
        xlsx,
        book,
        labels: &labels,
        signs: false,
    };
    let total = |n: f64| [(&["total"][..], n, 0.005)];
    s.results(&total(1739.5), &mut out);
    s.input(&["rent"], 1200.0, 1300.0, &total(1839.5), &mut out);
    s.input(&["food"], 450.5, 500.0, &total(1789.0), &mut out);
    s.input(&["transport"], 89.0, 100.0, &total(1750.5), &mut out);
    Ok(out)
}

fn rechnung(xlsx: &[u8], book: &Book) -> Faults {
    let mut out = Vec::new();
    let labels = [
        "stuhl",
        "stühle",
        "tisch",
        "netto",
        "mwst",
        "mehrwertsteuer",
        "umsatzsteuer",
        "brutto",
    ];
    let s = Sum {
        xlsx,
        book,
        labels: &labels,
        signs: false,
    };
    let sums = |net: f64| {
        [
            (&["netto"][..], net, 0.011),
            (
                &["mwst", "mehrwertsteuer", "umsatzsteuer"][..],
                net * 0.19,
                0.011,
            ),
            (&["brutto"][..], net * 1.19, 0.011),
        ]
    };
    s.results(&sums(509.7), &mut out);
    s.input(&["stuhl", "stühle"], 89.9, 100.0, &sums(540.0), &mut out);
    s.input(&["stuhl", "stühle"], 3.0, 4.0, &sums(599.6), &mut out);
    s.input(&["tisch"], 240.0, 300.0, &sums(569.7), &mut out);
    s.input(&["tisch"], 1.0, 2.0, &sums(749.7), &mut out);
    Ok(out)
}

const MONTHS: [(&str, f64); 3] = [("january", 412.0), ("february", 388.0), ("march", 455.0)];

fn sales(_: &[u8], book: &Book) -> Faults {
    let mut out = Vec::new();
    let inside = |s: &Sheet, t: &Table| {
        let r = t.range;
        // Under the headings the three months and the totals.
        t.totals
            && r.rows() == 5
            && MONTHS.iter().zip(r.r1 + 1..).all(|((m, n), row)| {
                let cols = r.c1..=r.c2;
                let says = |c| s.text((row, c)).starts_with(&m[..3]);
                cols.clone().any(says) && cols.clone().any(|c| near(s.number((row, c)), *n, 1e-9))
            })
            && (r.c1..=r.c2).any(|c| {
                let sum = s.cells.get(&(r.r2, c));
                let column = near(s.number((r.r1 + 1, c)), 412.0, 1e-9);
                column && sum.is_some_and(|x| x.formula && near(x.number, 1255.0, 1e-9))
            })
    };
    let found = book
        .sheets
        .iter()
        .flat_map(|s| s.tables.iter().map(move |t| (s, t)))
        .find(|(s, t)| inside(s, t));
    let Some((sheet, table)) = found else {
        return Ok(vec![
            "no table holds the three months with their sales and a totals row with the sum".into(),
        ]);
    };
    let drawn = |c: &&Chart| {
        c.series.len() == 1
            && c.series[0].len() == 3
            && c.series[0]
                .iter()
                .zip(MONTHS)
                .all(|((cat, v), (m, n))| cat.starts_with(&m[..3]) && near(*v, n, 1e-9))
    };
    match sheet.charts.iter().find(drawn) {
        None => {
            out.push("no chart beside the table shows the three months and nothing else".into())
        }
        Some(c) if c.kind != "bar" || !c.upright => out.push("the chart has no columns".into()),
        Some(c) if c.from.0 <= table.range.r2 && c.from.1 <= table.range.c2 => {
            out.push("the chart lies over the table".into());
        }
        _ => {}
    }
    Ok(out)
}

fn umsatz(_: &[u8], book: &Book) -> Faults {
    let mut out = Vec::new();
    let charts: Vec<&Chart> = book.sheets.iter().flat_map(|s| &s.charts).collect();
    let [c] = charts[..] else {
        return Ok(vec![format!("there are {} charts, not one", charts.len())]);
    };
    if c.kind != "pie" {
        out.push(format!("the chart is a {}, not a pie", c.kind));
    }
    let points = c.series.first().map_or(&[][..], Vec::as_slice);
    if c.series.len() != 1 || points.len() != 3 {
        out.push(format!("the chart has {} slices, not 3", points.len()));
    }
    let sum: f64 = points.iter().filter_map(|p| p.1).sum();
    for (name, share) in [("süd", 45.0), ("nord", 35.0), ("west", 20.0)] {
        let mut found = points.iter().filter(|p| p.0.contains(name));
        if !found
            .next()
            .is_some_and(|p| near(p.1.map(|v| v / sum * 100.0), share, 0.01))
        {
            out.push(format!("{name} does not have {share} percent"));
        }
    }
    if !c.percent {
        out.push("the percentages are not shown".into());
    }
    Ok(out)
}

fn pivots(_: &[u8], book: &Book) -> Faults {
    let orders = [
        ("north", "desk", 640.0),
        ("north", "chair", 720.0),
        ("south", "desk", 320.0),
        ("south", "lamp", 180.0),
        ("north", "lamp", 90.0),
    ];
    let all: Vec<(&Sheet, &Pivot)> = book
        .sheets
        .iter()
        .flat_map(|s| s.pivots.iter().map(move |p| (s, p)))
        .collect();
    let [(shown, p)] = all[..] else {
        return Ok(vec![format!(
            "there are {} pivot tables, not one",
            all.len()
        )]);
    };
    let mut out = Vec::new();
    let Some((name, r)) = &p.source else {
        return Ok(vec!["the pivot table does not say what it sums up".into()]);
    };
    let Some(data) = book.sheet(name) else {
        return Ok(vec![
            "the pivot table sums up a sheet that is not there".into(),
        ]);
    };
    if low(&data.name) == low(&shown.name) {
        out.push("the orders and the pivot table stand on one sheet".into());
    }
    let col = |f: &str| (r.c1..=r.c2).find(|c| data.text((r.r1, *c)) == f);
    let (Some(region), Some(product), Some(amount)) =
        (col("region"), col("product"), col("amount"))
    else {
        return Ok(vec![
            "the source does not have the headings Region, Product and Amount".into(),
        ]);
    };
    let mut rows: Vec<(String, String, f64)> = (r.r1 + 1..=r.r2.min(r.r1 + 1000))
        .map(|row| {
            let n = data.number((row, amount)).unwrap_or(f64::NAN);
            (data.text((row, region)), data.text((row, product)), n)
        })
        .filter(|row| !(row.0.is_empty() && row.1.is_empty() && row.2.is_nan()))
        .collect();
    for (a, b, n) in orders {
        match rows.iter().position(|x| x.0 == a && x.1 == b && x.2 == n) {
            Some(i) => drop(rows.remove(i)),
            None => out.push(format!("the order {a} {b} {n} is not summed up")),
        }
    }
    if !rows.is_empty() {
        out.push(format!(
            "{} more rows than the orders are summed up",
            rows.len()
        ));
    }
    if p.by.first().map(String::as_str) != Some("region") || !p.fields.contains(&"amount".into()) {
        out.push("the pivot table is not by Region".into());
    }
    if p.values != [("amount".to_owned(), "sum".to_owned())] {
        out.push("the pivot table does not show the sum of Amount and only that".into());
    }
    for (label, sum) in [("north", 1450.0), ("south", 500.0)] {
        let words = [label];
        let found = book.beside(&words, &[]);
        if !found
            .iter()
            .any(|(s, _, c)| s.name == shown.name && near(c.number, sum, 1e-9))
        {
            out.push(format!("the pivot table does not give {sum} for {label}"));
        }
    }
    Ok(out)
}

/// A formula of a rule, written for the first cell of its range, as another
/// cell has it.
fn moved(formula: &str, rows: i64, cols: i64) -> Option<String> {
    let mut out = String::new();
    let mut rest = formula;
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        if c == '"' || c == '\'' {
            let end = rest[1..].find(c)? + 2;
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            before = c;
            continue;
        }
        let word = before.is_alphanumeric() || "_.$".contains(before);
        if let Some(((cell, col_fixed, row_fixed), after)) =
            parse_cell_prefix(rest).filter(|_| !word)
        {
            let part = after.starts_with(|c: char| c.is_alphanumeric() || "_.(!".contains(c));
            if !part {
                let row = i64::from(cell.row) + if row_fixed { 0 } else { rows };
                let col = i64::from(cell.col) + if col_fixed { 0 } else { cols };
                out.push_str(&place((u32::try_from(row).ok()?, u32::try_from(col).ok()?)));
                rest = after;
                before = '0';
                continue;
            }
        }
        out.push(c);
        before = c;
        rest = &rest[c.len_utf8()..];
    }
    Some(out)
}

fn ranges(n: &Node) -> Vec<Range> {
    let all = n.attr("sqref").unwrap_or_default();
    all.split_whitespace().filter_map(Range::parse).collect()
}

fn holds(r: &Range, at: At) -> bool {
    (r.r1..=r.r2).contains(&at.0) && (r.c1..=r.c2).contains(&at.1)
}

/// What a list offers for choosing.
fn offered(book: &Book, sheet: &Sheet, list: &str) -> Vec<String> {
    let list = list.trim().trim_start_matches('=');
    if let Some(inner) = list.strip_prefix('"').and_then(|l| l.strip_suffix('"')) {
        return inner.split(',').map(low).collect();
    }
    let place = book
        .names
        .get(&list.to_lowercase())
        .map_or(list, String::as_str);
    let (sheet, range) = match place.rsplit_once('!') {
        Some((s, r)) => (book.sheet(&s.trim_matches('\'').replace("''", "'")), r),
        None => (Some(sheet), place),
    };
    let (Some(sheet), Some(r)) = (sheet, Range::parse(&range.replace('$', ""))) else {
        return Vec::new();
    };
    sheet
        .cells
        .iter()
        .filter(|(at, _)| holds(&r, **at))
        .map(|(_, c)| low(&c.text))
        .collect()
}

fn aufgaben(xlsx: &[u8], book: &Book) -> Faults {
    const WORDS: [&str; 3] = ["offen", "läuft", "fertig"];
    let heads = book.labels(&["aufgabe"]).find_map(|(s, (row, _))| {
        let col = |w: &str| {
            let mut cells = s.cells.range((row, 0)..(row + 1, 0));
            cells.find(|c| low(&c.1.text).starts_with(w)).map(|c| c.0.1)
        };
        Some((s, row, [col("aufgabe")?, col("status")?, col("fällig")?]))
    });
    let Some((sheet, head, [task, status, due])) = heads else {
        return Ok(vec![
            "no row has the headings Aufgabe, Status and Fällig".into(),
        ]);
    };
    let mut out = Vec::new();
    let rows: Vec<u32> = (head + 1..head + 1000)
        .filter(|r| !sheet.text((*r, task)).is_empty())
        .collect();
    if rows.len() != 2 {
        out.push(format!("there are {} examples, not 2", rows.len()));
    }
    for r in &rows {
        if !WORDS.contains(&sheet.text((*r, status)).as_str()) {
            out.push(format!(
                "the status in {} is none of the three",
                place((*r, status))
            ));
        }
        if !sheet.cells.contains_key(&(*r, due)) {
            out.push(format!("{} says nothing", place((*r, due))));
        }
    }
    // ----- choosing -----
    let lists = sheet.node.all("dataValidation");
    for r in &rows {
        let at = (*r, status);
        let Some(v) = lists
            .iter()
            .find(|v| ranges(v).iter().any(|r| holds(r, at)))
        else {
            out.push(format!("nothing says what may stand in {}", place(at)));
            continue;
        };
        let mut may = match v.child("formula1") {
            Some(f) if v.attr("type").as_deref() == Some("list") => offered(book, sheet, &f.said()),
            _ => Vec::new(),
        };
        may.sort();
        let mut want = WORDS.map(str::to_owned);
        want.sort();
        if may != want {
            out.push(format!("{} offers {may:?}", place(at)));
        }
        let stops = v.attr("errorStyle").is_none_or(|e| e == "stop");
        if !stops || !on(v, "showErrorMessage", false) {
            out.push(format!("{} takes other words, too", place(at)));
        }
    }
    // ----- turning green -----
    struct Rule {
        first: At,
        ranges: Vec<Range>,
        formula: String,
        fill: [u8; 3],
        rank: i64,
    }
    let mut rules: Vec<Rule> = Vec::new();
    for block in sheet.node.all("conditionalFormatting") {
        let ranges = ranges(block);
        let Some(first) = ranges
            .iter()
            .map(|r| (r.r1, r.c1))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
        else {
            continue;
        };
        for rule in block.all("cfRule") {
            let look = rule.attr("dxfId").and_then(|d| d.parse::<usize>().ok());
            let Some(fill) = look.and_then(|d| *book.fills.get(d)?) else {
                continue;
            };
            let Some(f) = rule.child("formula").map(Node::said) else {
                continue;
            };
            let formula = match (
                rule.attr("type").as_deref(),
                rule.attr("operator").as_deref(),
            ) {
                (Some("cellIs"), Some("equal")) => format!("{}=({f})", place(first)),
                (Some("cellIs"), _) => continue,
                _ => f,
            };
            let rank = rule
                .attr("priority")
                .and_then(|p| p.parse().ok())
                .unwrap_or(0);
            rules.push(Rule {
                first,
                ranges: ranges.clone(),
                formula,
                fill,
                rank,
            });
        }
    }
    rules.sort_by_key(|r| r.rank);
    rules.truncate(20);
    let green = |c: [u8; 3]| c[1] > c[0] && c[1] > c[2];
    for r in &rows {
        for word in WORDS {
            let mut cells = serde_json::Map::new();
            cells.insert(place((*r, status)), json!(word));
            // Each rule is asked for each cell, far out on the sheet.
            let mut asked: Vec<(usize, At, u32)> = Vec::new();
            for (k, col) in [task, status, due].into_iter().enumerate() {
                for rule in rules
                    .iter()
                    .filter(|x| x.ranges.iter().any(|x| holds(x, (*r, col))))
                {
                    let (rows, cols) = (
                        i64::from(*r) - i64::from(rule.first.0),
                        i64::from(col) - i64::from(rule.first.1),
                    );
                    if let Some(f) = moved(&rule.formula, rows, cols) {
                        let at = (9000 + asked.len() as u32, 900);
                        cells.insert(place(at), json!({ "formula": format!("=IF({f},1,0)") }));
                        asked.push((k, at, u32::from(green(rule.fill))));
                    }
                }
            }
            let after = changed(xlsx, &sheet.name, Value::Object(cells))?;
            let after = after.sheet(&sheet.name).ok_or("the sheet is gone")?;
            let turns = [0, 1, 2].map(|k| {
                let mut mine = asked.iter().filter(|a| a.0 == k);
                mine.find(|a| after.number(a.1) == Some(1.0))
                    .is_some_and(|a| a.2 == 1)
            });
            if word == "fertig" && turns != [true; 3] {
                out.push(format!(
                    "row {} does not turn green as a whole when it is fertig",
                    r + 1
                ));
            } else if word != "fertig" && turns != [false; 3] {
                out.push(format!("row {} is green when it is {word}", r + 1));
            }
        }
    }
    Ok(out)
}

fn loan(xlsx: &[u8], book: &Book) -> Faults {
    let mut out = Vec::new();
    let labels = ["amount", "loan", "principal", "payment", "interest"];
    let s = Sum {
        xlsx,
        book,
        labels: &labels,
        signs: true,
    };
    let results = |amount: f64| {
        let rate = 0.036 / 12.0;
        let payment = amount * rate / (1.0 - f64::powi(1.0 + rate, -120));
        [
            (&["payment"][..], payment, 0.006),
            // Some round each payment first.
            (&["interest"][..], payment * 120.0 - amount, 0.7),
        ]
    };
    s.results(&results(200_000.0), &mut out);
    let amount = ["amount", "loan", "principal"];
    s.input(&amount, 200_000.0, 250_000.0, &results(250_000.0), &mut out);
    Ok(out)
}

fn edit(_: &[u8], book: &Book) -> Faults {
    let given = parts::example("table").map_err(|e| format!("{e:?}"))?;
    let given = heseb::render(given, &Limits::default()).map_err(|e| e.to_string())?;
    let old = Book::read(&given.xlsx)?;
    let mut out = Vec::new();
    let names = |b: &Book| b.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
    let (was, is) = (&old.sheets[0], &book.sheets[0]);
    let (before, [now]) = (&was.tables[0], &is.tables[..]) else {
        return Ok(vec!["there is not one table on the first sheet".into()]);
    };
    if names(&old) != names(book) || now.name != before.name || now.style != before.style {
        out.push("a name or the look of the table is another one".into());
    }
    let r = now.range;
    if (r.r1, r.c1, r.r2, r.c2) != (0, 0, before.range.r2 + 1, before.range.c2) || !now.totals {
        return Ok(vec![
            "the table does not have one row more, with its totals below".into(),
        ]);
    }
    let row = |s: &Sheet, r: u32| -> Vec<Option<Cell>> {
        (0..5).map(|c| s.cells.get(&(r, c)).cloned()).collect()
    };
    let is_new = |r: &u32| is.text((*r, 1)) == "shelf";
    let Some(new) = (1..r.r2).find(is_new) else {
        return Ok(vec!["no row of the table holds the Shelf".into()]);
    };
    // 15 December 2026.
    let order = [46371.0, f64::NAN, 1.0, 150.0, 150.0];
    for (c, want) in order.iter().enumerate().filter(|o| o.0 != 1) {
        let at = (new, c as u32);
        if !near(is.number(at), *want, 1e-9) {
            out.push(format!("{} is not {want}", place(at)));
        }
    }
    let (first, added) = (row(was, 1), row(is, new));
    let look = |r: &[Option<Cell>]| -> Vec<Option<(String, bool)>> {
        r.iter()
            .map(|c| c.as_ref().map(|c| (c.format.clone(), c.formula)))
            .collect()
    };
    if look(&first) != look(&added) {
        out.push("the new row does not look or calculate like the others".into());
    }
    let others = (0..r.r2).filter(|r| *r != new);
    if others
        .zip(0..before.range.r2)
        .any(|(now, then)| row(is, now) != row(was, then))
    {
        out.push("something else in the table was changed".into());
    }
    for (c, want) in [(2, 16.0), (4, 1686.7)] {
        let sum = is.cells.get(&(r.r2, c));
        if !sum.is_some_and(|x| x.formula && near(x.number, want, 1e-6)) {
            out.push(format!("the total in {} is not {want}", place((r.r2, c))));
        }
    }
    let pane = |s: &Sheet| s.node.all("pane").first().map(|p| p.attrs.clone());
    if is.cells.keys().any(|at| !holds(&r, *at)) || pane(was) != pane(is) {
        out.push("something was changed outside the table".into());
    }
    Ok(out)
}

fn mend(xlsx: &[u8], book: &Book) -> Faults {
    let mut out = Vec::new();
    if book.sheets.len() != 1 || low(&book.sheets[0].name) != "costs" {
        out.push("there is another sheet than Costs".into());
    }
    let labels = ["paper", "ink", "post", "total"];
    let s = Sum {
        xlsx,
        book,
        labels: &labels,
        signs: false,
    };
    let total = |n: f64| [(&["total"][..], n, 1e-6)];
    s.results(&total(70.0), &mut out);
    s.input(&["paper"], 12.5, 20.5, &total(78.0), &mut out);
    s.input(&["ink"], 48.0, 50.0, &total(72.0), &mut out);
    s.input(&["post"], 9.5, 10.5, &total(71.0), &mut out);
    let bold = |(s, at): (&Sheet, At)| s.cells[&at].bold;
    if !book.labels(&["total"]).any(bold) {
        out.push("Total is not bold, as it was meant to be".into());
    }
    Ok(out)
}

/// What is wrong with a workbook that was made for a task.
pub fn score(task: &Value, xlsx: &[u8]) -> Faults {
    let rule = match task["id"].as_str() {
        Some("budget") => budget,
        Some("rechnung") => rechnung,
        Some("sales") => sales,
        Some("umsatz") => umsatz,
        Some("pivot") => pivots,
        Some("aufgaben") => aufgaben,
        Some("loan") => loan,
        Some("edit") => edit,
        Some("mend") => mend,
        _ => return Err("no rule for this task".into()),
    };
    let book = Book::read(xlsx)?;
    if book.sheets.is_empty() {
        return Err("there is no sheet with cells".into());
    }
    rule(xlsx, &book)
}

fn run() -> Result<bool, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let find = |id: &str| {
        let all = tasks();
        let ids: Vec<String> = all.iter().map(|t| t["id"].to_string()).collect();
        let one = all.into_iter().find(|t| t["id"] == id);
        one.ok_or_else(|| format!("no task {id}; there are {}", ids.join(", ")))
    };
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [id, path] => {
            let task = find(id)?;
            let xlsx = std::fs::read(path).map_err(|e| e.to_string())?;
            let lacks = score(&task, &xlsx)?;
            for l in &lacks {
                println!("{l}");
            }
            Ok(lacks.is_empty())
        }
        _ => Err("usage: score <task> <file.xlsx>".into()),
    }
}

#[allow(dead_code)]
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("score: {e}");
            ExitCode::from(2)
        }
    }
}
