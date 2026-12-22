//! Checks a formula without calculating it: known functions, the right
//! number of arguments, and references that exist.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::ast::{BinOp, ErrKind, Expr, SheetRef, TableItem, UnOp};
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

/// Whether what follows the # of an address is a place in the workbook.
/// "[file]S!A1" is one in another.
pub fn is_inside(place: &str) -> bool {
    // Between quotes a | belongs to the name of a sheet.
    let program = place.split('\'').step_by(2).any(|s| s.contains('|'));
    // Table1[Net]: what stands between the brackets is the name of a column,
    // and may hold any sign.
    if let Some(at) = place.find('[').filter(|at| *at > 0) {
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
        if place[..at].chars().all(plain)
            && crate::book::end_of_brackets(&place[at..]) == Some(place.len() - at)
        {
            return true;
        }
    }
    if program || place.contains(['\\', '/']) {
        return false;
    }
    match place.split_once('!') {
        Some((sheet, _)) => !place.contains('[') && !sheet.contains(':'),
        None if place.contains('[') => false,
        // A colon is that of a range, or it stands behind a program.
        None => (place.split(',')).all(|one| {
            one.split_once(':')
                .is_none_or(|(a, b)| end_of_range(a).is_some_and(|a| end_of_range(b) == Some(a)))
        }),
    }
}

/// Whether one end of a range has a column, and whether it has a row.
fn end_of_range(end: &str) -> Option<(bool, bool)> {
    let end = end.trim();
    let end = end.strip_prefix('$').unwrap_or(end);
    let digits = end.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let column = end.len() - digits.len();
    let digits = digits.strip_prefix('$').unwrap_or(digits);
    let sound = column <= 3
        && digits.len() <= 7
        && digits.bytes().all(|b| b.is_ascii_digit())
        && column + digits.len() > 0;
    sound.then_some((column > 0, !digits.is_empty()))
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
    // Where more is joined on, the sheet must stand there already.
    if let Some(place) = s.strip_prefix('#') {
        return is_inside(place) && (!joined || place.contains('!'));
    }
    let s = s.to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|w| s.starts_with(w))
}

/// A text that stands in a formula as it is, also in several pieces.
fn literal(e: &Expr) -> Option<String> {
    let mut pieces: Vec<&str> = Vec::new();
    let mut open = vec![e];
    while let Some(e) = open.pop() {
        match e.unparen() {
            Expr::Str(s) => pieces.push(s),
            Expr::Binary(BinOp::Concat, a, b) => open.extend([&**a, &**b]),
            _ => return None,
        }
    }
    // The last piece came first.
    pieces.reverse();
    Some(pieces.concat())
}

/// What Google Sheets leaves in place of one of its own functions: the
/// formula as a text. Excel does nothing with it, Google Sheets runs it again.
const LEFT_BY_SHEETS: &str = "__XLUDF.DUMMYFUNCTION";

/// What that text reaches. It has fewer quotes than the formula around it, so
/// that only a few can stand one inside of another.
fn left_by_sheets(args: &[Expr]) -> Option<&'static str> {
    let text = literal(args.first()?)?;
    match super::parse::parse_stored(&text) {
        Ok(e) => first_way_out(&e, &text, &|_| false),
        Err(_) => crate::book::calls_out(&text),
    }
}

/// The places in the workbook that links in a formula lead to: what follows
/// the # of their address, as far as it is there.
pub fn places(expr: &Expr) -> Vec<&str> {
    let mut out = Vec::new();
    expr.walk(|e| {
        let Expr::Call(name, args) = e else { return };
        let Some(mut first) = args.first().filter(|_| name == "HYPERLINK") else {
            return;
        };
        while let Expr::Binary(BinOp::Concat, a, _) = first.unparen() {
            first = a;
        }
        if let Expr::Str(s) = first.unparen() {
            out.extend(s.strip_prefix('#'));
        }
    });
    out
}

/// What a part of a formula does that reaches out of the workbook. A name of
/// the workbook may be called like a function that runs something.
fn way_out(e: &Expr, is_name: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    match e {
        Expr::Func(name) if name == "HYPERLINK" => Some("HYPERLINK"),
        Expr::Func(name) => functions::reaches_out(name).or_else(|| functions::runs(name)),
        Expr::Call(name, args) if name == "HYPERLINK" => args
            .first()
            .is_some_and(|a| !leads_to_the_web(a))
            .then_some("HYPERLINK"),
        Expr::Call(name, args) if name == LEFT_BY_SHEETS => left_by_sheets(args),
        Expr::Call(name, _) => functions::reaches_out(name)
            .or_else(|| functions::runs(name).filter(|_| !is_name(name))),
        _ => None,
    }
}

