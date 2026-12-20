//! Calculates one formula.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::ast::{AreaKind, BinOp, ErrKind, Expr, Ref, SheetRef, TableItem, TableRef, UnOp};
use super::engine::{Engine, MAX_ARRAY_CELLS, MAX_HELD, R, Stop};
use super::functions::{self, Kind};
use super::order::Asked;
use super::value::{
    AreaRef, Array, Lambda, MAX_FUNCTIONS, Places, Value, compare_for, general, length,
    parse_number, whole,
};
use crate::addr::{CellRef, Range};

/// How many expressions may be under way inside each other, through functions,
/// names and calls of `LAMBDA`. Each takes stack.
const MAX_FRAMES: u32 = 256;
/// What a call of a `LAMBDA` counts on top, because more of Heseb's own
/// functions lie between its expressions.
const CALL_FRAMES: u32 = 2;
/// How deep functions made with `LAMBDA` may lie in each other.
const MAX_NESTED: u32 = 200;
/// Stands behind a parameter that was left out. No name is written so.
const LEFT_OUT: &str = "?";

/// The state of the calculation of one formula.
pub struct Cx<'e> {
    /// The workbook.
    pub eng: &'e Engine,
    /// The sheet of the formula.
    pub sheet: u32,
    /// The sheet its cell is on, also while a name of another sheet is read.
    pub home: u32,
    /// The cell of the formula.
    pub cell: CellRef,
    /// The table the formula stands in.
    pub table: Option<u32>,
    scope: Vec<(String, Value)>,
    frames: u32,
    /// The cells of the arrays that wait for the function they are
    /// arguments of, all the way up.
    held: Cell<usize>,
}

impl<'e> Cx<'e> {
    /// A fresh state for the formula in `cell`.
    pub fn new(eng: &'e Engine, sheet: u32, cell: CellRef, table: Option<u32>) -> Self {
        Self {
            eng,
            sheet,
            home: sheet,
            cell,
            table,
            scope: Vec::new(),
            frames: 0,
            held: Cell::new(0),
        }
    }

    /// Gives a name a value, as `LET` does, for what is calculated next.
    pub fn bind(&mut self, name: &str, v: Value) {
        self.scope.push((name.to_owned(), v));
    }

    /// Calculates a formula to what its cell shows: a value or an array.
    pub fn eval_top(&mut self, e: &Expr) -> R<Value> {
        let v = self.eval(e)?;
        match v {
            Value::Ref(a) if a.range.area() == 1 => self.eng.cell(a.sheet, a.range.r1, a.range.c1),
            Value::Ref(a) => Ok(Value::Array(Arc::new(self.eng.to_array(a)?))),
            Value::Refs(_) => Ok(Value::Err(ErrKind::Value)),
            Value::Places(p) => Ok(Value::Array(Arc::new(p.values()))),
            other => Ok(other),
        }
    }

    /// Calculates an expression. References stay references.
    pub fn eval(&mut self, e: &Expr) -> R<Value> {
        self.eng.tick(1)?;
        if self.frames >= MAX_FRAMES {
            return Err(Stop::Unknown(
                "the formula goes deeper into itself than Heseb follows".into(),
            ));
        }
        self.frames += 1;
        let held = self.held.get();
        let out = self.eval_inside(e);
        self.frames -= 1;
        // What was held inside is gone but for the result.
        self.held.set(held);
        if let Ok(v) = &out {
            self.hold_value(v)?;
        }
        out
    }

    fn eval_inside(&mut self, e: &Expr) -> R<Value> {
        match e {
            Expr::Num(n) => Ok(Value::Num(*n)),
            Expr::Str(s) => Ok(Value::text(s)),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Error(k) => Ok(Value::Err(*k)),
            Expr::Missing => Ok(Value::Empty),
            Expr::Paren(inner) => self.eval(inner),
            Expr::Ref(r) => Ok(self.resolve_ref(r)),
            Expr::Table(t) => Ok(match self.table_area(t) {
                Ok(a) => Value::Ref(a),
                Err(e) => Value::Err(e),
            }),
            Expr::Name(n) => self.eval_name(n),
            Expr::Array(rows) => {
                let cells = rows.iter().map(Vec::len).sum::<usize>();
                self.eng.tick(cells as u64)?;
                constants(rows)
            }
            Expr::Unary(..) => self.unaries(e),
            Expr::Binary(..) => self.binaries(e),
            Expr::Call(name, args) => self.call(name, args),
            Expr::Apply(f, args) => {
                let f = self.eval(f)?;
                self.call_value(&f, args)
            }
            Expr::Func(_) => Ok(Value::Lambda(Arc::new(Lambda {
                params: Vec::new(),
                body: Arc::new(e.clone()),
                scope: Vec::new(),
                depth: 0,
            }))),
            Expr::Optional(_) => Ok(Value::Err(ErrKind::Name)),
        }
    }

    /// Operators with one operand, as many as stand together.
    fn unaries(&mut self, e: &Expr) -> R<Value> {
        // So do chains such as 5%%%.
        let mut ops = Vec::new();
        let mut cur = e;
        while let Expr::Unary(op, a) = cur {
            ops.push(*op);
            cur = a;
        }
        let mut v = self.eval(cur)?;
        for op in ops.into_iter().rev() {
            self.eng.tick(1)?;
            v = self.unary(op, v)?;
        }
        Ok(v)
    }

    /// A chain of operators with two operands.
    fn binaries(&mut self, e: &Expr) -> R<Value> {
        // Chains lean to the left; walk that side in a loop.
        let mut spine = Vec::new();
        let mut cur = e;
        while let Expr::Binary(op, a, b) = cur {
            spine.push((*op, &**b));
            cur = a;
        }
        let mut acc = self.eval(cur)?;
        let held = self.held.get();
        for (op, b) in spine.into_iter().rev() {
            self.held.set(held);
            let rhs = self.eval(b)?;
            acc = self.binary(op, acc, rhs)?;
        }
        Ok(acc)
    }

    fn eval_name(&mut self, n: &str) -> R<Value> {
        if let Some((_, v)) = self
            .scope
            .iter()
            .rev()
            .find(|(k, _)| crate::formula::value::same_name(k, n))
        {
            return Ok(v.clone());
        }
        let Some(def) = self.eng.name(n, self.sheet) else {
            return Ok(Value::Err(ErrKind::Name));
        };
        if !def.known {
            return Err(Stop::Unknown(format!(
                "Heseb cannot tell what the name {n} stands for"
            )));
        }
        let expr = Arc::clone(&def.expr);
        // A name of another sheet reads its own sheet where it names none.
        let home = def.scope.unwrap_or(self.sheet);
        let saved_scope = std::mem::take(&mut self.scope);
        let saved_sheet = std::mem::replace(&mut self.sheet, home);
        let out = self.eval(&expr);
        self.sheet = saved_sheet;
        self.scope = saved_scope;
        out
    }

    /// The cells a reference names.
    pub fn resolve_ref(&self, r: &Ref) -> Value {
        match &r.sheet {
            None => Value::Ref(AreaRef {
                sheet: self.sheet,
                range: r.area.range,
            }),
            Some(SheetRef::One(name)) => match self.eng.sheet_by_name(name) {
                Some(sheet) => Value::Ref(AreaRef {
                    sheet,
                    range: r.area.range,
                }),
                None => Value::Err(ErrKind::Ref),
            },
            Some(SheetRef::Span(a, b)) => {
                match (self.eng.sheet_by_name(a), self.eng.sheet_by_name(b)) {
                    (Some(a), Some(b)) => {
                        let (lo, hi) = (a.min(b), a.max(b));
                        Value::Refs(Arc::new(
                            (lo..=hi)
                                .map(|sheet| AreaRef {
                                    sheet,
                                    range: r.area.range,
                                })
                                .collect(),
                        ))
                    }
                    _ => Value::Err(ErrKind::Ref),
                }
            }
        }
    }

    /// The cells a table reference names.
    pub fn table_area(&self, t: &TableRef) -> Result<AreaRef, ErrKind> {
        let idx = if t.table.is_empty() {
            self.table.ok_or(ErrKind::Name)?
        } else {
            self.eng.table_by_name(&t.table).ok_or(ErrKind::Name)?
        };
        let info = &self.eng.tables[idx as usize];
        let full = info.range;
        let (mut r1, mut r2) = match info.data() {
            Some(d) => (d.r1, d.r2),
            None => (u32::MAX, 0),
        };
        if !t.items.is_empty() {
            (r1, r2) = (u32::MAX, 0);
            for item in &t.items {
                let (a, b) = match item {
                    TableItem::All => (full.r1, full.r2),
                    TableItem::Data => match info.data() {
                        Some(d) => (d.r1, d.r2),
                        None => return Err(ErrKind::Ref),
                    },
                    TableItem::Headers => {
                        if !info.header {
                            return Err(ErrKind::Ref);
                        }
                        (full.r1, full.r1)
                    }
                    TableItem::Totals => {
                        if !info.totals {
                            return Err(ErrKind::Ref);
                        }
                        (full.r2, full.r2)
                    }
                    TableItem::ThisRow => {
                        let inside = info.sheet == self.sheet
                            && info
                                .data()
                                .is_some_and(|d| d.r1 <= self.cell.row && self.cell.row <= d.r2);
                        if !inside {
                            return Err(ErrKind::Value);
                        }
                        (self.cell.row, self.cell.row)
                    }
                };
                r1 = r1.min(a);
                r2 = r2.max(b);
            }
        }
        if r1 > r2 {
            return Err(ErrKind::Ref);
        }
        let (c1, c2) = match &t.columns {
            None => (full.c1, full.c2),
            Some((a, b)) => {
                let a = self.eng.table_column(idx, a).ok_or(ErrKind::Ref)?;
                let b = self.eng.table_column(idx, b).ok_or(ErrKind::Ref)?;
                (full.c1 + a.min(b), full.c1 + a.max(b))
            }
        };
        Ok(AreaRef {
            sheet: info.sheet,
            range: Range { r1, c1, r2, c2 },
        })
    }

    /// Turns a reference into what it holds: a value for one cell, an array
    /// for more. Other values pass through.
    pub fn deref(&self, v: Value) -> R<Value> {
        match v {
            Value::Ref(a) if a.range.area() == 1 => self.eng.cell(a.sheet, a.range.r1, a.range.c1),
            Value::Ref(a) => {
                let a = Arc::new(self.eng.to_array(a)?);
                self.hold(&a)?;
                Ok(Value::Array(a))
            }
            Value::Refs(_) => Ok(Value::Err(ErrKind::Value)),
            Value::Places(p) => Ok(Value::Array(Arc::new(p.values()))),
            other => Ok(other),
        }
    }

    /// Counts an array that is kept while more are made. One that is used
    /// elsewhere, too, was counted there.
    pub fn hold(&self, a: &Arc<Array>) -> R<()> {
        if Arc::strong_count(a) > 1 {
            return Ok(());
        }
        let cells = self.held.get().saturating_add(a.data.len());
        self.held.set(cells);
        self.room(cells)
    }

    /// The same for any value. A function made with `LAMBDA` keeps the
    /// values of the names around it.
    fn hold_value(&self, v: &Value) -> R<()> {
        match v {
            Value::Array(a) => {
                if a.data.iter().any(|v| matches!(v, Value::Lambda(_))) {
                    if a.data.len() > MAX_FUNCTIONS {
                        return Err(Self::too_much());
                    }
                    return self.hold_kept(v);
                }
                self.hold(a)
            }
            Value::Lambda(l) if !l.scope.is_empty() => self.hold_kept(v),
            Value::Places(p) => {
                let cells = self.held.get().saturating_add(p.data.len());
                self.held.set(cells);
                self.room(cells)
            }
            _ => Ok(()),
        }
    }

