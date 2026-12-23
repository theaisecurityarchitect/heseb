//! Formulas and names that point to cells in which nothing stands: mostly a
//! slip by a row or a column. Excel counts such cells as 0 and says nothing.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::ast::{AreaKind, BinOp, Expr, Ref, SheetRef};
use super::engine::Engine;
use super::value::{AreaRef, Value, general};
use crate::addr::{CellRef, Range, quote_sheet};
use crate::decode::Problem;

/// How many are told one by one.
const MOST_TOLD: usize = 10;

/// How many places all questions together look at.
const MAX_WORK: u64 = 5_000_000;

/// The functions that ask whether something stands in a cell, or count it.
/// Who asks knows that there may be nothing.
const ASKS: &[&str] = &[
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "ISBLANK",
    "ISERROR",
    "ISLOGICAL",
    "ISNUMBER",
    "ISNONTEXT",
    "ISTEXT",
    "LEN",
    "N",
    "T",
    "TRIM",
    "TYPE",
];

/// Those that take a place, not what it holds.
const PLACES: &[&str] = &[
    "AREAS",
    "CELL",
    "COLUMN",
    "COLUMNS",
    "FORMULATEXT",
    "GETPIVOTDATA",
    "ISFORMULA",
    "ISREF",
    "ROW",
    "ROWS",
    "SHEET",
    "SHEETS",
];

/// The cells a reference names, on one sheet.
fn area(r: &Ref, eng: &Engine, sheet: u32) -> Option<AreaRef> {
    let sheet = match &r.sheet {
        None => sheet,
        Some(SheetRef::One(name)) => eng.sheet_by_name(name)?,
        Some(SheetRef::Span(..)) => return None,
    };
    Some(AreaRef {
        sheet,
        range: r.area.range,
    })
}

/// What a formula reads: cells, or cells by a name.
#[derive(Clone, Copy)]
enum Read<'e> {
    Cells(&'e Ref),
    Name(&'e str),
}

/// What a formula takes for granted, from the left, and what it asks about:
/// whether something stands there.
fn taken(expr: &Expr) -> (Vec<Read<'_>>, Vec<Read<'_>>) {
    let (mut out, mut asked) = (Vec::new(), Vec::new());
    // An expression, and whether it is asked what stands there.
    let mut stack: Vec<(&Expr, bool)> = vec![(expr, false)];
    let is_nothing = |e: &Expr| matches!(e.unparen(), Expr::Str(s) if s.is_empty());
    let is_zero = |e: &Expr| matches!(e.unparen(), Expr::Num(n) if *n == 0.0);
    // The cells that LET gives a name.
    let mut let_as: Vec<(&str, &Expr)> = Vec::new();
    let is_plain = |e: &Expr| matches!(e.unparen(), Expr::Ref(_) | Expr::Name(_));
    while let Some((e, asks)) = stack.pop() {
        let list = if asks { &mut asked } else { &mut out };
        match e {
            Expr::Ref(r) => list.push(Read::Cells(r)),
            Expr::Name(n) => list.push(Read::Name(n)),
            Expr::Unary(_, a) | Expr::Paren(a) => stack.push((a, asks)),
            // The ends of a range, which holds more than they do.
            Expr::Binary(BinOp::Range, ..) => {}
            Expr::Binary(op, a, b) => {
                let compares = matches!(
                    op,
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
                );
                let asks_of = |x: &Expr, y: &Expr| {
                    asks || compares && (is_nothing(y) || is_plain(x) && is_zero(y))
                };
                stack.extend([(&**a, asks_of(a, b)), (&**b, asks_of(b, a))]);
            }
            Expr::Apply(f, args) => {
                stack.push((f, asks));
                stack.extend(args.iter().map(|a| (a, asks)));
            }
            Expr::Call(name, args) => {
                let name = name.as_str();
                if PLACES.contains(&name) {
                    continue;
                }
                // Those that count, by the number of what they do.
                let counts = matches!(name, "SUBTOTAL" | "AGGREGATE")
                    && matches!(args.first(), Some(Expr::Num(n)) if [2.0, 3.0, 102.0, 103.0].contains(n));
                let asks = asks || counts || ASKS.contains(&name);
                if let ("LET", false) = (name, asks) {
                    for pair in args.as_chunks::<2>().0 {
                        if let (Expr::Name(n), true) = (&pair[0], is_plain(&pair[1])) {
                            let_as.push((n, &pair[1]));
                        }
                    }
                }
                for (i, a) in args.iter().enumerate() {
                    let asks = asks
                        || match name {
                            // IF(A1, …) asks whether there is something.
                            "IF" => i == 0 && is_plain(a),
                            // The ranges, not what is looked for in them.
                            "COUNTIF" => i == 0,
                            "COUNTIFS" => i % 2 == 0,
                            "EXACT" => args.iter().any(is_nothing),
                            _ => false,
                        };
                    if (name, i) != ("OFFSET", 0) {
                        stack.push((a, asks));
                    }
                }
            }
            _ => {}
        }
    }
    // What is asked about a name of LET is asked about its cells.
    if !let_as.is_empty() {
        let names: HashSet<String> = (asked.iter())
            .filter_map(|r| match r {
                Read::Name(n) => Some(n.to_lowercase()),
                Read::Cells(_) => None,
            })
            .collect();
        for (n, cells) in let_as {
            if names.contains(&n.to_lowercase()) {
                match cells.unparen() {
                    Expr::Ref(r) => asked.push(Read::Cells(r)),
                    Expr::Name(n) => asked.push(Read::Name(n)),
                    _ => {}
                }
            }
        }
    }
    out.reverse();
    (out, asked)
}

/// One thing to tell: who points to empty cells, and how many more do.
struct Told {
    who: String,
    more: usize,
    path: String,
    area: AreaRef,
    /// The cells as they are written.
    cells: String,
    from: Option<(u32, CellRef)>,
}

/// A name that stands for cells.
struct Named {
    name: String,
    path: String,
    area: AreaRef,
    cells: String,
    key: usize,
}

/// Says whether cells are left empty for somebody to fill in, and how many
/// places it looked at.
pub(crate) type Open<'e> = &'e mut dyn FnMut(AreaRef) -> (bool, u64);

/// The cells of an area that are looked at to see whether one is open: all of
/// a small one, else the first and the last.
pub(crate) fn looked_at(a: AreaRef) -> Vec<CellRef> {
    let r = a.range;
    if r.area() > 1000 {
        return vec![r.first(), r.last()];
    }
    let rows = r.r1..=r.r2;
    rows.flat_map(|row| (r.c1..=r.c2).map(move |col| CellRef::new(row, col)))
        .collect()
}

/// Gathers what points to empty cells.
pub(crate) struct Empties<'e> {
    eng: &'e Engine,
    open: Open<'e>,
    /// Whether names are told where a formula reads them.
    by_name: bool,
    known: HashMap<(u32, Range), bool>,
    /// See [`Self::learn`].
    lists: HashSet<(u32, u32, u32)>,
    work: u64,
    names: Vec<Named>,
    /// The names some formula asks about, by the place of what they mean.
    asked: HashSet<usize>,
    told: Vec<Told>,
    by_area: HashMap<(u32, Range), usize>,
    by_path: HashMap<Arc<str>, usize>,
    /// How many formulas are not told one by one.
    rest: usize,
}