/// A name of a workbook, for finding out what it uses.
pub struct NameIn<'a> {
    /// The name.
    pub name: &'a str,
    /// The sheet it belongs to.
    pub sheet: Option<&'a str>,
    /// Its formula, if Heseb can read it.
    pub expr: Option<&'a Expr>,
    /// Its formula as stored.
    pub text: &'a str,
}

/// The name that a part of a formula calls, in capitals. The reader takes a
/// call of a parameter for one of its value.
fn called(e: &Expr) -> Option<String> {
    match e {
        Expr::Call(name, _) => Some(name.to_ascii_uppercase()),
        Expr::Apply(f, _) => match &**f {
            Expr::Name(name) => Some(name.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}

/// What a call reaches that looks like one of a parameter and is none, or a
/// function whose name the reader took for a name: `WEBSERVICE (A1)`, or
/// `MAP(A1:A2,WEBSERVICE)` as a file has it.
fn run_by(e: &Expr, bound: bool) -> Option<&'static str> {
    match e {
        Expr::Apply(..) if !bound => functions::runs(&called(e)?),
        Expr::Name(_) if !bound => {
            let name = named(e)?;
            if name == "HYPERLINK" {
                return Some("HYPERLINK");
            }
            functions::reaches_out(&name).or_else(|| functions::runs(&name))
        }
        _ => None,
    }
}

/// The name a part of a formula calls or stands for, in capitals and without
/// the mark of a newer function.
fn named(e: &Expr) -> Option<String> {
    match e {
        Expr::Name(n) => {
            Some(super::parse::strip_prefixes(&n.to_ascii_lowercase()).to_ascii_uppercase())
        }
        _ => called(e),
    }
}

/// Whether a formula calls what Heseb does not know: no function of Excel, no
/// name of the workbook that holds one, as `is_function` tells, and nothing
/// of its own. `text` is the formula as stored.
pub fn calls_unknown(expr: &Expr, text: &str, is_function: &dyn Fn(&str) -> bool) -> bool {
    let mut unknown = marked_words(text).any(|(w, _)| !is_known(&w));
    walk_given(expr, |e, given| {
        let known = |name: &str| {
            functions::lookup(name).is_some()
                || functions::runs(name).is_some()
                || functions::is_harmless(&unmarked_name(name))
                || is_function(name)
        };
        if let Expr::Call(name, args) = e
            && name == LEFT_BY_SHEETS
        {
            // It need not be a formula Excel can read, so only what it calls
            // is looked at.
            unknown |= args.first().and_then(literal).is_none_or(|text| {
                // What LET and LAMBDA give a name to stands there without a
                // parenthesis as well.
                let own: HashSet<String> = words_outside(&text)
                    .filter(|(_, called)| !called)
                    .map(|(w, _)| w.to_ascii_uppercase())
                    .collect();
                words_outside(&text).any(|(w, called)| {
                    let w = w.to_ascii_uppercase();
                    called
                        && !own.contains(&w)
                        && !is_known(&unmarked_name(&w))
                        && !functions::is_of_sheets(&w)
                        && !is_function(&w)
                })
            });
        } else if let Expr::Func(name) = e {
            unknown |= !known(name);
        } else if let Some(name) = called(e) {
            unknown |= given != Some(true) && !known(&name);
        }
    });
    unknown
}

/// The words of a formula outside of texts and names in quotes, and whether a
/// parenthesis stands behind them.
fn words_outside(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '\\' | '?');
    let mut rest = text;
    let mut brackets = true;
    std::iter::from_fn(move || {
        loop {
            let c = rest.chars().next()?;
            if in_name(c) {
                let end = rest.find(|c| !in_name(c)).unwrap_or(rest.len());
                let word = &rest[..end];
                rest = &rest[end..];
                return Some((word, rest.trim_start().starts_with('(')));
            }
            // The name of a column may hold any sign. Where a [ has no end,
            // none behind it is looked for either.
            if c == '[' && brackets {
                let end = crate::book::end_of_brackets(rest);
                brackets = end.is_some();
                if let Some(end) = end {
                    rest = &rest[end..];
                    continue;
                }
            }
            rest = &rest[c.len_utf8()..];
            if matches!(c, '"' | '\'') {
                rest = rest.split_once(c).map_or("", |(_, r)| r);
            }
        }
    })
}

/// A name in capitals without the marks of a newer function.
fn unmarked_name(name: &str) -> String {
    super::parse::strip_prefixes(name).to_ascii_uppercase()
}

/// The words of a stored formula that carry the mark of a function, without
/// it and in capitals. No name of the workbook has such a mark.
fn marked_words(text: &str) -> impl Iterator<Item = (String, bool)> {
    words_outside(text).filter_map(|(w, called)| {
        let mark = w.get(..6)?.to_ascii_lowercase();
        let bare = match &*mark {
            "_xlfn." | "_xlws." => w,
            "_xleta" => w.get(7..)?,
            _ => return None,
        };
        Some((unmarked_name(bare), called))
    })
}

/// Whether Heseb knows what a function does.
fn is_known(name: &str) -> bool {
    functions::lookup(name).is_some()
        || functions::runs(name).is_some()
        || functions::reaches_out(name).is_some()
        || functions::is_harmless(name)
        || matches!(name, "SINGLE" | "ANCHORARRAY")
        || name.starts_with("_TRO_")
}

/// What the words with such a mark reach, whatever the workbook calls so.
fn marked_ways(text: &str) -> impl Iterator<Item = &'static str> {
    marked_words(text).filter_map(|(w, called)| {
        let link = || (w == "HYPERLINK" && !called).then_some("HYPERLINK");
        (functions::reaches_out(&w).or_else(|| functions::runs(&w))).or_else(link)
    })
}