    /// Counts what only this value keeps, through functions in functions.
    pub fn hold_kept(&self, v: &Value) -> R<()> {
        let mut seen: HashMap<usize, usize> = HashMap::new();
        let mut todo = vec![v];
        let (mut cells, mut work) = (0usize, 0u64);
        while let Some(v) = todo.pop() {
            work += 1;
            // Something else keeps it, too, unless all its owners were met.
            let mut last = |at: usize, owners: usize| {
                let n = seen.entry(at).or_default();
                *n += 1;
                *n == owners
            };
            let inside: Box<dyn Iterator<Item = &Value>> = match v {
                Value::Array(a) if last(Arc::as_ptr(a) as usize, Arc::strong_count(a)) => {
                    cells = cells.saturating_add(a.data.len());
                    work += a.data.len() as u64 / 8;
                    Box::new(a.data.iter())
                }
                Value::Lambda(l) if last(Arc::as_ptr(l) as usize, Arc::strong_count(l)) => {
                    Box::new(l.scope.iter().map(|(_, v)| v))
                }
                _ => continue,
            };
            let kept = inside.filter(|v| matches!(v, Value::Array(_) | Value::Lambda(_)));
            todo.extend(kept);
        }
        self.eng.tick(work)?;
        let cells = self.held.get().saturating_add(cells);
        self.held.set(cells);
        self.room(cells)
    }

    /// The one value of an argument that takes one. Several are for Excel:
    /// what it does with them differs from function to function.
    pub fn scalar(&self, v: &Value) -> R<Value> {
        let several = match v {
            Value::Ref(a) => a.range.area() > 1,
            Value::Array(a) => a.several(),
            Value::Places(_) => true,
            _ => false,
        };
        if several {
            return Err(Stop::Unknown(
                "Heseb cannot tell what Excel does with several values where one is expected"
                    .into(),
            ));
        }
        self.first(v)
    }

    /// The first value of anything.
    pub fn first(&self, v: &Value) -> R<Value> {
        match v {
            Value::Ref(a) => self.eng.cell(a.sheet, a.range.r1, a.range.c1),
            Value::Refs(areas) => match areas.first() {
                Some(a) => self.eng.cell(a.sheet, a.range.r1, a.range.c1),
                None => Ok(Value::Err(ErrKind::Value)),
            },
            Value::Array(a) => Ok(a.data.first().cloned().unwrap_or(Value::Empty)),
            Value::Places(_) => Ok(Value::Err(ErrKind::Value)),
            other => Ok(other.clone()),
        }
    }

    /// A number from an argument.
    pub fn num(&self, v: &Value) -> R<f64> {
        let v = self.scalar(v)?;
        self.eng.tick(length(&v))?;
        Ok(to_num(&v)?)
    }

    /// A whole number from an argument, the next one if hardly anything
    /// lacks to it, and else the one below.
    pub fn int(&self, v: &Value) -> R<i64> {
        self.bounded(whole(self.num(v)?))
    }

    /// A whole number for the functions that cut off everything behind the
    /// point.
    pub fn int_cut(&self, v: &Value) -> R<i64> {
        self.bounded(self.num(v)?.trunc())
    }

    /// A whole number for the functions that take the one below, however
    /// little lacks to the next.
    pub fn int_below(&self, v: &Value) -> R<i64> {
        self.bounded(self.num(v)?.floor())
    }

    fn bounded(&self, n: f64) -> R<i64> {
        if n.abs() > 9.0e15 {
            return Err(ErrKind::Num.into());
        }
        Ok(n as i64)
    }

    /// A text from an argument.
    pub fn text(&self, v: &Value) -> R<String> {
        let v = self.scalar(v)?;
        self.eng.tick(length(&v) / 8)?;
        Ok(to_text(&v)?)
    }

    /// A truth value from an argument.
    pub fn boolean(&self, v: &Value) -> R<bool> {
        Ok(to_bool(&self.scalar(v)?)?)
    }

    /// An argument as a grid of values, with every row written out.
    pub fn array(&self, v: &Value) -> R<Arc<Array>> {
        self.whole(self.long(v)?)
    }

    /// An array with every row written out.
    pub fn whole(&self, a: Arc<Array>) -> R<Arc<Array>> {
        if a.more == 0 {
            return Ok(a);
        }
        let cells = a.height().saturating_mul(a.cols);
        if cells > MAX_ARRAY_CELLS {
            return Err(Stop::Unknown(format!(
                "a range of {} by {} cells is too large to calculate with",
                a.height(),
                a.cols
            )));
        }
        self.eng.tick(cells as u64 / 4)?;
        Ok(Arc::new(a.stretched(usize::MAX)))
    }

    /// An array with at least `rows` rows written out, or all it has.
    pub fn stretch(&self, a: &Array, rows: usize) -> R<Arc<Array>> {
        let cells = rows.min(a.height()).saturating_mul(a.cols);
        if cells > MAX_ARRAY_CELLS.max(a.data.len()) {
            return Err(Self::too_much());
        }
        self.eng.tick(cells as u64 / 4)?;
        Ok(Arc::new(a.stretched(rows)))
    }

    /// Asks whether arrays of so many cells may stand side by side.
    pub fn room(&self, cells: usize) -> R<()> {
        if cells > MAX_HELD {
            return Err(Self::too_much());
        }
        Ok(())
    }

    fn too_much() -> Stop {
        Stop::Unknown("what it works on is larger than Heseb calculates with".into())
    }

    /// How many values the rows of an array that are not written out hold.
    fn repeated(v: &Value) -> usize {
        match v {
            Value::Array(a) if a.more > 0 => {
                let last = a.last_row().iter();
                let some = last.filter(|v| !matches!(v, Value::Empty)).count();
                some.saturating_mul(a.more)
            }
            _ => 0,
        }
    }

    /// An argument as a grid of values, where rows at the end that are the
    /// same may be counted only (`Array::more`).
    pub fn long(&self, v: &Value) -> R<Arc<Array>> {
        match v {
            Value::Array(a) => Ok(Arc::clone(a)),
            Value::Ref(a) => Ok(Arc::new(self.eng.to_array(*a)?)),
            Value::Refs(_) => Err(ErrKind::Value.into()),
            other => Ok(Arc::new(Array::new(1, 1, vec![other.clone()]))),
        }
    }

    /// The arrays of an argument: one for each of its areas.
    pub fn layers(&self, v: &Value) -> R<Vec<Arc<Array>>> {
        match v {
            Value::Refs(areas) => areas.iter().map(|a| self.long(&Value::Ref(*a))).collect(),
            v => Ok(vec![self.long(v)?]),
        }
    }

    /// An argument for who looks for something in it: of a range only the
    /// columns in use, and of the empty rows below those in use one. The
    /// second value says how many more of these there are.
    pub fn searched(&self, v: &Value) -> R<(Arc<Array>, usize)> {
        match v {
            Value::Ref(a) => {
                let all = a.range.rows() as usize;
                let (rows, cols) = self.eng.extent(*a);
                let rows = all.min(rows + 1);
                let grid = self.eng.dense(*a, rows, cols.max(1))?;
                Ok((Arc::new(grid), all - rows))
            }
            other => {
                let a = self.long(other)?;
                if a.more > 0 && a.last_row().iter().all(|v| matches!(v, Value::Empty)) {
                    let more = a.more;
                    let mut a = (*a).clone();
                    a.more = 0;
                    return Ok((Arc::new(a), more));
                }
                Ok((self.whole(a)?, 0))
            }
        }
    }

    /// Calls `f` with every value of an argument. The flag says whether the
    /// value comes from a range or an array rather than standing there itself.
    pub fn each(&self, v: &Value, f: &mut dyn FnMut(&Value, bool) -> R<()>) -> R<()> {
        match v {
            Value::Ref(a) => self.eng.visit(*a, &mut |_, _, v| f(v, true)),
            Value::Refs(areas) => {
                for a in areas.iter() {
                    self.eng.visit(*a, &mut |_, _, v| f(v, true))?;
                }
                Ok(())
            }
            Value::Array(a) => {
                self.eng.tick(a.data.len() as u64 / 4 + 1)?;
                for v in &a.data {
                    f(v, true)?;
                }
                self.eng.tick((a.more * a.cols) as u64 / 4)?;
                for _ in 0..a.more {
                    for v in a.last_row() {
                        f(v, true)?;
                    }
                }
                Ok(())
            }
            other => f(other, false),
        }
    }

    /// The numbers of the arguments the way `SUM` counts them: in ranges only
    /// numbers count, while a text or a boolean written as an argument is
    /// turned into a number.
    pub fn numbers(&self, args: &[Value]) -> R<Vec<f64>> {
        let mut out = Vec::new();
        self.room(args.iter().map(Self::repeated).sum())?;
        for a in args {
            self.each(a, &mut |v, from_range| {
                match v {
                    Value::Num(n) => out.push(*n),
                    Value::Err(e) => return Err((*e).into()),
                    Value::Empty if from_range => {}
                    // An argument left out is a 0.
                    Value::Empty => out.push(0.0),
                    Value::Bool(_) | Value::Text(_) if from_range => {}
                    other => out.push(to_num(other)?),
                }
                Ok(())
            })?;
        }
        Ok(out)
    }

    /// The numbers of the arguments the way `AVERAGEA` counts them: texts in
    /// ranges count as 0 and booleans as 1 and 0.
    pub fn numbers_a(&self, args: &[Value]) -> R<Vec<f64>> {
        let mut out = Vec::new();
        self.room(args.iter().map(Self::repeated).sum())?;
        for a in args {
            self.each(a, &mut |v, from_range| {
                match v {
                    Value::Num(n) => out.push(*n),
                    Value::Err(e) => return Err((*e).into()),
                    Value::Empty if from_range => {}
                    Value::Empty => out.push(0.0),
                    Value::Bool(b) => out.push(f64::from(u8::from(*b))),
                    Value::Text(_) if from_range => out.push(0.0),
                    other => out.push(to_num(other)?),
                }
                Ok(())
            })?;
        }
        Ok(out)
    }