impl<'e> Empties<'e> {
    pub(crate) fn new(eng: &'e Engine, open: Open<'e>, by_name: bool) -> Self {
        Self {
            eng,
            open,
            by_name,
            known: HashMap::new(),
            lists: HashSet::new(),
            work: 0,
            names: Vec::new(),
            asked: HashSet::new(),
            told: Vec::new(),
            by_area: HashMap::new(),
            by_path: HashMap::new(),
            rest: 0,
        }
    }

    fn is_empty(&mut self, a: AreaRef) -> bool {
        if let Some(known) = self.known.get(&(a.sheet, a.range)) {
            return *known;
        }
        if self.work > MAX_WORK {
            return false;
        }
        let (mut empty, work) = self.eng.is_empty(a);
        self.work += work;
        if empty {
            let (open, work) = (self.open)(a);
            self.work += work;
            empty = !open;
        }
        self.known.insert((a.sheet, a.range), empty);
        empty
    }

    /// The columns of a cell that a formula reads in its own row and of the
    /// formula.
    fn beside(r: &Ref, a: AreaRef, sheet: u32, cell: CellRef) -> Option<(u32, u32, u32)> {
        let own = r.area.kind == AreaKind::Cell && a.sheet == sheet && a.range.r1 == cell.row;
        own.then_some((sheet, cell.col, a.range.c1))
    }

    /// Notes what a formula reads in its own row, if something stands there.
    /// Where another formula of its column reads the same way, an empty cell
    /// is a gap in a list. Asked of all formulas before [`Self::formula`].
    pub(crate) fn learn(&mut self, expr: &Expr, sheet: u32, cell: CellRef) {
        if self.work > MAX_WORK {
            return;
        }
        let reads = taken(expr).0;
        self.work += reads.len() as u64;
        for r in reads {
            let Read::Cells(r) = r else { continue };
            let Some(a) = area(r, self.eng, sheet) else {
                continue;
            };
            if let Some(key) = Self::beside(r, a, sheet, cell) {
                if !self.lists.contains(&key) && !self.eng.is_empty(a).0 {
                    self.lists.insert(key);
                }
            }
        }
    }

    /// Notes what a name stands for, if that is cells.
    pub(crate) fn name(&mut self, name: &str, expr: &Arc<Expr>, sheet: u32, path: &str) {
        let Expr::Ref(r) = expr.unparen() else {
            return;
        };
        if let Some(a) = area(r, self.eng, sheet).filter(|a| self.is_empty(*a)) {
            self.names.push(Named {
                name: name.to_owned(),
                path: path.to_owned(),
                area: a,
                cells: cells(r),
                key: Arc::as_ptr(expr) as usize,
            });
        }
    }