/// Whether a formula calls what it is handed, and names something like a
/// function that reaches out: not every program takes that for the name.
pub fn hands_over(expr: &Expr) -> bool {
    let mut handed: HashSet<*const Expr> = HashSet::new();
    let mut calls = false;
    let mut found = false;
    // What stands around a name comes before it.
    walk_given(expr, |e, given| {
        let args = match e {
            Expr::Apply(_, args) => {
                calls = true;
                args
            }
            Expr::Call(n, args) if n == "LET" => args,
            Expr::Call(n, args) => match n.as_str() {
                "MAP" | "BYROW" | "BYCOL" | "SCAN" | "REDUCE" | "MAKEARRAY" => {
                    calls = true;
                    args
                }
                _ => return,
            },
            Expr::Name(n) if given.is_none() && handed.contains(&std::ptr::from_ref(e)) => {
                let n = n.to_ascii_uppercase();
                found |= n == "HYPERLINK"
                    || functions::reaches_out(&n).is_some()
                    || functions::runs(&n).is_some();
                return;
            }
            _ => return,
        };
        handed.extend(args.iter().map(|a| std::ptr::from_ref(a.unparen())));
    });
    calls && found
}

/// Whether the value of a formula may be a function: `Some(names)` if that
/// depends on what these names hold, and `None` if it is one anyway.
pub fn gives_function(expr: &Expr) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    let mut own: HashSet<String> = HashSet::new();
    expr.walk(|e| own.extend(bound_names(e).map(str::to_lowercase)));
    let mut open = vec![expr];
    while let Some(e) = open.pop() {
        match e.unparen() {
            Expr::Func(_) => return None,
            Expr::Name(n) if own.contains(&n.to_lowercase()) => return None,
            Expr::Name(n) if functions::lookup(&n.to_ascii_uppercase()).is_some() => return None,
            Expr::Name(n) => names.push(n.as_str()),
            Expr::Call(name, args) => match name.as_str() {
                "LAMBDA" => return None,
                "LET" => open.extend(args.last()),
                "IF" | "IFS" | "CHOOSE" | "SWITCH" | "IFERROR" | "IFNA" | "INDEX" | "XLOOKUP"
                | "REDUCE" | "VSTACK" | "HSTACK" | "TAKE" | "DROP" => open.extend(args),
                // What a name of the workbook gives may be one again.
                name if functions::lookup(name).is_none() => names.push(name),
                _ => {}
            },
            // What a function gives may be one again.
            Expr::Apply(f, _) => match f.unparen() {
                Expr::Call(name, args) if name == "LAMBDA" => open.extend(args.last()),
                f => open.push(f),
            },
            _ => {}
        }
    }
    Some(names)
}