    fn unary(&mut self, op: UnOp, v: Value) -> R<Value> {
        match op {
            UnOp::Implicit => Ok(match v {
                Value::Ref(a) if a.range.area() > 1 => {
                    // The one cell in the row or the column of the formula.
                    let r = a.range;
                    if r.cols() == 1 && r.r1 <= self.cell.row && self.cell.row <= r.r2 {
                        self.eng.cell(a.sheet, self.cell.row, r.c1)?
                    } else if r.rows() == 1 && r.c1 <= self.cell.col && self.cell.col <= r.c2 {
                        self.eng.cell(a.sheet, r.r1, self.cell.col)?
                    } else {
                        Value::Err(ErrKind::Value)
                    }
                }
                Value::Array(a) => a.data.first().cloned().unwrap_or(Value::Empty),
                Value::Places(p) => p.data.first().cloned().unwrap_or(Value::Empty),
                other => self.deref(other)?,
            }),
            UnOp::Spill => Ok(match v {
                Value::Ref(a) if a.range.area() == 1 => {
                    let sheet = &self.eng.sheets[a.sheet as usize];
                    match sheet.slot(a.range.r1, a.range.c1).and_then(|s| s.formula) {
                        Some(f) => {
                            // The anchor must be calculated to know its size.
                            self.eng.cell(a.sheet, a.range.r1, a.range.c1)?;
                            match self.eng.formulas[f as usize].spill {
                                Some(range) => Value::Ref(AreaRef {
                                    sheet: a.sheet,
                                    range,
                                }),
                                None => Value::Ref(a),
                            }
                        }
                        None if sheet.slot(a.range.r1, a.range.c1).is_none() => {
                            Value::Err(ErrKind::Ref)
                        }
                        None => {
                            // There may be one that is not known here.
                            let at = CellRef::new(a.range.r1, a.range.c1);
                            if self.eng.formula_at(a.sheet, at)?.is_some() {
                                return Err(Stop::Unknown(
                                    "Heseb does not calculate the formula whose cells it asks for"
                                        .into(),
                                ));
                            }
                            Value::Err(ErrKind::Ref)
                        }
                    }
                }
                Value::Err(e) => Value::Err(e),
                _ => Value::Err(ErrKind::Ref),
            }),
            UnOp::Pos if matches!(v, Value::Places(_)) => Ok(v),
            UnOp::Neg | UnOp::Pos | UnOp::Percent => {
                let v = self.deref(v)?;
                let f = |x: &Value| -> Value {
                    if op == UnOp::Pos {
                        return x.clone();
                    }
                    match to_num(x) {
                        Ok(n) if op == UnOp::Neg => Value::Num(-n),
                        Ok(n) => Value::Num(n / 100.0),
                        Err(e) => Value::Err(e),
                    }
                };
                Ok(match v {
                    Value::Array(a) => {
                        self.eng.tick(a.data.len() as u64 / 4 + 1)?;
                        if op != UnOp::Pos {
                            self.eng.tick(a.data.iter().map(length).sum())?;
                        }
                        Value::Array(Arc::new(Array {
                            rows: a.rows,
                            cols: a.cols,
                            data: a.data.iter().map(f).collect(),
                            more: a.more,
                        }))
                    }
                    other => {
                        self.eng.tick(length(&other))?;
                        f(&other)
                    }
                })
            }
        }
    }

    fn binary(&mut self, op: BinOp, a: Value, b: Value) -> R<Value> {
        match op {
            BinOp::Range => {
                // From the first cell of all to the last.
                let areas = match areas_of(a, b) {
                    Ok((mut x, y)) => {
                        x.extend(y);
                        x
                    }
                    Err(e) => return Ok(Value::Err(e)),
                };
                self.eng.tick(areas.len() as u64)?;
                let grow = |x: AreaRef, y: AreaRef| AreaRef {
                    sheet: x.sheet,
                    range: Range {
                        r1: x.range.r1.min(y.range.r1),
                        c1: x.range.c1.min(y.range.c1),
                        r2: x.range.r2.max(y.range.r2),
                        c2: x.range.c2.max(y.range.c2),
                    },
                };
                Ok(areas
                    .into_iter()
                    .reduce(grow)
                    .map_or(Value::Err(ErrKind::Value), Value::Ref))
            }
            BinOp::Union => {
                let (mut areas, more) = match areas_of(a, b) {
                    Ok(both) => both,
                    Err(e) => return Ok(Value::Err(e)),
                };
                self.eng.tick((areas.len() + more.len()) as u64)?;
                areas.extend(more);
                Ok(Value::Refs(Arc::new(areas)))
            }
            BinOp::Intersect => {
                let (x, y) = match areas_of(a, b) {
                    Ok(both) => both,
                    Err(e) => return Ok(Value::Err(e)),
                };
                self.eng.tick(x.len() as u64 * y.len() as u64)?;
                let mut common = Vec::new();
                for x in &x {
                    for y in &y {
                        if let Some(range) = x.range.intersect(&y.range) {
                            common.push(AreaRef {
                                sheet: x.sheet,
                                range,
                            });
                        }
                    }
                }
                Ok(match common[..] {
                    [] => Value::Err(ErrKind::Null),
                    [one] => Value::Ref(one),
                    _ => Value::Refs(Arc::new(common)),
                })
            }
            _ => {
                let a = self.deref(a)?;
                let b = self.deref(b)?;
                match (&a, &b) {
                    (Value::Array(_), _) | (_, Value::Array(_)) => {
                        let all = shape(&[&a, &b])?;
                        self.eng.tick(all.count() / 2 + 1)?;
                        let mut data = Vec::with_capacity(all.count() as usize);
                        for (r, c) in all.places() {
                            let (x, y) = (at(&a, r, c), at(&b, r, c));
                            let (v, cost) = scalar_binary(op, &x, &y);
                            self.eng.tick(cost)?;
                            data.push(v);
                        }
                        Ok(all.grid(data))
                    }
                    _ => {
                        let (v, cost) = scalar_binary(op, &a, &b);
                        self.eng.tick(cost)?;
                        Ok(v)
                    }
                }
            }
        }
    }