    /// Looks at what a formula reads.
    pub(crate) fn formula(&mut self, expr: &Expr, sheet: u32, cell: CellRef, path: &Arc<str>) {
        if self.work > MAX_WORK {
            return;
        }
        let (reads, asked) = taken(expr);
        self.work += (reads.len() + asked.len()) as u64;
        let eng = self.eng;
        // The cells, how the formula calls them, and a name's own place.
        let of = |r: Read<'_>| match r {
            Read::Cells(r) => Some((area(r, eng, sheet)?, cells(r), 0)),
            Read::Name(n) => {
                let def = eng.name(n, sheet)?;
                let Expr::Ref(r) = def.expr.unparen() else {
                    return None;
                };
                let a = area(r, eng, def.scope.unwrap_or(sheet))?;
                Some((a, cells(r), Arc::as_ptr(&def.expr) as usize))
            }
        };
        let mut seen: Vec<AreaRef> = Vec::new();
        for r in asked {
            if let Some((a, _, key)) = of(r) {
                self.asked.insert(key);
                seen.push(a);
            }
        }
        for read in reads {
            if matches!(read, Read::Name(_)) && !self.by_name {
                continue;
            }
            let Some((a, cells, _)) = of(read) else {
                continue;
            };
            if !self.is_empty(a) {
                continue;
            }
            self.work += seen.len() as u64;
            let within = |s: &AreaRef| {
                s.sheet == a.sheet
                    && s.range.contains(a.range.first())
                    && s.range.contains(a.range.last())
            };
            if seen.iter().any(within) {
                continue;
            }
            if let Read::Cells(r) = read {
                let key = Self::beside(r, a, sheet, cell);
                if key.is_some_and(|k| self.lists.contains(&k)) {
                    continue;
                }
            }
            // A formula filled down is told once, and so are empty cells.
            let same = (self.by_path.get(path)).or_else(|| self.by_area.get(&(a.sheet, a.range)));
            if let Some(&i) = same {
                self.told[i].more += 1;
                return;
            }
            if self.told.len() >= MOST_TOLD {
                self.rest += 1;
                return;
            }
            self.by_path.insert(Arc::clone(path), self.told.len());
            self.by_area.insert((a.sheet, a.range), self.told.len());
            let who = match read {
                Read::Cells(_) => format!("the formula in {cell} reads"),
                Read::Name(n) => format!("the formula in {cell} reads \"{n}\", which stands for"),
            };
            self.told.push(Told {
                who,
                more: 0,
                path: path.to_string(),
                area: a,
                cells,
                from: Some((sheet, cell)),
            });
            return;
        }
    }

    /// The warnings.
    pub(crate) fn warnings(self) -> Vec<Problem> {
        let names = self.names.into_iter();
        let mut names: Vec<Told> = names
            .filter(|n| !self.asked.contains(&n.key))
            .map(|n| Told {
                who: format!("the name \"{}\" stands for", n.name),
                more: 0,
                path: n.path,
                area: n.area,
                cells: n.cells,
                from: None,
            })
            .collect();
        let more_names = names.len().saturating_sub(MOST_TOLD);
        names.truncate(MOST_TOLD);
        let mut out = Vec::new();
        for t in names.iter().chain(&self.told) {
            let sheet = |cells: &str| {
                if t.from.is_some_and(|f| f.0 == t.area.sheet) {
                    cells.to_owned()
                } else {
                    let name = &self.eng.sheets[t.area.sheet as usize].name;
                    format!("{}!{cells}", quote_sheet(name))
                }
            };
            let what = match t.area.range.area() {
                1 => "which is empty",
                _ => "where every cell is empty",
            };
            let more = match t.more {
                0 => String::new(),
                1 => "; one more formula does the like".into(),
                n => format!("; {n} more formulas do the like"),
            };
            let near = self
                .eng
                .close_to(t.area, t.from)
                .and_then(|(at, v)| match v {
                    Value::Num(n) => Some(format!(
                        "{} close by holds {}",
                        sheet(&at.to_string()),
                        general(*n)
                    )),
                    _ => None,
                });
            out.push(Problem {
                path: t.path.clone(),
                message: format!("{} {}, {what}{more}", t.who, sheet(&t.cells)),
                hint: Some(near.unwrap_or_else(|| {
                    "Excel takes empty cells as 0; if they are to be filled in later, all is well"
                        .into()
                })),
            });
        }
        for (n, what) in [
            (more_names, "names stand for"),
            (self.rest, "formulas read"),
        ] {
            if n > 0 {
                out.push(Problem {
                    path: String::new(),
                    message: format!("{n} more {what} cells that are empty"),
                    hint: None,
                });
            }
        }
        out
    }
}

/// The cells of a reference, without its sheet and the signs that fix it.
fn cells(r: &Ref) -> String {
    let mut a = r.area;
    a.abs = [false; 4];
    a.to_string()
}
