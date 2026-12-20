//! Calculated fields of pivot tables: a formula over other fields, worked
//! out as Excel does it, from the sums of those fields in each place.

use super::*;
use crate::formula::ast::Expr;
use crate::formula::eval::Cx as EvalCx;
use crate::formula::functions::pivot::Tally;
use crate::model::PivotFunction;

/// The longest formula of a calculated field.
const MAX_FORMULA: usize = 8_192;

/// Functions that reach for cells, the pivot table itself or what changes
/// by the moment, which a field worked out from sums has none of, and those
/// that take only ranges, which Excel does not open in a calculated field.
const REFUSED: &[&str] = &[
    "AGGREGATE",
    "AREAS",
    "AVERAGEIF",
    "AVERAGEIFS",
    "CELL",
    "COLUMN",
    "COLUMNS",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "FORMULATEXT",
    "GETPIVOTDATA",
    "HYPERLINK",
    "INDIRECT",
    "INFO",
    "ISFORMULA",
    "ISREF",
    "MAXIFS",
    "MINIFS",
    "NOW",
    "OFFSET",
    "RAND",
    "RANDARRAY",
    "RANDBETWEEN",
    "ROW",
    "ROWS",
    "SHEET",
    "SHEETS",
    "SUBTOTAL",
    "SUMIF",
    "SUMIFS",
    "TODAY",
];

/// A calculated field.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanCalc {
    /// The field, as a place in the fields of the pivot table.
    pub field: usize,
    /// The formula as the file stores it, without `=`.
    pub text: String,
    /// The columns of the source it adds up, also through the calculated
    /// fields it reads: the header and the place in the source.
    pub reads: Vec<(String, usize)>,
    /// The formulas worked out in turn: first the calculated fields it
    /// reads, last its own.
    steps: Vec<Step>,
}

/// One formula of a calculated field.
#[derive(Debug, Clone, PartialEq)]
struct Step {
    expr: Arc<Expr>,
    /// The names in the formula, and what they stand for.
    names: Vec<(String, Arg)>,
}

/// What a name in a formula stands for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Arg {
    /// The sum of a column, as a place in `reads`.
    Sum(usize),
    /// What an earlier step gave.
    Step(usize),
}

/// A formula as read, before the fields it reads are followed.
struct Read {
    text: String,
    expr: Arc<Expr>,
    /// The names and the fields they stand for.
    names: Vec<(String, usize)>,
}