    fn call(&mut self, name: &str, args: &[Expr]) -> R<Value> {
        let Some(def) = functions::lookup(name) else {
            if self.eng.name(name, self.sheet).is_some() {
                let v = self.eval_name(name)?;
                return self.call_value(&v, args);
            }
            return Ok(Value::Err(ErrKind::Name));
        };
        if args.len() < def.min as usize || args.len() > def.max as usize {
            return Ok(Value::Err(ErrKind::Value));
        }
        if matches!(def.kind, Kind::Special) {
            return match self.special(name, args) {
                Err(Stop::Err(e)) => Ok(Value::Err(e)),
                other => other,
            };
        }
        if matches!(def.kind, Kind::Unsupported) {
            return Err(unsupported(name));
        }
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(match self.eval(a) {
                Err(Stop::Err(e)) => return Ok(Value::Err(e)),
                other => other?,
            });
        }
        if !left_out(def.name, args, &mut vals) {
            return Ok(Value::Err(ErrKind::NA));
        }
        self.call_known(def, vals)
    }

    /// Calls a function that is surely there with these values.
    pub fn call_function(&mut self, name: &str, args: &[Value]) -> R<Value> {
        match functions::lookup(name) {
            Some(def) => self.call_known(def, args.to_vec()),
            None => Ok(Value::Err(ErrKind::Name)),
        }
    }

    /// Calls a function with the values of its arguments.
    fn call_known(&mut self, def: &functions::FuncDef, args: Vec<Value>) -> R<Value> {
        let out = match def.kind {
            Kind::Unsupported | Kind::Special => return Err(unsupported(def.name)),
            Kind::Fn { lift, .. } => {
                let mut args = args;
                if functions::from_tool_pak(def.name) {
                    // These take the value of each cell of several.
                    for v in &mut args {
                        let Value::Places(p) = v else { continue };
                        let one = |v: &Value| match v {
                            Value::Ref(r) if r.range.area() > 1 => Ok(Value::Err(ErrKind::Value)),
                            v => self.first(v),
                        };
                        let data: R<Vec<Value>> = p.data.iter().map(one).collect();
                        *v = Value::Array(Arc::new(Array::new(p.rows, p.cols, data?)));
                    }
                }
                if args.iter().any(|v| matches!(v, Value::Places(_))) {
                    match self.over_places(def, lift, &mut args) {
                        Err(Stop::Err(e)) => return Ok(Value::Err(e)),
                        Ok(None) => {}
                        done => return done.map(|v| v.unwrap_or(Value::Empty)),
                    }
                }
                if let Some(v) = several_areas(def.name, &mut args) {
                    return Ok(v);
                }
                if passes_errors(def.name) {
                    let lists = if def.name == "FILTER" { 2 } else { args.len() };
                    if let Some(e) = args.iter().take(lists).find(|v| v.is_err()) {
                        return Ok(e.clone());
                    }
                }
                if functions::from_tool_pak(def.name) {
                    strictly(def, lift, &mut args)?;
                }
                let mut vals = Vec::with_capacity(args.len());
                let mut lifted = false;
                for (i, mut v) in args.into_iter().enumerate() {
                    if lifts(lift, i) {
                        let cells = matches!(v, Value::Ref(_));
                        v = if cells && looks_at_first(def.name, i) {
                            self.first(&v)?
                        } else {
                            self.deref(v)?
                        };
                        if cells && matches!(v, Value::Empty) && tells_empty(def.name, i) {
                            v = Value::Num(0.0);
                        }
                        // The number of a row or column is no text in a cell.
                        if cells
                            && i == 2
                            && matches!(v, Value::Text(_))
                            && matches!(def.name, "VLOOKUP" | "HLOOKUP" | "MATCH")
                        {
                            return Ok(Value::Err(ErrKind::Ref));
                        }
                        lifted |= matches!(v, Value::Array(_));
                    }
                    vals.push(v);
                }
                if !lifted {
                    self.apply(def, &vals)
                } else {
                    self.lifted(def, lift, &vals)
                }
            }
        };
        match out {
            Err(Stop::Err(e)) => Ok(Value::Err(e)),
            other => other,
        }
    }

    /// Calls a function that was given lists of references: for each of them, or
    /// with values in their place. Then the arguments are changed and nothing
    /// is given back.
    fn over_places(
        &mut self,
        def: &functions::FuncDef,
        lift: u32,
        args: &mut [Value],
    ) -> R<Option<Value>> {
        const EACH: &[&str] = &[
            "N",
            "T",
            "SUBTOTAL",
            "SUMIF",
            "SUMIFS",
            "COUNTIF",
            "COUNTIFS",
            "AVERAGEIF",
            "AVERAGEIFS",
            "MAXIFS",
            "MINIFS",
            "ROW",
            "COLUMN",
            "AREAS",
            "COUNTBLANK",
            "OFFSET",
            "ISFORMULA",
            "FORMULATEXT",
            "RANK",
            "RANK.EQ",
            "RANK.AVG",
        ];
        // These look at the first cell of each only.
        const FIRSTS: &[&str] = &[
            "SUM",
            "MAX",
            "MIN",
            "AVERAGE",
            "PRODUCT",
            "SUMSQ",
            "STDEV",
            "STDEV.S",
            "STDEV.P",
            "STDEVP",
            "VAR",
            "VAR.S",
            "VAR.P",
            "VARP",
            "GEOMEAN",
            "DEVSQ",
            "NPV",
            "FREQUENCY",
        ];
        // These are handed the references themselves.
        const WHOLE: &[&str] = &["MAP", "REDUCE"];
        const VALUES: &[&str] = &[
            "TRANSPOSE",
            "SORT",
            "VSTACK",
            "HSTACK",
            "TOCOL",
            "TOROW",
            "TYPE",
            "ROWS",
            "COLUMNS",
            "ISREF",
        ];
        const NOT_FOUND: &[&str] = &[
            "MEDIAN",
            "AND",
            "OR",
            "XOR",
            "LARGE",
            "SMALL",
            "MODE.SNGL",
            "MODE",
            "MATCH",
            "VLOOKUP",
            "HLOOKUP",
            "LOOKUP",
            "XLOOKUP",
            "XMATCH",
            "SHEET",
            "KURT",
            "PERCENTILE.INC",
        ];
        const REFUSED: &[&str] = &["CONCAT", "TEXTJOIN", "GCD", "MULTINOMIAL", "IRR"];
        if WHOLE.contains(&def.name) {
            return Ok(None);
        }
        if NOT_FOUND.contains(&def.name) {
            return Err(ErrKind::NA.into());
        }
        if REFUSED.contains(&def.name) {
            return Err(ErrKind::Value.into());
        }
        if let (&[Value::Places(ref p)], "COUNT" | "COUNTA" | "SUMPRODUCT") = (&*args, def.name) {
            let n = if def.name == "COUNTA" {
                p.data.len()
            } else {
                0
            };
            return Ok(Some(Value::Num(n as f64)));
        }
        if !EACH.contains(&def.name) {
            for (i, v) in args.iter_mut().enumerate() {
                let Value::Places(p) = v else { continue };
                self.eng.tick(p.data.len() as u64)?;
                if FIRSTS.contains(&def.name) && p.data.len() > 1 {
                    let data = p.data.iter().map(|v| self.first(v)).collect::<R<_>>()?;
                    *v = Value::Array(Arc::new(Array::new(p.rows, p.cols, data)));
                } else if lifts(lift, i) || VALUES.contains(&def.name) {
                    *v = Value::Array(Arc::new(p.values()));
                } else {
                    return Err(functions::open_question("for a list of references here"));
                }
            }
            return Ok(None);
        }
        let mut lists = vec![false; args.len()];
        for (i, v) in args.iter_mut().enumerate() {
            let number = i == 0 && def.name == "SUBTOTAL" || i > 0 && def.name == "OFFSET";
            if lifts(lift, i) && !matches!(v, Value::Places(_)) || number {
                *v = self.deref(v.clone())?;
                lists[i] = matches!(v, Value::Array(_));
            } else {
                lists[i] = matches!(v, Value::Places(_));
            }
        }
        // Grids of the same shape to go through.
        let grids: Vec<Value> = args
            .iter()
            .zip(&lists)
            .filter(|(_, l)| **l)
            .map(|(v, _)| match v {
                Value::Places(p) => {
                    Value::Array(Arc::new(Array::new(p.rows, p.cols, p.data.clone())))
                }
                v => v.clone(),
            })
            .collect();
        let refs: Vec<&Value> = grids.iter().collect();
        let all = shape(&refs)?;
        self.eng.tick(all.count() * args.len() as u64)?;
        let mut data = Vec::with_capacity(all.count() as usize);
        for (r, c) in all.places() {
            let mut one = args.to_vec();
            let mut wrong = None;
            let mut next = grids.iter();
            for (v, _) in one.iter_mut().zip(&lists).filter(|(_, l)| **l) {
                let place = matches!(v, Value::Places(_));
                *v = next.next().map_or(Value::Empty, |g| at(g, r, c));
                if let (true, Value::Err(e)) = (place, &*v) {
                    wrong = wrong.or(Some(*e));
                }
                if matches!(def.name, "N" | "T") {
                    *v = self.first(v)?;
                }
            }
            data.push(match wrong {
                Some(e) => Value::Err(e),
                None => {
                    let v = self.apply(def, &one)?;
                    if def.name == "OFFSET" {
                        v
                    } else {
                        self.first(&v)?
                    }
                }
            });
        }
        if def.name == "OFFSET" {
            return Ok(Some(Value::Places(Arc::new(Places {
                rows: all.rows,
                cols: all.cols,
                data,
            }))));
        }
        Ok(Some(all.grid(data)))
    }

    /// The references a function gives for each value of some arguments.
    pub fn places(
        &mut self,
        args: &[Value],
        mut f: impl FnMut(&mut Self, &[Value]) -> R<Value>,
    ) -> R<Value> {
        let vals = args
            .iter()
            .map(|v| self.deref(v.clone()))
            .collect::<R<Vec<_>>>()?;
        let all = shape(&vals.iter().collect::<Vec<_>>())?;
        if all.more > 0 {
            return Err(functions::open_question("for so many references"));
        }
        self.eng.tick(all.count() * 4)?;
        self.room(all.count() as usize)?;
        let mut data = Vec::with_capacity(all.count() as usize);
        for (r, c) in all.places() {
            let one: Vec<Value> = vals.iter().map(|v| at(v, r, c)).collect();
            data.push(match f(self, &one) {
                Err(Stop::Err(e)) => Value::Err(e),
                Ok(v @ (Value::Ref(_) | Value::Err(_))) => v,
                Ok(_) => return Err(functions::open_question("for a list of references here")),
                stop => return stop,
            });
        }
        Ok(Value::Places(Arc::new(Places {
            rows: all.rows,
            cols: all.cols,
            data,
        })))
    }

    /// Calls a function for each value of the arguments that take one.
    fn lifted(&mut self, def: &functions::FuncDef, lift: u32, vals: &[Value]) -> R<Value> {
        let refs: Vec<&Value> = vals
            .iter()
            .enumerate()
            .filter(|(i, _)| lifts(lift, *i))
            .map(|(_, v)| v)
            .collect();
        let all = shape(&refs)?;
        self.eng.tick(all.count())?;
        let mut data = Vec::with_capacity(all.count() as usize);
        let mut one = vals.to_vec();
        for (r, c) in all.places() {
            for (i, v) in vals.iter().enumerate() {
                if lifts(lift, i) {
                    one[i] = at(v, r, c);
                }
            }
            // Of cells no part is cut out for each of several sizes.
            let v = if matches!(def.name, "TAKE" | "DROP") && matches!(vals[0], Value::Ref(_)) {
                Value::Err(ErrKind::Value)
            } else {
                self.apply(def, &one)?
            };
            data.push(match v {
                Value::Array(a) => a.data.first().cloned().unwrap_or(Value::Empty),
                Value::Ref(_) | Value::Refs(_) => self.first(&v)?,
                other => other,
            });
        }
        // Where one of several rows asked for lies outside of the table, or
        // is no number, all do.
        if let ("VLOOKUP" | "HLOOKUP", Some(Value::Array(rows))) = (def.name, vals.get(2)) {
            let below = |v: &Value| matches!(v, Value::Num(n) if *n < 1.0);
            if rows.data.iter().any(below) {
                return Ok(Value::Err(ErrKind::Value));
            }
            let outside = |v: &Value| matches!(v, Value::Err(ErrKind::Ref));
            let text = |v: &Value| matches!(v, Value::Text(_));
            if data.iter().any(outside) || rows.data.iter().any(text) {
                return Ok(Value::Err(ErrKind::Ref));
            }
        }
        Ok(all.grid(data))
    }

    fn apply(&mut self, def: &functions::FuncDef, vals: &[Value]) -> R<Value> {
        let Kind::Fn {
            f,
            lift,
            pass_errors,
        } = def.kind
        else {
            return Err(unsupported(def.name));
        };
        if !pass_errors {
            for (i, v) in vals.iter().enumerate() {
                if lifts(lift, i) {
                    if let Value::Err(e) = v {
                        return Ok(Value::Err(*e));
                    }
                }
            }
        }
        // Getting a function to work takes longer than most of them work.
        let begin = if searches(def.name) { 200 } else { 4 };
        self.eng.tick(begin + vals.len() as u64)?;
        // Long texts cost whoever reads them, and memory once they are made.
        self.eng.tick(vals.iter().map(length).sum::<u64>() / 2)?;
        // So do large arrays, but for those that only pick from them.
        if !PICKS.contains(&def.name) {
            self.eng.tick(vals.iter().map(cells).sum::<u64>() / 4)?;
        }
        match f(self, vals) {
            Err(Stop::Err(e)) => Ok(Value::Err(e)),
            Ok(v) => {
                self.eng.tick(length(&v) + cells(&v))?;
                Ok(v)
            }
            other => other,
        }
    }

    fn call_value(&mut self, f: &Value, args: &[Expr]) -> R<Value> {
        match f {
            Value::Lambda(l) => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(match a {
                        Expr::Missing => None,
                        a => Some(self.eval(a)?),
                    });
                }
                self.run_lambda(l, vals)
            }
            Value::Err(e) => Ok(Value::Err(*e)),
            _ => Ok(Value::Err(ErrKind::Name)),
        }
    }

    /// Calls a function made with `LAMBDA`.
    /// Where it does not take as many arguments, nothing comes of all that the
    /// caller makes with it.
    pub fn apply_lambda(&mut self, l: &Lambda, args: Vec<Value>) -> R<Value> {
        let takes = match &*l.body {
            Expr::Func(name) => functions::lookup(name)
                .is_none_or(|d| (d.min as usize..=d.max as usize).contains(&args.len())),
            _ => args.len() <= l.params.len() && l.params[args.len()..].iter().all(|p| p.1),
        };
        if !takes {
            return Err(ErrKind::Value.into());
        }
        self.run_lambda(l, args.into_iter().map(Some).collect())
    }

    /// The same with arguments of which some may be left out.
    fn run_lambda(&mut self, l: &Lambda, args: Vec<Option<Value>>) -> R<Value> {
        if let Expr::Func(name) = &*l.body {
            let Some(def) = functions::lookup(name) else {
                return Ok(Value::Err(ErrKind::Name));
            };
            if args.len() < def.min as usize || args.len() > def.max as usize {
                return Ok(Value::Err(ErrKind::Value));
            }
            let args = args
                .into_iter()
                .map(|a| a.unwrap_or(Value::Empty))
                .collect();
            return self.call_known(def, args);
        }
        if args.len() > l.params.len() || l.params[args.len()..].iter().any(|p| !p.1) {
            return Ok(Value::Err(ErrKind::Value));
        }
        self.eng.tick(8 * l.scope.len() as u64 + 1)?;
        let mut scope = l.scope.clone();
        let mut args = args.into_iter();
        for (p, _) in &l.params {
            match args.next().flatten() {
                Some(v) => scope.push((p.clone(), v)),
                // It is empty; ISOMITTED sees the mark behind it.
                None => {
                    scope.push((p.clone(), Value::Empty));
                    scope.push((LEFT_OUT.into(), Value::Empty));
                }
            }
        }
        let saved = std::mem::replace(&mut self.scope, scope);
        self.frames += CALL_FRAMES;
        let held = self.held.get();
        let out = self.eval(&l.body);
        // Whoever calls it again and again looks after the results.
        self.held.set(held);
        self.frames -= CALL_FRAMES;
        self.scope = saved;
        match out {
            Err(Stop::Err(e)) => Ok(Value::Err(e)),
            other => other,
        }
    }

    /// Functions that do not calculate all their arguments, or that bind names.
    /// Each has its own code: what they need all together would lie on the
    /// stack once for every function around another.
    fn special(&mut self, name: &str, args: &[Expr]) -> R<Value> {
        match name {
            "IF" => self.call_if(args),
            "IFS" => self.call_ifs(args),
            "IFERROR" | "IFNA" => self.call_iferror(name, args),
            "CHOOSE" => self.call_choose(args),
            "SWITCH" => self.call_switch(args),
            "LET" => self.call_let(args),
            "ISOMITTED" => Ok(Value::Bool(match &args[0] {
                Expr::Name(n) => self
                    .scope
                    .iter()
                    .rposition(|(k, _)| crate::formula::value::same_name(k, n))
                    .and_then(|i| self.scope.get(i + 1))
                    .is_some_and(|(k, _)| k == LEFT_OUT),
                _ => false,
            })),
            "LAMBDA" => self.call_lambda(args),
            _ => Ok(Value::Err(ErrKind::Name)),
        }
    }

    /// `IF`, for one condition or for many.
    fn call_if(&mut self, args: &[Expr]) -> R<Value> {
        let cond = self.eval(&args[0])?;
        let cond = self.deref(cond)?;
        if let Value::Array(c) = &cond {
            let yes = match args.get(1) {
                Some(a) => {
                    let v = self.eval(a)?;
                    self.deref(v)?
                }
                None => Value::Bool(true),
            };
            let no = match args.get(2) {
                Some(a) => {
                    let v = self.eval(a)?;
                    self.deref(v)?
                }
                None => Value::Bool(false),
            };
            let all = shape(&[&cond, &yes, &no])?;
            self.eng.tick(all.count())?;
            let mut data = Vec::with_capacity(all.count() as usize);
            for (r, col) in all.places() {
                data.push(match to_bool(&c.get_broadcast(r, col)) {
                    Ok(true) => zero_if_empty(at(&yes, r, col)),
                    Ok(false) => zero_if_empty(at(&no, r, col)),
                    Err(e) => Value::Err(e),
                });
            }
            return Ok(all.grid(data));
        }
        match to_bool(&cond) {
            Err(e) => Ok(Value::Err(e)),
            Ok(true) => match args.get(1) {
                Some(a) => self.eval(a),
                None => Ok(Value::Bool(true)),
            },
            Ok(false) => match args.get(2) {
                Some(a) => self.eval(a),
                None => Ok(Value::Bool(false)),
            },
        }
    }

    /// `IFS`: the value behind the first condition that holds.
    fn call_ifs(&mut self, args: &[Expr]) -> R<Value> {
        if args.len() % 2 != 0 {
            return Ok(Value::Err(ErrKind::Value));
        }
        for (i, pair) in args.chunks(2).enumerate() {
            let c = self.eval(&pair[0])?;
            let c = self.deref(c)?;
            if matches!(c, Value::Array(_)) {
                return self.ifs_of_many(c, &args[2 * i + 1..]);
            }
            match to_bool(&self.scalar(&c)?) {
                Err(e) => return Ok(Value::Err(e)),
                Ok(true) => return self.eval(&pair[1]),
                Ok(false) => {}
            }
        }
        Ok(Value::Err(ErrKind::NA))
    }

    /// `IFS` once a condition has several values: each place by itself.
    fn ifs_of_many(&mut self, first: Value, rest: &[Expr]) -> R<Value> {
        let vals = self.each_value(first, rest)?;
        self.each_place(&vals, |_, one| {
            for pair in one.chunks(2) {
                match to_bool(&pair[0]) {
                    Err(e) => return Ok(Value::Err(e)),
                    Ok(true) => return Ok(zero_if_empty(pair[1].clone())),
                    Ok(false) => {}
                }
            }
            Ok(Value::Err(ErrKind::NA))
        })
    }

    /// The results of `f` for the values at each place of several arrays.
    pub fn each_place(
        &mut self,
        vals: &[Value],
        mut f: impl FnMut(&mut Self, &[Value]) -> R<Value>,
    ) -> R<Value> {
        let all: Vec<&Value> = vals.iter().collect();
        let all = shape(&all)?;
        self.eng.tick(all.count() * vals.len() as u64)?;
        let mut data = Vec::with_capacity(all.count() as usize);
        for (r, c) in all.places() {
            let one: Vec<Value> = vals.iter().map(|v| at(v, r, c)).collect();
            data.push(f(self, &one)?);
        }
        Ok(all.grid(data))
    }

    /// The values of several expressions, ranges as what stands in them.
    fn each_value(&mut self, first: Value, rest: &[Expr]) -> R<Vec<Value>> {
        let mut vals = vec![first];
        for e in rest {
            let v = self.eval(e)?;
            vals.push(self.deref(v)?);
        }
        Ok(vals)
    }

    /// `IFERROR` and `IFNA`.
    fn call_iferror(&mut self, name: &str, args: &[Expr]) -> R<Value> {
        let v = match self.eval(&args[0]) {
            Err(Stop::Err(e)) => Value::Err(e),
            other => other?,
        };
        let v = self.deref(v)?;
        let caught = |v: &Value| match v {
            Value::Err(e) => name == "IFERROR" || *e == ErrKind::NA,
            _ => false,
        };
        match &v {
            Value::Array(a) => {
                self.eng.tick(a.data.len() as u64)?;
                if !a.data.iter().any(caught) {
                    return Ok(v);
                }
                let alt = self.eval(&args[1])?;
                let alt = self.deref(alt)?;
                let all = shape(&[&v, &alt])?;
                self.eng.tick(all.count())?;
                let data = all
                    .places()
                    .map(|(r, c)| {
                        let x = a.get_broadcast(r, c);
                        if caught(&x) { at(&alt, r, c) } else { x }
                    })
                    .collect();
                Ok(all.grid(data))
            }
            x if caught(x) => self.eval(&args[1]),
            _ => Ok(v),
        }
    }

    /// `CHOOSE`: the value at a place.
    fn call_choose(&mut self, args: &[Expr]) -> R<Value> {
        let i = self.eval(&args[0])?;
        let i = self.deref(i)?;
        if matches!(i, Value::Array(_)) {
            let vals = self.each_value(i, &args[1..])?;
            return self.each_place(&vals, |cx, one| {
                cx.eng.tick(length(&one[0]))?;
                Ok(match to_num(&one[0]).map(f64::trunc) {
                    Err(e) => Value::Err(e),
                    Ok(i) if i < 1.0 || i as usize >= one.len() => Value::Err(ErrKind::Value),
                    Ok(i) => zero_if_empty(one[i as usize].clone()),
                })
            });
        }
        self.eng.tick(length(&i))?;
        let i = match to_num(&i) {
            Ok(n) => n.trunc(),
            Err(e) => return Ok(Value::Err(e)),
        };
        if i < 1.0 || i as usize >= args.len() {
            return Ok(Value::Err(ErrKind::Value));
        }
        self.eval(&args[i as usize])
    }

    /// `SWITCH`: the value behind the one that equals the first.
    fn call_switch(&mut self, args: &[Expr]) -> R<Value> {
        let v = self.eval(&args[0])?;
        let v = self.deref(v)?;
        if matches!(v, Value::Array(_)) {
            let vals = self.each_value(v, &args[1..])?;
            return self.each_place(&vals, switched);
        }
        if v.is_err() {
            return Ok(v);
        }
        let rest = &args[1..];
        let mut i = 0;
        while i + 1 < rest.len() {
            let k = self.eval(&rest[i])?;
            let k = self.deref(k)?;
            if matches!(k, Value::Array(_)) && i == 0 {
                // Several values to compare with give several results.
                let mut vals = vec![v.clone(), k];
                for a in &rest[1..] {
                    let a = self.eval(a)?;
                    vals.push(self.deref(a)?);
                }
                return self.each_place(&vals, switched);
            }
            let k = self.scalar(&k)?;
            if k.is_err() {
                return Ok(k);
            }
            let (order, cost) = compare_for(&v, &k, Asked::Same);
            self.eng.tick(cost)?;
            if order == Ordering::Equal && same_kind(&v, &k) {
                return self.eval(&rest[i + 1]);
            }
            i += 2;
        }
        if rest.len() % 2 == 1 {
            self.eval(&rest[rest.len() - 1])
        } else {
            Ok(Value::Err(ErrKind::NA))
        }
    }

    /// `LET`: names for values, and what is calculated with them.
    fn call_let(&mut self, args: &[Expr]) -> R<Value> {
        if args.len() % 2 == 0 {
            return Ok(Value::Err(ErrKind::Value));
        }
        let before = self.scope.len();
        let mut i = 0;
        while i + 1 < args.len() {
            let Expr::Name(n) = &args[i] else {
                self.scope.truncate(before);
                return Ok(Value::Err(ErrKind::Value));
            };
            let v = match self.eval(&args[i + 1]) {
                Ok(v) => v,
                Err(Stop::Err(e)) => Value::Err(e),
                Err(stop) => {
                    self.scope.truncate(before);
                    return Err(stop);
                }
            };
            self.scope.push((n.clone(), v));
            i += 2;
        }
        let out = self.eval(&args[args.len() - 1]);
        self.scope.truncate(before);
        out
    }

    /// `LAMBDA`: a function, with the names around it as they are now.
    fn call_lambda(&mut self, args: &[Expr]) -> R<Value> {
        let mut params = Vec::new();
        for p in &args[..args.len() - 1] {
            params.push(match p {
                Expr::Name(n) => (n.clone(), false),
                Expr::Optional(n) => (n.clone(), true),
                _ => return Ok(Value::Err(ErrKind::Value)),
            });
        }
        let mut parts = 0;
        args[args.len() - 1].walk(|_| parts += 1);
        self.eng.tick(parts + 8 * self.scope.len() as u64)?;
        let depth = 1 + self.scope.iter().map(|(_, v)| v.depth()).max().unwrap_or(0);
        // Letting go of them goes as deep as they lie in each other.
        if depth > MAX_NESTED {
            return Err(Stop::Unknown(
                "its functions lie deeper in each other than Heseb follows".into(),
            ));
        }
        Ok(Value::Lambda(Arc::new(Lambda {
            depth,
            params,
            body: Arc::new(args[args.len() - 1].clone()),
            scope: self.scope.clone(),
        })))
    }

    /// Whether a formula may read cells it does not name outright, through
    /// `INDIRECT` and the like. Errs on the side of yes.
    pub fn wanders(&self, e: &Expr) -> bool {
        let plain = |e: &Expr| matches!(e.unparen(), Expr::Ref(_) | Expr::Table(_));
        let size = |e: &Expr| match e.unparen() {
            Expr::Ref(r) => Some((r.area.range.rows(), r.area.range.cols())),
            _ => None,
        };
        let mut seen: HashSet<(usize, u32)> = HashSet::new();
        let mut homes: Vec<(&Expr, u32)> = vec![(e, self.sheet)];
        while let Some((e, home)) = homes.pop() {
            let mut stack: Vec<&Expr> = vec![e];
            while let Some(e) = stack.pop() {
                if self.eng.tick(1).is_err() {
                    return true;
                }
                match e {
                    Expr::Name(n) => {
                        if let Some(def) = self.eng.name(n, home) {
                            let home = def.scope.unwrap_or(home);
                            if seen.insert((Arc::as_ptr(&def.expr) as usize, home)) {
                                homes.push((&def.expr, home));
                            }
                        }
                    }
                    Expr::Unary(_, a) | Expr::Paren(a) => stack.push(a),
                    Expr::Apply(a, args) => {
                        stack.push(a);
                        stack.extend(args.iter());
                    }
                    Expr::Func(name) if matches!(name.as_str(), "INDIRECT" | "OFFSET") => {
                        return true;
                    }
                    // Between the two ends there may be cells neither names.
                    Expr::Binary(BinOp::Range, ..) => return true,
                    Expr::Binary(_, a, b) => stack.extend([&**a, &**b]),
                    Expr::Call(name, args) => match name.as_str() {
                        "INDIRECT" | "OFFSET" => return true,
                        // These ask where a reference is. What it is made
                        // from is read all the same.
                        "ROW" | "COLUMN" | "ROWS" | "COLUMNS" | "AREAS" | "SHEET" | "SHEETS"
                        | "ISREF" | "FORMULATEXT" | "ISFORMULA" => {
                            for a in args.iter().filter(|a| !plain(a)) {
                                let mut reads = false;
                                a.walk(|e| {
                                    reads |=
                                        matches!(e, Expr::Ref(_) | Expr::Table(_) | Expr::Name(_));
                                });
                                if reads {
                                    return true;
                                }
                            }
                        }
                        // The cells added up are as many as those compared,
                        // however many are named.
                        "SUMIF" | "AVERAGEIF" => {
                            if let [cells, _, sums] = &args[..] {
                                let same = match (size(cells), size(sums)) {
                                    (Some(a), Some(b)) => a == b,
                                    _ => plain(cells) && plain(sums),
                                };
                                if !same {
                                    return true;
                                }
                            }
                            stack.extend(args.iter());
                        }
                        _ => stack.extend(args.iter()),
                    },
                    _ => {}
                }
            }
        }
        false
    }

    /// The areas a formula names outright, for the order of calculation.
    pub fn static_areas(&self, e: &Expr, values: bool, out: &mut Vec<AreaRef>) -> R<()> {
        // Each name is followed once, however often it occurs: names that
        // name names could otherwise unfold without end.
        let mut seen: HashSet<(usize, u32)> = HashSet::new();
        let mut homes: Vec<(&Expr, u32)> = vec![(e, self.sheet)];
        while let Some((e, home)) = homes.pop() {
            let cx = Cx::new(self.eng, home, self.cell, self.table);
            let mut stack: Vec<&Expr> = vec![e];
            while let Some(e) = stack.pop() {
                self.eng.tick(1)?;
                match e {
                    Expr::Ref(r) => match cx.resolve_ref(r) {
                        Value::Ref(a) => out.push(a),
                        Value::Refs(areas) => out.extend(areas.iter().copied()),
                        _ => {}
                    },
                    Expr::Table(t) => {
                        if let Ok(a) = cx.table_area(t) {
                            out.push(a);
                        }
                    }
                    Expr::Name(n) => {
                        if let Some(def) = self.eng.name(n, home) {
                            let home = def.scope.unwrap_or(home);
                            if seen.insert((Arc::as_ptr(&def.expr) as usize, home)) {
                                homes.push((&def.expr, home));
                            }
                        }
                    }
                    Expr::Unary(_, a) | Expr::Paren(a) => stack.push(a),
                    Expr::Apply(a, args) => {
                        stack.push(a);
                        stack.extend(args.iter());
                    }
                    Expr::Binary(_, a, b) => {
                        stack.push(a);
                        stack.push(b);
                    }
                    Expr::Call(name, args) => match name.as_str() {
                        // These ask where a reference is, not what it holds.
                        "ROW" | "COLUMN" | "ROWS" | "COLUMNS" | "AREAS" | "SHEET" | "SHEETS"
                        | "ISREF" => {}
                        // These ask for the formula or the look of a cell.
                        "FORMULATEXT" | "ISFORMULA" | "CELL" if values => {}
                        "OFFSET" => stack.extend(args.iter().skip(1)),
                        // Reads the source of the pivot table, not its cells.
                        "GETPIVOTDATA" if matches!(args.get(1), Some(Expr::Ref(_))) => {
                            stack.extend(args.iter().enumerate().filter(|a| a.0 != 1).map(|a| a.1));
                            if let Some(Expr::Ref(r)) = args.get(1) {
                                if let Value::Ref(a) = cx.resolve_ref(r) {
                                    let pivots = self.eng.pivots.iter().flatten();
                                    let here = pivots.filter(|p| {
                                        p.room.sheet == a.sheet && p.room.range.overlaps(&a.range)
                                    });
                                    out.extend(here.map(|p| p.source));
                                }
                            }
                        }
                        _ => stack.extend(args.iter()),
                    },
                    Expr::Array(_)
                    | Expr::Num(_)
                    | Expr::Str(_)
                    | Expr::Bool(_)
                    | Expr::Error(_)
                    | Expr::Optional(_)
                    | Expr::Func(_)
                    | Expr::Missing => {}
                }
            }
        }
        Ok(())
    }
}

