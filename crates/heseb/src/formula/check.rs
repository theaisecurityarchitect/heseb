//! Checks a formula without calculating it: known functions, the right
//! number of arguments, and references that exist.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::ast::{BinOp, ErrKind, Expr, SheetRef, TableItem};
use super::engine::Engine;
use super::functions;
use super::parse::bound_names;
use crate::addr::CellRef;
use crate::decode::closest;

/// Something wrong with a formula.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// What is wrong.
    pub message: String,
    /// How to put it right, if that can be told.
    pub hint: Option<String>,
}

fn finding(message: String, hint: Option<String>) -> Finding {
    Finding { message, hint }
}

fn did_you_mean<'a>(word: &str, options: impl IntoIterator<Item = &'a str>) -> Option<String> {
    closest(word, options).map(|c| format!("did you mean {c}?"))
}

/// Checks the formula in a cell. `table` is the table whose rows hold it.
pub fn check(
    expr: &Expr,
    eng: &Engine,
    sheet: u32,
    cell: CellRef,
    table: Option<u32>,
) -> Vec<Finding> {
    look(expr, eng, sheet, cell, table, true)
}

/// Whether the formula in a cell passes the check. This does not look for
/// the hints an author needs, which takes long in a large workbook.
pub fn sound(expr: &Expr, eng: &Engine, sheet: u32, cell: CellRef, table: Option<u32>) -> bool {
    look(expr, eng, sheet, cell, table, false).is_empty()
}

/// Where a link made by a formula leads, if that is to a page, a mail or a
/// place in the workbook. Anything else may be a file or a program.
fn leads_to_the_web(target: &Expr) -> bool {
    let mut first = target.unparen();
    let mut joined = false;
    while let Expr::Binary(BinOp::Concat, a, _) = first {
        first = a.unparen();
        joined = true;
    }
    let Expr::Str(s) = first else { return false };
    // A place in the workbook: "#[file]S!A1" is one in another, so the sheet
    // must stand there already where more is joined on.
    if let Some(place) = s.strip_prefix('#') {
        return !place.contains(['[', '\\', ':']) && (!joined || place.contains('!'));
    }
    let s = s.to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|w| s.starts_with(w))
}

/// What a part of a formula does that reaches out of the workbook.
fn way_out(e: &Expr) -> Option<&'static str> {
    match e {
        Expr::Func(name) if name == "HYPERLINK" => Some("HYPERLINK"),
        Expr::Func(name) => functions::reaches_out(name),
        Expr::Call(name, args) if name == "HYPERLINK" => args
            .first()
            .is_some_and(|a| !leads_to_the_web(a))
            .then_some("HYPERLINK"),
        Expr::Call(name, _) => functions::reaches_out(name),
        _ => None,
    }
}

/// The names of a workbook that reach out of it, by themselves or through
/// others, in lower case and without their sheet.
pub fn names_that_reach_out(names: &[(String, Arc<Expr>)]) -> HashMap<String, &'static str> {
    let mut out: HashMap<String, &'static str> = HashMap::new();
    let mut used_by: HashMap<String, Vec<&str>> = HashMap::new();
    let mut open: Vec<String> = Vec::new();
    for (name, expr) in names {
        expr.walk(|e| {
            if let Some(what) = way_out(e) {
                if out.insert(name.clone(), what).is_none() {
                    open.push(name.clone());
                }
            }
            if let Expr::Name(n) | Expr::Call(n, _) = e {
                used_by.entry(bare(n)).or_default().push(name);
            }
        });
    }
    while let Some(name) = open.pop() {
        let what = out[&name];
        for user in used_by.remove(&name).unwrap_or_default() {
            if !out.contains_key(user) {
                out.insert(user.to_owned(), what);
                open.push(user.to_owned());
            }
        }
    }
    out
}

/// A name in lower case, without the sheet it belongs to.
pub fn bare(name: &str) -> String {
    let name = name.rsplit_once('!').map_or(name, |(_, n)| n);
    name.to_lowercase()
}

/// Notes what in a new formula reaches out of the workbook, also through the
/// names of the workbook. Where that is not wanted, it is a finding.
pub fn note_outside(expr: &Expr, eng: &Engine, sheet: u32) -> Vec<Finding> {
    let mut out = Vec::new();
    expr.walk(|e| {
        if let Some(what) = way_out(e) {
            outside(what, None, eng, &mut out);
            return;
        }
        // Whether LET or LAMBDA gives the name another meaning here is not
        // looked at: it may do so in one place and not in another.
        let (Expr::Name(n) | Expr::Call(n, _)) = e else {
            return;
        };
        if matches!(e, Expr::Call(..)) && functions::lookup(n).is_some() {
            return;
        }
        if let Some(what) = eng.reaching.get(&bare(n)) {
            outside(what, Some(n), eng, &mut out);
        } else if eng.closed && eng.name(n, sheet).is_some_and(|d| !d.known) {
            out.push(finding(
                format!(
                    "Heseb cannot tell whether the name \"{n}\" reaches out of the workbook, which is switched off here"
                ),
                None,
            ));
        }
    });
    out
}