impl Builder<'_> {
    /// Reads the calculated fields of a pivot table. They are added to
    /// `fields`, and their names to `names`.
    pub(super) fn pivot_calcs(
        &mut self,
        p: &crate::model::Pivot,
        sources: usize,
        fields: &mut Vec<String>,
        names: &mut HashMap<String, usize>,
        path: &str,
    ) -> Option<Vec<PlanCalc>> {
        if p.calculated.len() > 64 {
            self.err(
                &format!("{path}/calculated"),
                "a pivot table has up to 64 calculated fields",
                None,
            );
            return None;
        }
        let first = fields.len();
        let mut paths = Vec::new();
        for (name, formula) in &p.calculated {
            let cp = format!("{path}/calculated/{}", crate::decode::segment(name));
            let name = self.clean(name, &cp)?.trim().to_owned();
            if name.is_empty() || utf16_len(&name) > 255 || name.contains(['\n', '\t']) {
                self.err(
                    &cp,
                    "the name of a calculated field has 1 to 255 characters on one line",
                    None,
                );
                return None;
            }
            if names.contains_key(&name.to_lowercase()) {
                self.err(
                    &cp,
                    format!("\"{name}\" is already the name of a field"),
                    Some("give the calculated field another name".into()),
                );
                return None;
            }
            names.insert(name.to_lowercase(), fields.len());
            fields.push(name);
            paths.push((cp, formula));
        }
        let mut read = Vec::new();
        for (cp, formula) in &paths {
            read.push(self.calc_formula(formula, fields, (sources, first), cp)?);
        }
        let mut out = Vec::new();
        for (i, (cp, _)) in paths.iter().enumerate() {
            // The calculated fields it reads, each before those reading it.
            let mut order: Vec<usize> = Vec::new();
            let mut path_now: Vec<usize> = Vec::new();
            if let Err(k) = calc_order(&read, i, first, &mut order, &mut path_now) {
                self.err(
                    cp,
                    format!(
                        "\"{}\" reads itself through \"{}\"",
                        fields[first + i],
                        fields[first + k]
                    ),
                    Some(
                        "a calculated field reads columns and other calculated fields, not itself"
                            .into(),
                    ),
                );
                return None;
            }
            let mut reads: Vec<(String, usize)> = Vec::new();
            let mut steps: Vec<Step> = Vec::new();
            for &k in &order {
                let mut bound = Vec::new();
                for (n, f) in &read[k].names {
                    let arg = match f.checked_sub(first) {
                        Some(c) => Arg::Step(order.iter().position(|&o| o == c)?),
                        None => {
                            let at = match reads.iter().position(|r| r.1 == *f) {
                                Some(at) => at,
                                None => {
                                    reads.push((fields[*f].clone(), *f));
                                    reads.len() - 1
                                }
                            };
                            Arg::Sum(at)
                        }
                    };
                    bound.push((n.clone(), arg));
                }
                steps.push(Step {
                    expr: read[k].expr.clone(),
                    names: bound,
                });
            }
            out.push(PlanCalc {
                field: first + i,
                text: read[i].text.clone(),
                reads,
                steps,
            });
        }
        Some(out)
    }

    /// Reads the formula of a calculated field. Of `fields`, it may read the
    /// columns of the source, before `sources`, and the calculated fields,
    /// from `calcs` on; those between are groups.
    fn calc_formula(
        &mut self,
        formula: &str,
        fields: &[String],
        (sources, calcs): (usize, usize),
        path: &str,
    ) -> Option<Read> {
        let text = formula.trim();
        let text = text.strip_prefix('=').unwrap_or(text).trim().to_owned();
        if text.is_empty() || text.len() > MAX_FORMULA {
            self.err(
                path,
                format!("a formula of a calculated field has 1 to {MAX_FORMULA} bytes"),
                None,
            );
            return None;
        }
        // Names in quotes, such as 'Unit price', become plain ones, with a
        // beginning no field has and the formula does not hold.
        let lower = text.to_lowercase();
        let mut mark = "_hf".to_owned();
        while lower.contains(&mark) || fields.iter().any(|f| f.to_lowercase().starts_with(&mark)) {
            mark.push('_');
        }
        let mut plain = String::with_capacity(text.len());
        let mut quoted: Vec<String> = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    plain.push(c);
                    for d in chars.by_ref() {
                        plain.push(d);
                        if d == '"' {
                            break;
                        }
                    }
                }
                '\'' => {
                    let mut name = String::new();
                    loop {
                        match chars.next() {
                            Some('\'') if chars.peek() == Some(&'\'') => {
                                chars.next();
                                name.push('\'');
                            }
                            Some('\'') | None => break,
                            Some(d) => name.push(d),
                        }
                    }
                    plain.push_str(&format!(" {mark}{} ", quoted.len()));
                    quoted.push(name);
                }
                c => plain.push(c),
            }
        }
        let field_of = |n: &str| -> Option<usize> {
            let n = match n
                .strip_prefix(mark.as_str())
                .and_then(|i| i.parse::<usize>().ok())
            {
                Some(i) => quoted.get(i)?.as_str(),
                None => n,
            };
            let n = n.trim().to_lowercase();
            (fields.iter().enumerate())
                .filter(|(i, _)| *i < sources || *i >= calcs)
                .find(|(_, f)| f.trim().to_lowercase() == n)
                .map(|(i, _)| i)
        };
        let expr = match crate::formula::parse::parse_with(&plain, &|n| field_of(n).is_some()) {
            Ok(e) => e,
            Err(e) => {
                self.err(
                    path,
                    format!("the formula cannot be read: {}", e.message),
                    e.hint,
                );
                return None;
            }
        };
        let mut names: Vec<(String, usize)> = Vec::new();
        let mut problem: Option<String> = None;
        expr.walk(|e| {
            if problem.is_some() {
                return;
            }
            match e {
                Expr::Name(n) => match field_of(n) {
                    Some(f) => {
                        if !names.iter().any(|r| r.0 == *n) {
                            names.push((n.clone(), f));
                        }
                    }
                    None => problem = Some(format!("the source has no column \"{n}\"")),
                },
                Expr::Call(name, _) if crate::formula::functions::lookup(name).is_none() => {
                    problem = Some(format!("{name} is no function Heseb knows"));
                }
                Expr::Call(name, _) if REFUSED.contains(&name.to_uppercase().as_str()) => {
                    problem = Some(format!(
                        "{name} works on cells or on what changes by the moment, and a calculated field has neither"
                    ));
                }
                Expr::Ref(_) | Expr::Table(_) => {
                    problem = Some(
                        "a calculated field reads fields, not cells (a field named like a cell, such as 'A1', stands in quotes)"
                            .into(),
                    );
                }
                Expr::Func(_) | Expr::Apply(..) | Expr::Optional(_) => {
                    problem = Some("a calculated field reads fields and calls functions".into());
                }
                Expr::Array(_) => {
                    problem = Some("a calculated field gives one number, and holds no list such as {1,2}".into());
                }
                _ => {}
            }
        });
        if let Some(p) = problem {
            let names: Vec<&str> = fields[..sources].iter().map(String::as_str).collect();
            let hint = format!(
                "such as \"=Qty*Price\"; names with spaces stand in quotes, as 'Unit price'; the columns are {}",
                names.join(", ")
            );
            self.err(path, p, Some(hint));
            return None;
        }
        // As the file stores it: newer functions with their prefix, and
        // names in quotes again.
        let printer = crate::formula::ast::Printer {
            dialect: crate::formula::ast::Dialect::File,
            this_table: None,
            prefix: &crate::formula::functions::file_prefix,
        };
        let mut text = printer.print(&expr);
        for (i, name) in quoted.iter().enumerate().rev() {
            let quoted = format!("'{}'", name.replace('\'', "''"));
            text = text.replace(&format!("{mark}{i}"), &quoted);
        }
        Some(Read {
            text,
            expr: Arc::new(expr),
            names,
        })
    }

    /// What a calculated field gives from the sums of the columns it
    /// reads, in the order of `reads`. `None` if Heseb cannot tell.
    pub(super) fn calc_value(&self, calc: &PlanCalc, sums: &[Tally]) -> Option<Value> {
        calc.value(&self.eng, sums)
    }

    /// How many formulas a calculated field works out for each sum.
    pub(super) fn calc_steps(calc: &PlanCalc) -> u64 {
        calc.steps.len() as u64
    }
}