fn unsupported(name: &str) -> Stop {
    Stop::Unknown(format!("Heseb cannot calculate the function {name}"))
}

impl Engine {
    /// Whether the result of a formula may fill more than one cell. Errs on
    /// the side of yes.
    pub fn may_spill(&self, e: &Expr, sheet: u32) -> bool {
        // (expression, whether a range here would reach the result)
        let mut stack: Vec<&Expr> = vec![e];
        let mut budget = 10_000u32;
        while let Some(e) = stack.pop() {
            budget = budget.saturating_sub(1);
            if budget == 0 {
                return true;
            }
            match e {
                Expr::Ref(r) => {
                    if r.area.kind != AreaKind::Cell || matches!(r.sheet, Some(SheetRef::Span(..)))
                    {
                        return true;
                    }
                }
                Expr::Array(rows) => {
                    if rows.len() > 1 || rows.first().is_some_and(|r| r.len() > 1) {
                        return true;
                    }
                }
                Expr::Table(t) => {
                    if !t.is_one_cell() {
                        return true;
                    }
                }
                Expr::Name(n) => match self.name(n, sheet) {
                    // Nobody knows how many values it has.
                    Some(def) if !def.known => return true,
                    Some(def) => {
                        if !matches!(
                            def.expr.unparen(),
                            Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Error(_)
                        ) && !matches!(def.expr.unparen(), Expr::Ref(r) if r.area.kind == AreaKind::Cell && !matches!(r.sheet, Some(SheetRef::Span(..))))
                        {
                            return true;
                        }
                    }
                    // Bound by LET or LAMBDA: what it holds was looked at
                    // where it was bound.
                    None => {}
                },
                Expr::Unary(UnOp::Spill, _) => return true,
                Expr::Unary(UnOp::Implicit, _) => {}
                Expr::Unary(_, a) | Expr::Paren(a) => stack.push(a),
                Expr::Binary(op, a, b) => {
                    if matches!(op, BinOp::Range | BinOp::Union | BinOp::Intersect) {
                        return true;
                    }
                    stack.push(a);
                    stack.push(b);
                }
                Expr::Call(name, args) => match functions::lookup(name) {
                    None => return true,
                    Some(def) => {
                        // INDEX with a row or a column picked gives one
                        // cell; only a 0 or a gap asks for a whole line.
                        if self.picks_one(def.name, args, sheet) {
                            stack.extend(args[1..].iter());
                            continue;
                        }
                        if def.array && !asks_for_one_place(def.name, args) {
                            return true;
                        }
                        match def.kind {
                            Kind::Unsupported => {}
                            Kind::Special => stack.extend(args.iter()),
                            Kind::Fn { lift, .. } => {
                                for (i, a) in args.iter().enumerate() {
                                    if lifts(lift, i) {
                                        stack.push(a);
                                    }
                                }
                            }
                        }
                    }
                },
                // Nobody looks into what is called.
                Expr::Apply(..) => return true,
                Expr::Num(_)
                | Expr::Str(_)
                | Expr::Bool(_)
                | Expr::Error(_)
                | Expr::Optional(_)
                | Expr::Func(_)
                | Expr::Missing => {}
            }
        }
        false
    }
}