/// Which names of a workbook use which others.
pub struct NameGraph {
    /// The names, in lower case and with their sheet.
    at: HashMap<String, usize>,
    /// Those of the same name on any sheet, by that name.
    alike: HashMap<String, usize>,
    group: Vec<usize>,
    /// The names that use a name, and those that use any of a group.
    used_by: Vec<Vec<usize>>,
    group_used_by: Vec<Vec<usize>>,
}

/// How the names of a workbook are kept: in lower case, with the sheet in
/// front if they belong to one.
pub fn name_key(name: &str, sheet: Option<&str>) -> String {
    match sheet {
        Some(s) => format!("{}!{}", s.to_lowercase(), name.to_lowercase()),
        None => name.to_lowercase(),
    }
}

/// The words of a formula that may be names.
fn words(text: &str) -> impl Iterator<Item = &str> {
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '\\' | '?');
    text.split(move |c| !in_name(c)).filter(|w| !w.is_empty())
}

/// The words of a stored formula, in lower case, that do not carry the mark
/// of a parameter. Where the name of a parameter is among them, it may stand
/// for the one of the workbook.
fn unmarked(text: &str) -> HashSet<String> {
    let lower = text.to_lowercase();
    if !lower.contains("_xlpm.") && !lower.contains("let(") && !lower.contains("lambda(") {
        return HashSet::new();
    }
    words(&lower)
        .filter(|w| !w.starts_with("_xlpm."))
        .map(|w| super::parse::strip_prefixes(w).to_owned())
        .collect()
}

fn bare(name: &str) -> &str {
    name.rsplit_once('!').map_or(name, |(_, n)| n)
}

impl NameGraph {
    /// Reads what the names use. Of a formula Heseb cannot read, every word
    /// counts as a name.
    pub fn new(names: &[NameIn]) -> Self {
        let mut out = Self {
            at: HashMap::new(),
            alike: HashMap::new(),
            group: Vec::new(),
            used_by: vec![Vec::new(); names.len()],
            group_used_by: Vec::new(),
        };
        for (i, n) in names.iter().enumerate() {
            out.at.insert(name_key(n.name, n.sheet), i);
            let next = out.group_used_by.len();
            let g = *out.alike.entry(n.name.to_lowercase()).or_insert(next);
            if g == next {
                out.group_used_by.push(Vec::new());
            }
            out.group.push(g);
        }
        for (i, n) in names.iter().enumerate() {
            if let Some(e) = n.expr {
                // A parameter is marked in a file. Where its name stands
                // without the mark too, it counts as the one of the workbook.
                let mut own: HashSet<String> = HashSet::new();
                e.walk(|e| own.extend(bound_names(e).map(str::to_lowercase)));
                if !own.is_empty() {
                    for w in unmarked(n.text) {
                        own.remove(&w);
                    }
                }
                e.walk(|e| {
                    if let Expr::Name(used) | Expr::Call(used, _) = e {
                        if own.is_empty() || !own.contains(&used.to_lowercase()) {
                            out.uses(i, used, n.sheet);
                        }
                    }
                });
            } else if n.text.len() <= 4 * super::parse::MAX_FORMULA_LEN {
                for used in words(n.text) {
                    out.uses(i, used, None);
                }
            }
        }
        out
    }

    fn uses(&mut self, user: usize, name: &str, sheet: Option<&str>) {
        let exact = match (name.contains('!'), sheet) {
            (true, _) => self.at.get(&name.to_lowercase()),
            (false, Some(_)) => self.at.get(&name_key(name, sheet)),
            // It depends on the sheet where the name is used.
            (false, None) => {
                if let Some(g) = self.alike.get(&name.to_lowercase()) {
                    self.group_used_by[*g].push(user);
                }
                return;
            }
        };
        if let Some(i) = exact.or_else(|| self.at.get(&bare(name).to_lowercase())) {
            self.used_by[*i].push(user);
        }
    }

    /// Whether a name that belongs to `sheet`, or to the whole workbook, sees
    /// one like this.
    pub fn knows(&self, name: &str, sheet: Option<&str>) -> bool {
        let own = if name.contains('!') {
            name.to_lowercase()
        } else {
            name_key(name, sheet)
        };
        self.at.contains_key(&own) || self.at.contains_key(&bare(name).to_lowercase())
    }