/// Notes that a new formula reaches out of the workbook, and refuses it
/// where that is not wanted.
fn outside(what: &'static str, name: Option<&str>, eng: &Engine, out: &mut Vec<Finding>) {
    *eng.outside.borrow_mut().entry(what).or_default() += 1;
    if eng.closed {
        let who = match name {
            Some(n) => format!("the name \"{n}\" uses {what} and"),
            None => what.to_owned(),
        };
        out.push(finding(
            format!("{who} reaches out of the workbook, which is switched off here"),
            (what == "HYPERLINK" && name.is_none()).then(|| {
                "let its address begin with a text such as \"https://\", \"mailto:\" or \"#\""
                    .into()
            }),
        ));
    }
}

/// What to say of the new formulas that reach out of the workbook.
pub fn outside_warning(eng: &Engine) -> Option<(String, String)> {
    let seen = eng.outside.borrow();
    let count: usize = seen.values().sum();
    let names: Vec<&str> = seen.keys().copied().collect();
    (count > 0 && !eng.closed).then(|| {
        (
            format!(
                "{count} use(s) of functions that reach out of the workbook once Excel calculates them or a link is clicked: {}",
                names.join(", ")
            ),
            "make sure that the addresses and what is sent to them are wanted".into(),
        )
    })
}