impl Engine {
    /// Whether a formula works on several values at once somewhere inside,
    /// as `SUM(A1:A3*B1:B3)` does. Such a formula is stored as an array
    /// formula; stored plainly, Excel would take one cell of each range.
    pub fn needs_array(&self, e: &Expr, sheet: u32) -> bool {
        self.works_on_arrays(e, sheet, false)
    }

    /// The same for a formula that a file stores plainly. Excel hands whole
    /// ranges to the arguments of a few functions even then.
    pub fn takes_one_of_many(&self, e: &Expr, sheet: u32) -> bool {
        self.works_on_arrays(e, sheet, true)
    }

    /// Whether a part of a plain formula may have several values.
    pub fn gives_many(&self, e: &Expr, sheet: u32) -> bool {
        self.may_spill(e, sheet) || self.works_on_arrays(e, sheet, true)
    }

    fn works_on_arrays(&self, e: &Expr, sheet: u32, plain: bool) -> bool {
        // (expression, whether one value is expected here)
        let mut stack: Vec<(&Expr, bool)> = vec![(e, plain)];
        let mut budget = 10_000u32;
        while let Some((e, single)) = stack.pop() {
            budget = budget.saturating_sub(1);
            if budget == 0 {
                return true;
            }
            match e {
                Expr::Ref(r) => {
                    if single
                        && (r.area.kind != AreaKind::Cell
                            || matches!(r.sheet, Some(SheetRef::Span(..))))
                    {
                        return true;
                    }
                }
                // A plain formula too works on all values of a constant.
                Expr::Array(rows) => {
                    if single
                        && !plain
                        && (rows.len() > 1 || rows.first().is_some_and(|r| r.len() > 1))
                    {
                        return true;
                    }
                }
                Expr::Table(t) => {
                    if single && !t.is_one_cell() {
                        return true;
                    }
                }
                Expr::Name(n) => {
                    if let Some(def) = self.name(n, sheet) {
                        if single && (!def.known || self.name_spills(n, def, sheet)) {
                            return true;
                        }
                    }
                }
                Expr::Unary(UnOp::Implicit, _) => {}
                Expr::Unary(UnOp::Spill, _) => {
                    if single {
                        return true;
                    }
                }
                Expr::Paren(a) => stack.push((a, single)),
                Expr::Unary(_, a) => stack.push((a, true)),
                Expr::Binary(op, a, b) => {
                    if matches!(op, BinOp::Range | BinOp::Union | BinOp::Intersect) {
                        if single {
                            return true;
                        }
                    } else {
                        stack.push((a, true));
                        stack.push((b, true));
                    }
                }
                Expr::Call(name, args) => match functions::lookup(name) {
                    None => {}
                    Some(def) if plain && functions::takes_arrays(def.name) => {
                        // Only what asks for one value by itself, such as
                        // the condition of IF, still takes one of many.
                        let mut inside: Vec<&Expr> = args.iter().collect();
                        if def.name == "INDEX" {
                            // Its row and its column are single values.
                            let picks = inside.drain(1.min(args.len())..);
                            stack.extend(picks.map(|a| (a, true)));
                        }
                        while let Some(e) = inside.pop() {
                            budget = budget.saturating_sub(1);
                            if budget == 0 {
                                return true;
                            }
                            match e {
                                Expr::Unary(_, a) | Expr::Paren(a) => inside.push(a),
                                Expr::Binary(_, a, b) => {
                                    inside.push(a);
                                    inside.push(b);
                                }
                                Expr::Call(name, args) => match functions::lookup(name) {
                                    Some(d) if matches!(d.kind, Kind::Special) => {
                                        stack.extend(args.iter().map(|a| (a, true)));
                                    }
                                    _ => inside.extend(args.iter()),
                                },
                                _ => {}
                            }
                        }
                    }
                    Some(def) => {
                        // What kind its value has depends on how many there
                        // are, also where it is only one.
                        if def.name == "TYPE"
                            && !matches!(args[0].unparen(), Expr::Ref(r) if r.area.kind == AreaKind::Cell)
                        {
                            return true;
                        }
                        // Older versions of Excel give one number here.
                        if plain
                            && matches!(def.name, "ROW" | "COLUMN")
                            && !asks_for_one_place(def.name, args)
                        {
                            return true;
                        }
                        if single && def.array && !asks_for_one_place(def.name, args) {
                            if !self.picks_one(def.name, args, sheet) {
                                return true;
                            }
                        }
                        match def.kind {
                            Kind::Unsupported => {}
                            // IF, LET and their kin hand their values on.
                            Kind::Special => stack.extend(args.iter().map(|a| (a, single))),
                            Kind::Fn { lift, .. } => {
                                for (i, a) in args.iter().enumerate() {
                                    // For several distances or texts these give
                                    // several references.
                                    let many = match def.name {
                                        "OFFSET" => i > 0,
                                        "INDIRECT" => true,
                                        _ => false,
                                    };
                                    stack.push((a, many || lifts(lift, i)));
                                }
                            }
                        }
                    }
                },
                Expr::Apply(f, args) if matches!(**f, Expr::Name(_)) => {
                    stack.extend(args.iter().map(|a| (a, false)));
                }
                // Nobody looks into what is called.
                Expr::Apply(..) => return true,
                Expr::Num(_)
                | Expr::Str(_)
                | Expr::Bool(_)
                | Expr::Error(_)
                | Expr::Optional(_)
                | Expr::Func(_)
                | Expr::Missing => {}
            }
        }
        false
    }
}

/// The areas on both sides of an operator between references, all on one
/// sheet.
fn areas_of(a: Value, b: Value) -> Result<(Vec<AreaRef>, Vec<AreaRef>), ErrKind> {
    let of = |v: Value| {
        // Of a list of references the first one counts.
        let v = match v {
            Value::Places(p) => p.data.first().cloned().unwrap_or(Value::Empty),
            v => v,
        };
        match v {
            Value::Ref(x) => Ok(vec![x]),
            Value::Refs(xs) => Ok(xs.to_vec()),
            Value::Err(e) => Err(e),
            _ => Err(ErrKind::Value),
        }
    };
    let (a, b) = (of(a)?, of(b)?);
    let one = a.first().map(|x| x.sheet);
    if a.iter().chain(&b).any(|x| Some(x.sheet) != one) {
        return Err(ErrKind::Value);
    }
    Ok((a, b))
}