    /// What holds for some names and for all that use them.
    pub fn spread<T: Copy>(&self, start: Vec<(usize, T)>) -> Vec<Option<T>> {
        let mut out = vec![None; self.used_by.len()];
        let mut groups = vec![false; self.group_used_by.len()];
        let mut open = start;
        while let Some((i, what)) = open.pop() {
            if out[i].is_some() {
                continue;
            }
            out[i] = Some(what);
            open.extend(self.used_by[i].iter().map(|u| (*u, what)));
            let g = self.group[i];
            if !std::mem::replace(&mut groups[g], true) {
                open.extend(self.group_used_by[g].iter().map(|u| (*u, what)));
            }
        }
        out
    }
}

/// The first that the formula of a name does itself to reach out of the
/// workbook. In a name, unlike in a cell, `RUN` and its like may well be the
/// functions of that name; only a name that is not called is one that
/// `is_name` knows.
pub fn first_way_out(
    expr: &Expr,
    text: &str,
    is_name: &dyn Fn(&str) -> bool,
) -> Option<&'static str> {
    let mut first = marked_ways(text).next();
    walk_bound(expr, &unmarked(text), |e, bound| {
        let own = || matches!(e, Expr::Name(n) if is_name(n));
        let way = || way_out(e, &|_| false).or_else(|| run_by(e, bound).filter(|_| !own()));
        first = first.or_else(way);
    });
    first
}

/// All that a formula in a cell or a rule of a file does itself to reach out
/// of the workbook or to run something. `is_name` knows the names of the
/// workbook.
pub fn ways_out(expr: &Expr, text: &str, is_name: &dyn Fn(&str) -> bool) -> BTreeSet<&'static str> {
    let mut all: BTreeSet<&'static str> = marked_ways(text).collect();
    walk_bound(expr, &unmarked(text), |e, bound| {
        let own = || named(e).is_some_and(|n| is_name(&n));
        all.extend(way_out(e, is_name).or_else(|| run_by(e, bound).filter(|_| !own())));
    });
    all
}

/// Calls `f` with every part of a formula, and whether it is a name to which
/// LET or LAMBDA gives a meaning at that place. Names in `open` never count as
/// such. No recursion.
fn walk_bound<'a>(expr: &'a Expr, open: &HashSet<String>, mut f: impl FnMut(&'a Expr, bool)) {
    walk_given(expr, |e, given| {
        let marked = || match e {
            Expr::Name(n) | Expr::Call(n, _) => !open.contains(&n.to_lowercase()),
            Expr::Apply(g, _) => match &**g {
                Expr::Name(n) => !open.contains(&n.to_lowercase()),
                _ => true,
            },
            _ => true,
        };
        f(e, given.is_some() && marked());
    });
}

