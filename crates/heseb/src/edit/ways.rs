//! What a changed workbook still holds that reaches out of it. Where nothing
//! new may, the author is told of what was there before, and where it stands.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::Problem;
use crate::addr::{CellRef, quote_sheet};
use crate::book::{Book, FormulaKind, Holder, Outside, ReadLimits, calls_in_cell, calls_out};
use crate::formula::check::{first_way_out, name_key, ways_out};
use crate::formula::functions;
use crate::formula::parse::parse_stored;

/// The most places named; the others are counted.
const MOST_PLACES: usize = 20;

/// The names of the workbook that count on a sheet, or for the whole workbook.
struct Names<'n> {
    all: &'n HashSet<String>,
    sheet: Option<&'n str>,
}

impl Names<'_> {
    fn has(&self, name: &str) -> bool {
        self.all.contains(&name_key(name, None))
            || self.sheet.is_some() && self.all.contains(&name_key(name, self.sheet))
    }
}

/// What a formula of the file does to reach out of the workbook, or to run
/// something. A link to a page or to a place in the workbook is neither.
/// `in_name` says that it is the formula of a name.
fn way(formula: &str, names: &Names<'_>, in_name: bool) -> Option<String> {
    // Few formulas hold such a word at all, and only these are parsed.
    calls_out(formula)?;
    let has = |n: &str| names.has(n);
    let ways: Vec<String> = match parse_stored(formula) {
        // In a name, RUN and its like may well be the functions.
        Ok(e) if in_name => {
            let first = first_way_out(&e, formula, &has);
            first.map(str::to_owned).into_iter().collect()
        }
        Ok(e) => (ways_out(&e, formula, &has).into_iter())
            .map(str::to_owned)
            .collect(),
        Err(_) => {
            let mut seen = Outside::new();
            calls_in_cell(formula, &[], &mut seen);
            let own = |what: &str| !in_name && functions::runs(what).is_some() && has(what);
            seen.retain(|what, _| !own(what));
            // Where the link leads cannot be told.
            let link = seen.remove("HYPERLINK").is_some();
            if seen.is_empty() && link {
                vec!["HYPERLINK, in a formula Heseb cannot read,".into()]
            } else {
                seen.into_keys().collect()
            }
        }
    };
    (!ways.is_empty()).then(|| ways.join(" and "))
}

/// The places found so far.
#[derive(Default)]
struct Places {
    named: Vec<String>,
    count: usize,
}

impl Places {
    fn add(&mut self, what: &str, place: impl FnOnce() -> String) {
        self.count += 1;
        if self.named.len() < MOST_PLACES {
            self.named.push(format!("{what} in {}", place()));
        }
    }
}

fn short(name: &str) -> String {
    name.chars().take(60).collect()
}

/// The warnings about what is in the file. What was found before a part that
/// cannot be read is said all the same.
pub(super) fn kept(xlsx: &[u8], bounds: &ReadLimits) -> Vec<Problem> {
    let mut places = Places::default();
    let mut along: BTreeMap<String, usize> = BTreeMap::new();
    let done = look(xlsx, bounds, &mut places, &mut along);
    let mut out = Vec::new();
    let mut say = |message: String, hint: Option<&str>| {
        out.push(Problem {
            path: String::new(),
            message,
            hint: hint.map(str::to_owned),
        });
    };
    if places.count > 0 {
        let more = match places.count - places.named.len() {
            0 => String::new(),
            n => format!(", and {n} more"),
        };
        say(
            format!(
                "the workbook already held {} formula(s) that reach out of it, and they were kept: {}{more}",
                places.count,
                places.named.join(", ")
            ),
            Some(
                "only new ones are refused; to take one out of a cell, give the cell null or other content",
            ),
        );
    }
    if !along.is_empty() {
        let all: Vec<String> = along.iter().map(|(w, n)| format!("{w} ({n})")).collect();
        say(
            format!(
                "the workbook already held what may reach out of it or run, and it was kept: {}",
                all.join(", ")
            ),
            Some("make sure that it comes from somebody you trust"),
        );
    }
    if let Err(e) = done {
        let why: String = e.chars().take(200).collect();
        say(
            format!(
                "Heseb cannot tell whether the workbook already held more that reaches out of it: {why}"
            ),
            None,
        );
    }
    out
}

fn look(
    xlsx: &[u8],
    bounds: &ReadLimits,
    places: &mut Places,
    along: &mut BTreeMap<String, usize>,
) -> Result<(), String> {
    let mut book = Book::open(xlsx, bounds)?;
    let sheets: Vec<String> = book.sheets.iter().map(|s| s.name.clone()).collect();
    let tables: Vec<(usize, String)> = (book.tables.iter())
        .map(|t| (t.sheet, short(&t.name)))
        .collect();
    let scopes: Vec<Option<usize>> = book.names.iter().map(|n| n.scope).collect();
    let all: HashSet<String> = (book.names.iter())
        .map(|n| name_key(&n.name, n.scope.map(|s| sheets[s].as_str())))
        .collect();
    let on = |sheet: Option<usize>| Names {
        all: &all,
        sheet: sheet.map(|s| sheets[s].as_str()),
    };
    for si in 0..book.sheets.len() {
        if !book.sheets[si].cells {
            continue;
        }
        let names = on(Some(si));
        let sheet = book.sheet(si)?;
        // Of formulas that are shared only the first cell has the text.
        let mut shared: HashMap<u32, String> = HashMap::new();
        for f in sheet.cells.iter().filter_map(|c| c.formula.as_ref()) {
            if let FormulaKind::SharedMaster { group, .. } = &f.kind
                && let Some(what) = way(&f.text, &names, false)
            {
                shared.insert(*group, what);
            }
        }
        for c in &sheet.cells {
            let Some(f) = &c.formula else { continue };
            let what = match &f.kind {
                FormulaKind::SharedUse { group } => shared.get(group).cloned(),
                _ => way(&f.text, &names, false),
            };
            if let Some(what) = what {
                places.add(&what, || {
                    let sheet = quote_sheet(&short(&sheets[si]));
                    format!("{sheet}!{}", CellRef::new(c.row, c.col))
                });
            }
        }
    }
    let mut scopes = scopes.into_iter();
    book.each_holder(&mut |h| match h {
        Holder::File(what) => *along.entry(what.to_owned()).or_default() += 1,
        Holder::Name(name, formula) => {
            // They come in their order.
            let scope = scopes.next().flatten();
            if let Some(what) = way(formula, &on(scope), true) {
                places.add(&what, || format!("the name \"{}\"", short(name)));
            }
        }
        Holder::Rule(si, formula) => {
            if let Some(what) = way(formula, &on(Some(si)), false) {
                places.add(&what, || {
                    format!("a rule on the sheet \"{}\"", short(&sheets[si]))
                });
            }
        }
        Holder::Table(ti, formula) => {
            let (si, name) = &tables[ti];
            if let Some(what) = way(formula, &on(Some(*si)), false) {
                places.add(&what, || format!("the table \"{name}\""));
            }
        }
    })
}