/// Whether the function looks at the first cell only of a range in this
/// argument, though it goes through an array.
fn looks_at_first(name: &str, i: usize) -> bool {
    match name {
        "LINEST" | "LOGEST" => i >= 2,
        "GROWTH" | "TREND" => i == 3,
        "MATCH" => i == 2,
        "N" => true,
        _ => false,
    }
}

/// Whether an empty cell is a 0 for the function, while an argument left out
/// is something else.
fn tells_empty(name: &str, i: usize) -> bool {
    name.starts_with("FORECAST.ETS")
        || i == 2 && matches!(name, "ADDRESS" | "TEXTAFTER" | "TEXTBEFORE")
        || i == 1 && matches!(name, "ERF" | "WEEKNUM")
        || i == 3 && name == "XMATCH"
        || i == 5 && name == "XLOOKUP"
        || matches!(i, 4 | 7) && name == "ACCRINT"
        || i == 3 && name == "ACCRINTM"
        || i == 1
            && matches!(
                name,
                "BIN2HEX"
                    | "BIN2OCT"
                    | "DEC2BIN"
                    | "DEC2HEX"
                    | "DEC2OCT"
                    | "HEX2BIN"
                    | "HEX2OCT"
                    | "OCT2BIN"
                    | "OCT2HEX"
            )
        || matches!(
            name,
            "LINEST"
                | "LOGEST"
                | "GROWTH"
                | "TREND"
                | "TAKE"
                | "DROP"
                | "EXPAND"
                | "WRAPROWS"
                | "WRAPCOLS"
                | "GROUPBY"
                | "PIVOTBY"
                | "NETWORKDAYS.INTL"
                | "WORKDAY.INTL"
        )
}

/// Whether an error given in place of a list is what comes out, though the
/// function itself would look at the list first.
fn passes_errors(name: &str) -> bool {
    matches!(
        name,
        "CHISQ.TEST"
            | "CHITEST"
            | "CORREL"
            | "COVAR"
            | "COVARIANCE.P"
            | "COVARIANCE.S"
            | "FILTER"
            | "FORECAST"
            | "FORECAST.ETS"
            | "FORECAST.ETS.CONFINT"
            | "FORECAST.ETS.SEASONALITY"
            | "FORECAST.ETS.STAT"
            | "FORECAST.LINEAR"
            | "HLOOKUP"
            | "HYPERLINK"
            | "INTERCEPT"
            | "MATCH"
            | "PEARSON"
            | "PROB"
            | "RSQ"
            | "SLOPE"
            | "SORT"
            | "SORTBY"
            | "STEYX"
            | "SUMPRODUCT"
            | "SUMX2MY2"
            | "SUMX2PY2"
            | "SUMXMY2"
            | "T.TEST"
            | "TTEST"
            | "VLOOKUP"
            | "XMATCH"
    )
}

/// Looks after arguments that are several areas, as in `ROWS((A1,C1:C3))`:
/// most functions take none and give an error, which differs, and a few look
/// at the first area only.
fn several_areas(name: &str, args: &mut [Value]) -> Option<Value> {
    for (i, v) in args.iter_mut().enumerate() {
        let Value::Refs(areas) = v else { continue };
        // The same cells on several sheets are something else.
        if areas.windows(2).any(|w| w[0].sheet != w[1].sheet) {
            continue;
        }
        let e = match (name, i) {
            ("N" | "T" | "SHEET" | "FORMULATEXT" | "ISFORMULA", _) => {
                *v = areas.first().map_or(Value::Empty, |a| Value::Ref(*a));
                continue;
            }
            ("EXPAND", 3)
            | ("TEXTSPLIT", 5)
            | ("VALUETOTEXT", 0)
            | ("CHOOSECOLS" | "CHOOSEROWS", 1..)
            | ("FILTER", 2)
            | ("LINEST" | "LOGEST", 2..)
            | ("GROWTH" | "TREND", 3)
            | ("TEXTAFTER" | "TEXTBEFORE", 1)
            | ("TEXTJOIN", 0) => {
                *v = Value::Err(ErrKind::Value);
                continue;
            }
            (
                "ROW" | "ROWS" | "COLUMN" | "COLUMNS" | "CHOOSECOLS" | "CHOOSEROWS" | "FILTER"
                | "GROWTH" | "LINEST" | "LOGEST" | "TREND",
                _,
            )
            | ("HLOOKUP" | "VLOOKUP" | "MATCH", 2) => ErrKind::Ref,
            ("HLOOKUP" | "VLOOKUP" | "MATCH" | "LOOKUP" | "XLOOKUP" | "XMATCH", 1)
            | ("LOOKUP" | "XLOOKUP", 2) => ErrKind::NA,
            (
                "AGGREGATE" | "CORREL" | "COVAR" | "COVARIANCE.P" | "COVARIANCE.S" | "F.TEST"
                | "FORECAST" | "FORECAST.LINEAR" | "FTEST" | "FVSCHEDULE" | "GCD" | "HYPERLINK"
                | "IMPRODUCT" | "IMSUM" | "INDIRECT" | "INTERCEPT" | "LCM" | "MODE" | "MODE.MULT"
                | "MODE.SNGL" | "MULTINOMIAL" | "NETWORKDAYS" | "NETWORKDAYS.INTL" | "PEARSON"
                | "PROB" | "RSQ" | "SERIESSUM" | "SLOPE" | "SORT" | "STEYX" | "TEXTSPLIT"
                | "UNIQUE" | "WORKDAY" | "WORKDAY.INTL" | "XIRR" | "XNPV",
                _,
            )
            | ("INDEX" | "OFFSET", 1..)
            | ("SUBTOTAL", 0) => {
                if name == "AGGREGATE" && i >= 2 {
                    continue;
                }
                if name == "WORKDAY.INTL" && i == 2 {
                    ErrKind::Num
                } else {
                    ErrKind::Value
                }
            }
            _ => continue,
        };
        return Some(Value::Err(e));
    }
    None
}

/// The functions of the old Analysis ToolPak take no truth values and no
/// ranges of several cells, though arrays, and an argument left out is
/// missing. Each such argument becomes the error Excel gives for it.
fn strictly(def: &functions::FuncDef, lift: u32, args: &mut [Value]) -> R<()> {
    let of = |v: &Value, needed: bool| match v {
        Value::Bool(_) => Some(ErrKind::Value),
        Value::Empty if needed => Some(ErrKind::NA),
        Value::Ref(r) if r.range.area() > 1 => Some(ErrKind::Value),
        _ => None,
    };
    // The par of a bond may be left out, and how to count is a truth value.
    let free = |i: usize| match def.name {
        "ACCRINT" => i == 4 || i == 7,
        "ACCRINTM" => i == 3,
        _ => false,
    };
    // Lists of numbers are no single values, but must be there.
    let lists = match def.name {
        "FVSCHEDULE" => 1..2,
        "XIRR" => 0..2,
        "XNPV" => 1..3,
        _ => 0..0,
    };
    for v in &mut args[lists] {
        if let Some(e) = match &*v {
            Value::Ref(_) | Value::Text(_) => None,
            v => of(v, true),
        } {
            *v = Value::Err(e);
        }
    }
    let arrays = args.iter().any(|v| matches!(v, Value::Array(_)));
    for (i, v) in args.iter_mut().enumerate().filter(|(i, _)| lifts(lift, *i)) {
        if free(i) && (matches!(v, Value::Empty) || i == 7 && matches!(v, Value::Bool(_))) {
            continue;
        }
        // Which days are free is looked at in a way of its own.
        if i == 2 && def.name.ends_with("DAYS.INTL") || i == 2 && def.name == "WORKDAY.INTL" {
            if v.is_err() {
                *v = Value::Err(if def.name == "WORKDAY.INTL" {
                    ErrKind::Num
                } else {
                    ErrKind::Value
                });
            }
            continue;
        }
        if let Value::Array(a) = v {
            if a.data.iter().any(|v| matches!(v, Value::Bool(_))) {
                let data = a.data.iter().map(|v| match of(v, false) {
                    Some(e) => Value::Err(e),
                    None => v.clone(),
                });
                let data = data.collect();
                *v = Value::Array(Arc::new(Array { data, ..**a }));
            }
        } else if let Some(e) = of(v, i < def.min as usize) {
            if arrays && matches!(v, Value::Ref(_)) {
                return Err(functions::open_question("for an array beside a range here"));
            }
            *v = Value::Err(e);
        }
    }
    Ok(())
}

/// Looks after arguments that are left out where Excel does not take them for
/// empty cells. False says that it gives `#N/A`.
fn left_out(name: &str, args: &[Expr], vals: &mut Vec<Value>) -> bool {
    // What a name stands for may be nothing too.
    let nothing = |i: usize, v: &Value| {
        matches!(v, Value::Empty) && matches!(args[i].unparen(), Expr::Missing | Expr::Name(_))
    };
    match name {
        "GCD" | "LCM" | "MULTINOMIAL" | "IMSUM" | "IMPRODUCT" | "PRODUCT" => {
            if name != "PRODUCT" && vals.first().is_some_and(|v| nothing(0, v)) {
                return false;
            }
            let mut i = 0;
            vals.retain(|v| {
                i += 1;
                !nothing(i - 1, v)
            });
        }
        "TEXTJOIN" if vals.get(1).is_some_and(|v| nothing(1, v)) => vals[1] = Value::Bool(true),
        "ADDRESS" if vals.get(4).is_some_and(|v| nothing(4, v)) => vals.truncate(4),
        "BINOM.DIST.RANGE" | "PROB" if vals.get(3).is_some_and(|v| nothing(3, v)) => {
            vals[3] = vals[2].clone();
        }
        "CEILING.MATH" | "FLOOR.MATH" | "CEILING.PRECISE" | "FLOOR.PRECISE" | "ISO.CEILING"
        | "SEQUENCE" | "MAKEARRAY" | "FIXED" | "PERCENTRANK" | "PERCENTRANK.INC"
        | "PERCENTRANK.EXC" => {
            let default = |i: usize| match (name, i) {
                ("SEQUENCE", _) | ("MAKEARRAY", 0 | 1) => Some(1.0),
                ("FIXED", 1) => Some(2.0),
                ("PERCENTRANK" | "PERCENTRANK.INC" | "PERCENTRANK.EXC", 2) => Some(3.0),
                (
                    "FIXED" | "MAKEARRAY" | "PERCENTRANK" | "PERCENTRANK.INC" | "PERCENTRANK.EXC",
                    _,
                ) => None,
                (_, 1) => Some(1.0),
                _ => None,
            };
            for (i, v) in vals.iter_mut().enumerate() {
                if let (true, Some(n)) = (nothing(i, v), default(i)) {
                    *v = Value::Num(n);
                }
            }
        }
        _ => {}
    }
    true
}

/// Whether this is `ROW` or `COLUMN` of one cell, which gives one number
/// though of a range it gives many.
pub fn asks_for_one_place(name: &str, args: &[Expr]) -> bool {
    matches!(name, "ROW" | "COLUMN")
        && match args {
            [] => true,
            [a] => match a.unparen() {
                Expr::Ref(r) => {
                    r.area.kind == AreaKind::Cell && !matches!(r.sheet, Some(SheetRef::Span(..)))
                }
                Expr::Table(t) => t.is_one_cell(),
                Expr::Call(name, args) => {
                    name == "INDEX"
                        && args.len() > 2
                        && picks_place(args)
                        && args[1..]
                            .iter()
                            .all(|a| matches!(a.unparen(), Expr::Num(_)))
                }
                _ => false,
            },
            _ => false,
        }
}