/// The same, with whether what the name stands for may be a function.
fn walk_given<'a>(expr: &'a Expr, mut f: impl FnMut(&'a Expr, Option<bool>)) {
    struct Scope {
        name: String,
        function: bool,
        outer: Option<Rc<Scope>>,
    }
    let bind = |e: &Expr, value: Option<&Expr>, outer: &Option<Rc<Scope>>| match e {
        Expr::Name(n) | Expr::Optional(n) => Some(Rc::new(Scope {
            name: n.to_lowercase(),
            function: value.is_none_or(|v| {
                !matches!(
                    v.unparen(),
                    Expr::Num(_)
                        | Expr::Str(_)
                        | Expr::Bool(_)
                        | Expr::Error(_)
                        | Expr::Array(_)
                        | Expr::Ref(_)
                        | Expr::Table(_)
                        | Expr::Binary(..)
                        | Expr::Missing
                )
            }),
            outer: outer.clone(),
        })),
        _ => outer.clone(),
    };
    // Anything else in the place of a parameter is looked at like the rest.
    let is_parameter = |e: &Expr| matches!(e, Expr::Name(_) | Expr::Optional(_));
    let mut stack: Vec<(&Expr, Option<Rc<Scope>>)> = vec![(expr, None)];
    while let Some((e, scope)) = stack.pop() {
        let mut given = None;
        let name = match e {
            Expr::Name(n) | Expr::Call(n, _) => Some(n),
            Expr::Apply(f, _) => match &**f {
                Expr::Name(n) => Some(n),
                _ => None,
            },
            _ => None,
        };
        if let (Some(n), Some(_)) = (name, &scope) {
            let n = n.to_lowercase();
            let mut at = scope.as_deref();
            while let Some(s) = at.filter(|_| given.is_none()) {
                given = (s.name == n).then_some(s.function);
                at = s.outer.as_deref();
            }
        }
        f(e, given);
        match e {
            Expr::Unary(_, a) | Expr::Paren(a) => stack.push((a, scope)),
            Expr::Binary(_, a, b) => {
                stack.push((b, scope.clone()));
                stack.push((a, scope));
            }
            Expr::Call(name, args) if name.eq_ignore_ascii_case("LET") && !args.is_empty() => {
                // A name counts behind its own value.
                let mut scope = scope;
                for pair in args[..args.len() - 1].chunks(2) {
                    if let Some(value) = pair.get(1) {
                        stack.push((value, scope.clone()));
                    }
                    if pair.len() == 1 || !is_parameter(&pair[0]) {
                        stack.push((&pair[0], scope.clone()));
                    }
                    scope = bind(&pair[0], pair.get(1), &scope);
                }
                stack.push((&args[args.len() - 1], scope));
            }
            Expr::Call(name, args) if name.eq_ignore_ascii_case("LAMBDA") && !args.is_empty() => {
                let (params, body) = args.split_at(args.len() - 1);
                let odd = params.iter().filter(|p| !is_parameter(p));
                stack.extend(odd.map(|p| (p, scope.clone())));
                let inner = params.iter().fold(scope, |s, p| bind(p, None, &s));
                stack.push((&body[0], inner));
            }
            Expr::Call(_, args) => stack.extend(args.iter().map(|a| (a, scope.clone()))),
            Expr::Apply(a, args) => {
                stack.extend(args.iter().map(|a| (a, scope.clone())));
                stack.push((a, scope));
            }
            Expr::Array(rows) => stack.extend(rows.iter().flatten().map(|a| (a, None))),
            _ => {}
        }
    }
}

/// Notes what in a new formula reaches out of the workbook, also through the
/// names of the workbook. Where that is not wanted, it is a finding.
pub fn note_outside(expr: &Expr, eng: &Engine, sheet: u32) -> Vec<Finding> {
    note_open(expr, &HashSet::new(), eng, sheet)
}

fn note_open(expr: &Expr, open: &HashSet<String>, eng: &Engine, sheet: u32) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    walk_bound(expr, open, |e, bound| {
        if let Some(what) = way_out(e, &|n| eng.name(n, sheet).is_some()) {
            outside(what, None, eng, &mut out);
            return;
        }
        let own = || named(e).is_some_and(|n| eng.name(&n, sheet).is_some());
        if let Some(what) = run_by(e, bound).filter(|_| !own()) {
            outside(what, None, eng, &mut out);
            return;
        }
        if bound {
            return;
        }
        let (Expr::Name(n) | Expr::Call(n, _)) = e else {
            return;
        };
        if matches!(e, Expr::Call(..)) && functions::lookup(n).is_some() {
            return;
        }
        if let Some(what) = eng.reaches_by(n, sheet) {
            outside(what, Some(n), eng, &mut out);
        } else if eng.closed && eng.is_unclear(n, sheet) {
            out.push(finding(
                format!(
                    "Heseb cannot tell whether the name \"{n}\" reaches out of the workbook, which is switched off here"
                ),
                None,
            ));
        }
    });
    let mut seen = HashSet::new();
    out.retain(|f| seen.insert(f.message.clone()));
    out
}

/// The same for a copy of a formula of the file, which is not checked any
/// further: where nothing may reach out, it may not call what Heseb does not
/// know either. `text` is the formula as it stays in the file, if it is not
/// written anew.
pub fn note_copy(expr: &Expr, text: Option<&str>, eng: &Engine, sheet: u32) -> Vec<Finding> {
    let open = text.map(unmarked).unwrap_or_default();
    let mut out = note_open(expr, &open, eng, sheet);
    if !eng.closed {
        return out;
    }
    walk_bound(expr, &open, |e, bound| {
        let Some(name) = called(e) else { return };
        let known = bound
            || functions::lookup(&name).is_some()
            || functions::runs(&name).is_some()
            || eng.name(&name, sheet).is_some();
        if !known && out.len() < 10 {
            out.push(finding(
                format!(
                    "Heseb does not know {name}, so it cannot tell whether that reaches out of the workbook, which is switched off here"
                ),
                None,
            ));
        }
    });
    out
}