impl PlanCalc {
    /// What it gives from the sums of the columns it reads, in the order
    /// of `reads`. `None` if Heseb cannot tell.
    pub fn value(&self, eng: &crate::formula::engine::Engine, sums: &[Tally]) -> Option<Value> {
        let calc = self;
        let mut done: Vec<Value> = Vec::with_capacity(calc.steps.len());
        for step in &calc.steps {
            let mut cx = EvalCx::new(eng, 0, CellRef::new(0, 0), None);
            for (name, arg) in &step.names {
                let v = match *arg {
                    Arg::Sum(i) => sums
                        .get(i)?
                        .result(PivotFunction::Sum)
                        .unwrap_or(Value::Num(0.0)),
                    Arg::Step(i) => done.get(i)?.clone(),
                };
                cx.bind(name, v);
            }
            let v = match cx.eval_top(&step.expr) {
                // One value in a list is that value.
                Ok(Value::Array(a)) if a.rows == 1 && a.cols == 1 => Ok(a.get(0, 0).clone()),
                v => v,
            };
            let v = match v {
                Ok(Value::Num(n)) if n.is_finite() => Value::Num(n),
                Ok(Value::Num(_)) => Value::Err(crate::formula::ast::ErrKind::Num),
                Ok(Value::Err(e)) => Value::Err(e),
                Ok(Value::Bool(b)) => Value::Num(f64::from(u8::from(b))),
                Ok(Value::Empty) => Value::Num(0.0),
                Ok(Value::Text(_)) => Value::Err(crate::formula::ast::ErrKind::Value),
                Err(crate::formula::engine::Stop::Err(e)) => Value::Err(e),
                _ => return None,
            };
            done.push(v);
        }
        done.pop()
    }
}

/// Puts the calculated fields that `i` reads into `order`, each after
/// those it reads, and `i` last. Gives the field that leads back to one on
/// the way.
fn calc_order(
    read: &[Read],
    i: usize,
    first: usize,
    order: &mut Vec<usize>,
    on: &mut Vec<usize>,
) -> Result<(), usize> {
    if order.contains(&i) {
        return Ok(());
    }
    if on.contains(&i) {
        return Err(*on.last().unwrap_or(&i));
    }
    on.push(i);
    for (_, f) in &read[i].names {
        if let Some(k) = f.checked_sub(first) {
            calc_order(read, k, first, order, on)?;
        }
    }
    on.pop();
    order.push(i);
    Ok(())
}