impl Engine {
    /// Whether this is surely a single row or column. With a row alone, `INDEX`
    /// gives all of the row where there are several columns.
    fn is_line(&self, e: &Expr, sheet: u32) -> bool {
        let e = match e.unparen() {
            Expr::Name(n) => match self.name(n, sheet) {
                Some(def) => def.expr.unparen(),
                None => return false,
            },
            e => e,
        };
        match e {
            Expr::Ref(r) => {
                let a = r.area.range;
                !matches!(r.sheet, Some(SheetRef::Span(..))) && (a.r1 == a.r2 || a.c1 == a.c2)
            }
            Expr::Table(t) => t.is_one_cell() || t.columns.as_ref().is_some_and(|(a, b)| a == b),
            Expr::Array(rows) => rows.len() == 1 || rows.iter().all(|r| r.len() == 1),
            _ => false,
        }
    }

    /// Whether this is `INDEX` with a row or a column picked, which gives one
    /// cell; a 0 or a gap asks for a whole line, and so does a row alone.
    pub fn picks_one(&self, name: &str, args: &[Expr], sheet: u32) -> bool {
        name == "INDEX" && picks_place(args) && (args.len() > 2 || self.is_line(&args[0], sheet))
    }
}

/// Whether neither the row nor the column that `INDEX` is given is a 0 or a
/// gap.
fn picks_place(args: &[Expr]) -> bool {
    args.len() >= 2
        && !args[1..].iter().any(|a| {
            matches!(a.unparen(), Expr::Missing) || matches!(a.unparen(), Expr::Num(n) if *n == 0.0)
        })
}

/// The shape of a result.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    rows: usize,
    cols: usize,
    more: usize,
}

impl Shape {
    /// How many values are to be found.
    const fn count(self) -> u64 {
        (self.rows * self.cols) as u64
    }

    /// Their places, row after row.
    fn places(self) -> impl Iterator<Item = (usize, usize)> {
        (0..self.rows).flat_map(move |r| (0..self.cols).map(move |c| (r, c)))
    }

    /// The values at these places as one.
    fn grid(self, data: Vec<Value>) -> Value {
        Value::Array(Arc::new(Array {
            rows: self.rows,
            cols: self.cols,
            data,
            more: self.more,
        }))
    }
}

/// The shape that holds all the values when arrays of different sizes meet.
pub fn shape(vals: &[&Value]) -> R<Shape> {
    let arrays = || {
        vals.iter().filter_map(|v| match v {
            Value::Array(a) => Some(a),
            _ => None,
        })
    };
    let height = arrays().map(|a| a.height()).max().unwrap_or(1);
    let cols = arrays().map(|a| a.cols).max().unwrap_or(1);
    // Where the shorter arrays are over and the others have come to what
    // they repeat, all further rows are the same.
    let rows = arrays()
        .map(|a| match a.height() {
            1 => 1,
            h if h < height => h + 1,
            _ => a.rows,
        })
        .max()
        .unwrap_or(1)
        .min(height);
    if rows.saturating_mul(cols) > MAX_ARRAY_CELLS {
        return Err(Stop::Unknown(
            "the array is larger than Heseb calculates with".into(),
        ));
    }
    Ok(Shape {
        rows,
        cols,
        more: height - rows,
    })
}

/// The value at a place of an array, or the value itself.
pub fn at(v: &Value, r: usize, c: usize) -> Value {
    match v {
        Value::Array(a) => a.get_broadcast(r, c),
        other => other.clone(),
    }
}

/// Whether the argument takes one value. The last two bits stand for all
/// further arguments, which may come in pairs.
pub const fn lifts(lift: u32, i: usize) -> bool {
    let bit = if i > 31 { 30 + i % 2 } else { i };
    lift >> bit & 1 == 1
}

/// A constant array.
fn constants(rows: &[Vec<Expr>]) -> R<Value> {
    let cols = rows.first().map_or(0, Vec::len);
    let mut data = Vec::with_capacity(rows.len() * cols);
    for row in rows {
        for v in row {
            data.push(match v {
                Expr::Num(n) => Value::Num(*n),
                Expr::Str(s) => Value::text(s),
                Expr::Bool(b) => Value::Bool(*b),
                Expr::Error(k) => Value::Err(*k),
                _ => Value::Err(ErrKind::Value),
            });
        }
    }
    Ok(Value::Array(Arc::new(Array::new(
        rows.len().max(1),
        cols.max(1),
        data,
    ))))
}

fn zero_if_empty(v: Value) -> Value {
    match v {
        Value::Empty => Value::Num(0.0),
        other => other,
    }
}

fn same_kind(a: &Value, b: &Value) -> bool {
    matches!(
        (a, b),
        (Value::Num(_) | Value::Empty, Value::Num(_) | Value::Empty)
            | (Value::Text(_) | Value::Empty, Value::Text(_) | Value::Empty)
            | (Value::Bool(_), Value::Bool(_))
    )
}

/// A number from a single value.
pub fn to_num(v: &Value) -> Result<f64, ErrKind> {
    match v {
        Value::Num(n) => Ok(*n),
        Value::Empty => Ok(0.0),
        Value::Bool(b) => Ok(f64::from(u8::from(*b))),
        Value::Text(s) => parse_number(s).ok_or(ErrKind::Value),
        Value::Err(e) => Err(*e),
        _ => Err(ErrKind::Value),
    }
}

/// A text from a single value.
pub fn to_text(v: &Value) -> Result<String, ErrKind> {
    match v {
        Value::Text(s) => Ok(s.to_string()),
        Value::Num(n) => Ok(general(*n)),
        Value::Empty => Ok(String::new()),
        Value::Bool(b) => Ok(if *b { "TRUE" } else { "FALSE" }.into()),
        Value::Err(e) => Err(*e),
        _ => Err(ErrKind::Value),
    }
}

/// A truth value from a single value.
pub fn to_bool(v: &Value) -> Result<bool, ErrKind> {
    match v {
        Value::Bool(b) => Ok(*b),
        Value::Num(n) => Ok(*n != 0.0),
        Value::Empty => Ok(false),
        Value::Text(s) => {
            if s.eq_ignore_ascii_case("TRUE") {
                Ok(true)
            } else if s.eq_ignore_ascii_case("FALSE") {
                Ok(false)
            } else {
                Err(ErrKind::Value)
            }
        }
        Value::Err(e) => Err(*e),
        _ => Err(ErrKind::Value),
    }
}

/// A number that Excel can hold, or `#NUM!`.
pub fn finite(n: f64) -> Result<f64, ErrKind> {
    if n.is_finite() {
        Ok(n)
    } else {
        Err(ErrKind::Num)
    }
}

/// Functions whose work does not grow with the arrays they are given, only
/// with what they give back.
const PICKS: &[&str] = &["INDEX", "ROWS", "COLUMNS", "TAKE", "DROP"];

/// Whether a function adds up a series or searches for its result, which
/// takes hundreds of rounds whatever it is given.
fn searches(name: &str) -> bool {
    const BEGIN: &[&str] = &[
        "BESSEL", "BETA", "BINOM", "CHI", "F.", "FDIST", "FINV", "GAMMA", "NEGBINOM", "T.",
        "TDIST", "TINV",
    ];
    BEGIN.iter().any(|b| name.starts_with(b)) || name == "CRITBINOM"
}

/// The values of an array, beyond the first few.
fn cells(v: &Value) -> u64 {
    match v {
        Value::Array(a) => a.data.len().saturating_sub(8) as u64,
        Value::Places(p) => p.data.len() as u64,
        _ => 0,
    }
}

/// What an operator gives for two values, and the steps it counts as because
/// of long texts. A text that is made counts in full, since it takes memory.
fn scalar_binary(op: BinOp, a: &Value, b: &Value) -> (Value, u64) {
    if let Value::Err(e) = a {
        return (Value::Err(*e), 0);
    }
    if let Value::Err(e) = b {
        return (Value::Err(*e), 0);
    }
    let arith = |f: fn(f64, f64) -> Result<f64, ErrKind>| -> Value {
        match (to_num(a), to_num(b)) {
            (Ok(x), Ok(y)) => match f(x, y).and_then(finite) {
                Ok(n) => Value::Num(n),
                Err(e) => Value::Err(e),
            },
            (Err(e), _) | (_, Err(e)) => Value::Err(e),
        }
    };
    let v = match op {
        BinOp::Add => arith(|x, y| Ok(snap(x + y, x, y))),
        BinOp::Sub => arith(|x, y| Ok(snap(x - y, x, y))),
        BinOp::Mul => arith(|x, y| Ok(x * y)),
        BinOp::Div => arith(|x, y| {
            if y == 0.0 {
                Err(ErrKind::Div0)
            } else {
                Ok(x / y)
            }
        }),
        BinOp::Pow => arith(power),
        BinOp::Concat => match (to_text(a), to_text(b)) {
            (Ok(x), Ok(y)) => {
                // A cell holds 32767 characters; a longer text is an error.
                let max = functions::MAX_TEXT;
                let long = x.len() + y.len() > max
                    && x.encode_utf16().count() + y.encode_utf16().count() > max;
                if long {
                    Value::Err(ErrKind::Value)
                } else {
                    Value::from(x + &y)
                }
            }
            (Err(e), _) | (_, Err(e)) => Value::Err(e),
        },
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            let asked = match op {
                BinOp::Eq | BinOp::Ne => Asked::Same,
                _ => Asked::First,
            };
            let (o, cost) = compare_for(a, b, asked);
            let holds = match op {
                BinOp::Eq => o == Ordering::Equal,
                BinOp::Ne => o != Ordering::Equal,
                BinOp::Lt => o == Ordering::Less,
                BinOp::Le => o != Ordering::Greater,
                BinOp::Gt => o == Ordering::Greater,
                _ => o != Ordering::Less,
            };
            return (Value::Bool(holds), cost);
        }
        BinOp::Range | BinOp::Union | BinOp::Intersect => Value::Err(ErrKind::Value),
    };
    // Looking for a number in a text means reading it.
    let read = length(a) + length(b);
    let cost = if op == BinOp::Concat {
        length(&v).max(read / 2)
    } else {
        read
    };
    (v, cost)
}

/// A sum or a difference that is only rounding noise next to its operands
/// is zero, as in Excel: `0.1+0.2-0.3` gives 0.
fn snap(result: f64, x: f64, y: f64) -> f64 {
    if result != 0.0 && result.abs() < x.abs().max(y.abs()) * 1e-15 {
        0.0
    } else {
        result
    }
}

/// `x^y` with the errors Excel gives.
pub fn power(x: f64, y: f64) -> Result<f64, ErrKind> {
    if x == 0.0 && y == 0.0 {
        return Err(ErrKind::Num);
    }
    if x == 0.0 && y < 0.0 {
        return Err(ErrKind::Div0);
    }
    let r = x.powf(y);
    if r.is_nan() || r.is_infinite() {
        return Err(ErrKind::Num);
    }
    Ok(r)
}

/// What `SWITCH` gives for single values: the one to look for, and pairs.
fn switched(cx: &mut Cx, one: &[Value]) -> R<Value> {
    let (v, rest) = (&one[0], &one[1..]);
    if v.is_err() {
        return Ok(v.clone());
    }
    for pair in rest.as_chunks::<2>().0 {
        if pair[0].is_err() {
            return Ok(pair[0].clone());
        }
        let (order, cost) = compare_for(v, &pair[0], Asked::Same);
        cx.eng.tick(cost)?;
        if order == Ordering::Equal && same_kind(v, &pair[0]) {
            return Ok(zero_if_empty(pair[1].clone()));
        }
    }
    Ok(match rest.len() % 2 {
        1 => zero_if_empty(rest[rest.len() - 1].clone()),
        _ => Value::Err(ErrKind::NA),
    })
}