fn look(
    expr: &Expr,
    eng: &Engine,
    sheet: u32,
    cell: CellRef,
    table: Option<u32>,
    hints: bool,
) -> Vec<Finding> {
    let mut out = if hints {
        note_outside(expr, eng, sheet)
    } else {
        Vec::new()
    };
    // Names bound by LET and LAMBDA anywhere in the formula.
    let mut bound: HashSet<String> = HashSet::new();
    expr.walk(|e| {
        bound.extend(bound_names(e).map(str::to_ascii_lowercase));
    });
    let is_bound = |n: &str| !bound.is_empty() && bound.contains(&n.to_ascii_lowercase());
    let sheet_names: Vec<&str> = if hints {
        eng.sheets.iter().map(|s| s.name.as_str()).collect()
    } else {
        Vec::new()
    };
    let check_sheet = |name: &str, out: &mut Vec<Finding>| {
        if eng.sheet_by_name(name).is_none() {
            out.push(finding(
                format!("there is no sheet named \"{name}\""),
                did_you_mean(name, sheet_names.iter().copied())
                    .or_else(|| Some(format!("the sheets are: {}", sheet_names.join(", ")))),
            ));
        }
    };
    expr.walk(|e| match e {
        // One finding is enough where nobody reads them.
        _ if !hints && !out.is_empty() => {}
        Expr::Ref(r) => match &r.sheet {
            Some(SheetRef::One(s)) => check_sheet(s, &mut out),
            Some(SheetRef::Span(a, b)) => {
                check_sheet(a, &mut out);
                check_sheet(b, &mut out);
            }
            None => {}
        },
        // Excel repairs a file with a longer text in a formula.
        Expr::Str(s) if hints && s.len() > 255 && s.encode_utf16().count() > 255 => {
            out.push(finding(
                "a text inside a formula has up to 255 characters".into(),
                Some("join shorter texts with &, or put the text into a cell".into()),
            ));
        }
        Expr::Error(ErrKind::Ref) => out.push(finding(
            "the formula holds #REF!, a reference to something that is gone".into(),
            None,
        )),
        Expr::Name(n) => {
            if is_bound(n) {
                return;
            }
            if let Some(def) = eng.name(n, sheet) {
                // A name nobody can look into: an author may use it, Excel
                // calculates the formula.
                if !def.known && !hints {
                    out.push(finding(String::new(), None));
                }
                return;
            }
            if let Some((s, _)) = n.split_once('!') {
                if eng.sheet_by_name(s).is_none() {
                    check_sheet(s, &mut out);
                    return;
                }
            }
            if !hints {
                out.push(finding(String::new(), None));
                return;
            }
            let names: Vec<String> = eng.names().map(|d| d.name.clone()).collect();
            let hint = did_you_mean(n, names.iter().map(String::as_str))
                .or_else(|| functions::lookup(&n.to_ascii_uppercase()).map(|_| format!("to call the function write {}(…)", n.to_ascii_uppercase())))
                .or_else(|| eng.table_by_name(n).map(|_| format!("to refer to the table write {n}[#All] or {n}[Column]")))
                .or_else(|| Some("a text must stand in double quotes; a name must be defined under \"names\"".into()));
            out.push(finding(format!("\"{n}\" is not a defined name"), hint));
        }
        Expr::Table(t) => {
            let idx = if t.table.is_empty() {
                match table {
                    Some(i) => i,
                    None => {
                        out.push(finding(
                            "a reference such as [@Column] works only inside a table".into(),
                            Some("name the table: Table[@Column]".into()),
                        ));
                        return;
                    }
                }
            } else {
                match eng.table_by_name(&t.table) {
                    Some(i) => i,
                    None if !hints => {
                        out.push(finding(String::new(), None));
                        return;
                    }
                    None => {
                        let names: Vec<&str> = eng.tables.iter().map(|x| x.name.as_str()).collect();
                        out.push(finding(
                            format!("there is no table named \"{}\"", t.table),
                            did_you_mean(&t.table, names.iter().copied()),
                        ));
                        return;
                    }
                }
            };
            let info = &eng.tables[idx as usize];
            if let Some((a, b)) = &t.columns {
                for c in [a, b] {
                    if eng.table_column(idx, c).is_none() {
                        if !hints {
                            out.push(finding(String::new(), None));
                            return;
                        }
                        out.push(finding(
                            format!("the table \"{}\" has no column \"{c}\"", info.name),
                            did_you_mean(c, info.columns.iter().map(String::as_str))
                                .or_else(|| Some(format!("its columns are: {}", info.columns.join(", ")))),
                        ));
                    }
                    if a == b {
                        break;
                    }
                }
            }
            for item in &t.items {
                match item {
                    TableItem::Totals if !info.totals => out.push(finding(
                        format!("the table \"{}\" has no totals row", info.name),
                        Some("switch it on with \"totals\": true".into()),
                    )),
                    TableItem::Headers if !info.header => {
                        out.push(finding(format!("the table \"{}\" has no header row", info.name), None));
                    }
                    TableItem::ThisRow => {
                        let inside = info.sheet == sheet && info.data().is_some_and(|d| d.r1 <= cell.row && cell.row <= d.r2);
                        if !inside {
                            out.push(finding(
                                format!("[@…] means the same row of the table \"{}\", but this cell is not in one of its rows", info.name),
                                Some("use the column without @, or a cell reference".into()),
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        Expr::Func(name) if functions::lookup(name).is_none() => out.push(finding(
            format!("{name} is not a function Excel knows"),
            None,
        )),
        Expr::Call(name, args) => {
            let Some(def) = functions::lookup(name) else {
                if let Some(def) = eng.name(name, sheet) {
                    if !def.known && !hints {
                        out.push(finding(String::new(), None));
                    }
                    return;
                }
                if !hints {
                    out.push(finding(String::new(), None));
                    return;
                }
                if is_bound(name) {
                    out.push(finding(
                        format!("{} has no value yet where it is called", name.to_lowercase()),
                        Some("a name in LET does not see itself; for a function that calls itself put the LAMBDA under \"names\"".into()),
                    ));
                    return;
                }
                let names = functions::names();
                out.push(finding(
                    format!("{name} is not a function Excel knows"),
                    did_you_mean(name, names.iter().copied())
                        .or_else(|| Some("function names are English, as in SUM, IF, VLOOKUP".into())),
                ));
                return;
            };
            let n = args.len();
            // `F()` is written with no argument, not with an empty one.
            if n < def.min as usize || n > def.max as usize {
                let takes = if def.min == def.max {
                    format!("{} argument{}", def.min, if def.min == 1 { "" } else { "s" })
                } else if def.max == functions::MANY {
                    format!("at least {} argument{}", def.min, if def.min == 1 { "" } else { "s" })
                } else {
                    format!("{} to {} arguments", def.min, def.max)
                };
                out.push(finding(format!("{name} takes {takes}, but {n} are given"), None));
            }
            match name.as_str() {
                "LET" if n % 2 == 0 => out.push(finding(
                    "LET takes pairs of a name and a value, and the result last".into(),
                    None,
                )),
                "LET" => {
                    for pair in args.chunks(2) {
                        if pair.len() == 2 && !matches!(pair[0], Expr::Name(_)) {
                            out.push(finding(
                                "in LET, each value needs a name in front of it that is not a cell reference".into(),
                                None,
                            ));
                        }
                    }
                }
                "LAMBDA" => {
                    for p in &args[..n.saturating_sub(1)] {
                        if !matches!(p, Expr::Name(_) | Expr::Optional(_)) {
                            out.push(finding(
                                "in LAMBDA, each argument but the last is a name that is not a cell reference".into(),
                                Some("write LAMBDA(x,x+1), and [x] for one that may be left out; a parameter has no point in its name".into()),
                            ));
                        } else if let (true, Expr::Name(p)) = (hints, p) {
                            if p.contains('.') {
                                out.push(finding(
                                    format!("\"{p}\" cannot be a parameter of LAMBDA: Excel takes no point in its name"),
                                    Some(format!("write {}", p.replace('.', "_"))),
                                ));
                            }
                        }
                    }
                }
                "IFS" if n % 2 != 0 => out.push(finding("IFS takes pairs of a condition and a value".into(), None)),
                _ => {}
            }
        }
        _ => {}
    });
    out
}