/// The same for a formula Heseb cannot read.
pub fn note_text(formula: &str, eng: &Engine) -> Vec<Finding> {
    let mut out = Vec::new();
    if let Some(what) = crate::book::calls_out(formula) {
        outside(what, None, eng, &mut out);
    } else if eng.closed {
        out.push(finding(
            "Heseb cannot read it, so it cannot tell whether it reaches out of the workbook, which is switched off here".into(),
            None,
        ));
    }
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
        bound.extend(bound_names(e).map(str::to_lowercase));
    });
    let is_bound = |n: &str| !bound.is_empty() && bound.contains(&n.to_lowercase());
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
        // In a stored formula it is the error it says.
        Expr::Error(ErrKind::Ref) if hints => out.push(finding(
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
        Expr::Binary(op @ (BinOp::Range | BinOp::Union | BinOp::Intersect), a, b) if !(is_reference(a) && is_reference(b)) => {
            let what = match op {
                BinOp::Range => "\":\" stands between two cells, as in A1:B9",
                BinOp::Union => "a comma in parentheses joins ranges, as in (A1:A3,C1:C3)",
                _ => "a space stands between two ranges, for the cells both share",
            };
            out.push(finding(format!("{what}, not between values"), None));
        }
        Expr::Unary(UnOp::Spill, a) if !is_reference(a) => out.push(finding(
            "# stands only after a cell, for the whole result that fills cells from there".into(),
            None,
        )),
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
                "AVERAGEIFS" | "MAXIFS" | "MINIFS" | "SUMIFS" if n >= 3 && n % 2 == 0 => {
                    out.push(finding(format!("{name} takes a range, then pairs of a range and a condition"), None));
                }
                "SORTBY" if n >= 4 && n % 2 == 0 => out.push(finding(
                    "SORTBY takes an order, 1 or -1, after each array to sort by when there are several".into(),
                    None,
                )),
                "GETPIVOTDATA" if n >= 5 && n % 2 != 0 => {
                    out.push(finding("GETPIVOTDATA takes pairs of a field and one of its items after the cell of the pivot table".into(), None));
                }
                "COUNTIFS" if n % 2 != 0 => {
                    out.push(finding("COUNTIFS takes pairs of a range and a condition".into(), None));
                }
                _ => {}
            }
            for (i, arg) in args.iter().enumerate() {
                if functions::wants_reference(name, i) && !is_reference(arg) {
                    out.push(finding(
                        format!("{name} takes only cells as argument {}, not a value or the result of a calculation", i + 1),
                        value_instead(name),
                    ));
                }
            }
        }
        _ => {}
    });
    out
}

/// Whether Excel takes this where only a reference may stand.
fn is_reference(e: &Expr) -> bool {
    match e.unparen() {
        Expr::Ref(_)
        | Expr::Name(_)
        | Expr::Table(_)
        | Expr::Apply(..)
        | Expr::Error(ErrKind::Ref) => true,
        Expr::Unary(op, _) => matches!(op, UnOp::Implicit | UnOp::Spill),
        Expr::Binary(op, ..) => matches!(op, BinOp::Range | BinOp::Union | BinOp::Intersect),
        Expr::Call(name, _) => match functions::lookup(name) {
            Some(_) => functions::may_give_reference(name),
            // A function under a name, or one that is reported by itself.
            None => true,
        },
        _ => false,
    }
}

/// What to write when the values are calculated.
fn value_instead(name: &str) -> Option<String> {
    let instead = match name {
        "COUNTIF" | "COUNTIFS" => "to count among calculated values write SUMPRODUCT(--(values=x))",
        "SUMIF" | "SUMIFS" => "to add calculated values write SUMPRODUCT((keys=x)*values)",
        "AVERAGEIF" | "AVERAGEIFS" => "for calculated values write AVERAGE(FILTER(values,keys=x))",
        "MAXIFS" => "for calculated values write MAX(FILTER(values,keys=x))",
        "MINIFS" => "for calculated values write MIN(FILTER(values,keys=x))",
        "SUBTOTAL" => "for calculated values use AGGREGATE or the function itself, such as SUM",
        _ => return None,
    };
    Some(instead.into())
}
