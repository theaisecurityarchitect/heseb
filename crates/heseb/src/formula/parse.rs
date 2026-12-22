//! Reads a formula as Excel writes it in English: `SUM(B2:B9)*Rate`.
//!
//! Arguments are separated by commas and numbers use a point, whatever the
//! language of the workbook. That is also how formulas are stored in a file.

use super::ast::{Area, AreaKind, BinOp, ErrKind, Expr, Ref, SheetRef, TableItem, TableRef, UnOp};
use crate::addr::{MAX_ROWS, Range, parse_cell_prefix, parse_col, parse_row};

/// The longest formula Excel accepts, in characters.
pub const MAX_FORMULA_LEN: usize = 8192;
/// How deep functions and parentheses may be nested.
pub const MAX_NESTING: usize = 64;
/// The most arguments a function takes.
pub const MAX_ARGS: usize = 255;
/// The most values in one constant array.
pub const MAX_ARRAY_CONST: usize = 4096;

/// Why a formula could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The character at which reading stopped, counted from zero.
    pub pos: usize,
    /// What is wrong.
    pub message: String,
    /// How to put it right, if that can be told.
    pub hint: Option<String>,
}

impl ParseError {
    fn new(pos: usize, message: impl Into<String>) -> Self {
        Self {
            pos,
            message: message.into(),
            hint: None,
        }
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Err(ErrKind),
    Ident(String),
    Quoted(String),
    Bracket(String),
    Op(BinOp),
    LParen,
    RParen,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Colon,
    Bang,
    At,
    Hash,
    Percent,
    Space,
    End,
}

struct Lexed {
    tok: Tok,
    pos: usize,
    /// For a colon the function it stands for, if it has a dot before it,
    /// behind it or both: `A1:.A99` ends where the content does.
    trim: Option<&'static str>,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '_' | '\\' | '$')
}

fn is_ident_part(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?' | '$')
}

fn lex(src: &str) -> Result<Vec<Lexed>, ParseError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let pos = i;
        let mut trim = None;
        let tok = match c {
            ' ' | '\t' | '\n' | '\r' | '\u{a0}' => {
                while i < chars.len() && matches!(chars[i], ' ' | '\t' | '\n' | '\r' | '\u{a0}') {
                    i += 1;
                }
                out.push(Lexed {
                    tok: Tok::Space,
                    pos,
                    trim: None,
                });
                continue;
            }
            '0'..='9' | '.' if c != '.' || chars.get(i + 1).is_some_and(char::is_ascii_digit) => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i < chars.len() && chars[i] == '.' && chars.get(i + 1) != Some(&':') {
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < chars.len() && matches!(chars[i], 'e' | 'E') {
                    let mut j = i + 1;
                    if j < chars.len() && matches!(chars[j], '+' | '-') {
                        j += 1;
                    }
                    if j < chars.len() && chars[j].is_ascii_digit() {
                        while j < chars.len() && chars[j].is_ascii_digit() {
                            j += 1;
                        }
                        i = j;
                    }
                }
                let text: String = chars[start..i].iter().collect();
                let n: f64 = crate::formula::value::fifteen(&text)
                    .parse()
                    .map_err(|_| ParseError::new(pos, format!("\"{text}\" is not a number")))?;
                if !n.is_finite() {
                    return Err(ParseError::new(
                        pos,
                        format!("the number {text} is too large"),
                    ));
                }
                out.push(Lexed {
                    tok: Tok::Num(n),
                    pos,
                    trim: None,
                });
                continue;
            }
            '"' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        None => {
                            return Err(ParseError::new(pos, "a text is not closed")
                                .hint("close it with \"; write \"\" for a quote inside a text"));
                        }
                        Some('"') if chars.get(i + 1) == Some(&'"') => {
                            s.push('"');
                            i += 2;
                        }
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some(ch) => {
                            s.push(*ch);
                            i += 1;
                        }
                    }
                }
                Tok::Str(s)
            }
            '\'' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        None => {
                            return Err(ParseError::new(
                                pos,
                                "a sheet name in quotes is not closed",
                            ));
                        }
                        Some('\'') if chars.get(i + 1) == Some(&'\'') => {
                            s.push('\'');
                            i += 2;
                        }
                        Some('\'') => {
                            i += 1;
                            break;
                        }
                        Some(ch) => {
                            s.push(*ch);
                            i += 1;
                        }
                    }
                }
                Tok::Quoted(s)
            }
            '[' => {
                let mut depth = 0usize;
                let mut s = String::new();
                loop {
                    match chars.get(i) {
                        None => {
                            return Err(ParseError::new(pos, "a [ is not closed"));
                        }
                        Some('\'') => {
                            s.push('\'');
                            if let Some(n) = chars.get(i + 1) {
                                s.push(*n);
                            }
                            i += 2;
                        }
                        Some('[') => {
                            depth += 1;
                            if depth > 1 {
                                s.push('[');
                            }
                            i += 1;
                        }
                        Some(']') => {
                            depth -= 1;
                            i += 1;
                            if depth == 0 {
                                break;
                            }
                            s.push(']');
                        }
                        Some(ch) => {
                            s.push(*ch);
                            i += 1;
                        }
                    }
                }
                Tok::Bracket(s)
            }
            '#' => {
                // An error value, or the spill operator after a reference.
                let rest: String = chars[i..chars.len().min(i + 16)].iter().collect();
                let upper = rest.to_ascii_uppercase();
                let found = ErrKind::ALL
                    .into_iter()
                    .find(|e| upper.starts_with(e.as_str()));
                match found {
                    Some(e) => {
                        i += e.as_str().len();
                        Tok::Err(e)
                    }
                    None => {
                        i += 1;
                        Tok::Hash
                    }
                }
            }
            '+' => single(&mut i, Tok::Op(BinOp::Add)),
            '-' => single(&mut i, Tok::Op(BinOp::Sub)),
            '*' => single(&mut i, Tok::Op(BinOp::Mul)),
            '/' => single(&mut i, Tok::Op(BinOp::Div)),
            '^' => single(&mut i, Tok::Op(BinOp::Pow)),
            '&' => single(&mut i, Tok::Op(BinOp::Concat)),
            '=' => single(&mut i, Tok::Op(BinOp::Eq)),
            '<' => match chars.get(i + 1) {
                Some('>') => double(&mut i, Tok::Op(BinOp::Ne)),
                Some('=') => double(&mut i, Tok::Op(BinOp::Le)),
                _ => single(&mut i, Tok::Op(BinOp::Lt)),
            },
            '>' => match chars.get(i + 1) {
                Some('=') => double(&mut i, Tok::Op(BinOp::Ge)),
                _ => single(&mut i, Tok::Op(BinOp::Gt)),
            },
            '(' => single(&mut i, Tok::LParen),
            ')' => single(&mut i, Tok::RParen),
            '{' => single(&mut i, Tok::LBrace),
            '}' => single(&mut i, Tok::RBrace),
            ',' => single(&mut i, Tok::Comma),
            ';' => single(&mut i, Tok::Semi),
            _ if c == ':' || (c == '.' && chars.get(i + 1) == Some(&':')) => {
                let before = c == '.';
                i += usize::from(before);
                let behind = chars.get(i + 1) == Some(&'.');
                i += 1 + usize::from(behind);
                trim = match (before, behind) {
                    (true, true) => Some("_TRO_ALL"),
                    (true, false) => Some("_TRO_LEADING"),
                    (false, true) => Some("_TRO_TRAILING"),
                    (false, false) => None,
                };
                Tok::Colon
            }
            '!' => single(&mut i, Tok::Bang),
            '@' => single(&mut i, Tok::At),
            '%' => single(&mut i, Tok::Percent),
            c if is_ident_start(c) => {
                let start = i;
                while i < chars.len() && is_ident_part(chars[i]) {
                    i += 1;
                }
                if chars[i - 1] == '.' && i - start > 1 && chars.get(i) == Some(&':') {
                    i -= 1;
                }
                Tok::Ident(chars[start..i].iter().collect())
            }
            other => {
                let mut e = ParseError::new(pos, format!("unexpected character \"{other}\""));
                if matches!(other, '“' | '”' | '„') {
                    e = e.hint("use the straight quote \" around a text");
                }
                return Err(e);
            }
        };
        out.push(Lexed { tok, pos, trim });
    }
    out.push(Lexed {
        tok: Tok::End,
        pos: chars.len(),
        trim: None,
    });
    Ok(out)
}

/// A range without the empty cells at its edges, as `name` takes them off.
fn trimmed(range: Expr, name: Option<&'static str>) -> Expr {
    match name {
        Some(name) => Expr::Call(name.into(), vec![range]),
        None => range,
    }
}

fn single(i: &mut usize, t: Tok) -> Tok {
    *i += 1;
    t
}

fn double(i: &mut usize, t: Tok) -> Tok {
    *i += 2;
    t
}

/// Reads a formula that an author wrote. A leading `=` is allowed and not
/// needed.
pub fn parse(src: &str) -> Result<Expr, ParseError> {
    parse_with(src, &|_| false)
}

/// Reads a formula as a file stores it. A function handed over by its name
/// carries a mark there, so that nothing has to be guessed.
pub fn parse_stored(src: &str) -> Result<Expr, ParseError> {
    parse_with(src, &|_| true)
}

/// Reads a formula that an author wrote. `is_name` says whether the workbook
/// gives a meaning to a name: `N` alone is the function only where it does
/// not.
pub fn parse_with(src: &str, is_name: &dyn Fn(&str) -> bool) -> Result<Expr, ParseError> {
    let trimmed = src.trim_start();
    let offset = src.chars().count() - trimmed.chars().count();
    let (body, offset) = match trimmed.strip_prefix('=') {
        Some(b) => (b, offset + 1),
        None => (trimmed, offset),
    };
    if body.trim().is_empty() {
        return Err(ParseError::new(0, "the formula is empty"));
    }
    let len = body.chars().count();
    if len > MAX_FORMULA_LEN {
        return Err(ParseError::new(
            0,
            format!("the formula has {len} characters; Excel allows {MAX_FORMULA_LEN}"),
        ));
    }
    if body.trim_start().starts_with('{') && body.trim_end().ends_with('}') && body.contains('=') {
        // `{=SUM(A1:A3*2)}` is how Excel shows an array formula; the braces
        // are not part of it.
        let inner = body.trim();
        if inner[1..].trim_start().starts_with('=') {
            return Err(ParseError::new(
                0,
                "the braces around an array formula are not part of it",
            )
            .hint("write the formula without { and }"));
        }
    }
    let shift = |mut e: ParseError| {
        e.pos += offset;
        e
    };
    let toks = lex(body).map_err(shift)?;
    let mut p = Parser {
        toks,
        i: 0,
        depth: 0,
        applied: 0,
        joins: false,
    };
    let mut e = p.expr().map_err(shift)?;
    Settle {
        scope: Vec::new(),
        is_name,
    }
    .expr(&mut e, false);
    p.skip_space();
    match &p.toks[p.i].tok {
        Tok::End => Ok(e),
        Tok::Semi => Err(shift(
            ParseError::new(p.toks[p.i].pos, "a semicolon is not allowed here")
                .hint("separate arguments with a comma, and write numbers with a point"),
        )),
        Tok::Comma => Err(shift(
            ParseError::new(p.toks[p.i].pos, "a comma is not allowed here")
                .hint("a comma separates the arguments of a function; write numbers with a point"),
        )),
        Tok::RParen => Err(shift(ParseError::new(
            p.toks[p.i].pos,
            "there is a ) without a matching (",
        ))),
        t => Err(shift(ParseError::new(
            p.toks[p.i].pos,
            format!("unexpected {} after the end of the formula", describe(t)),
        ))),
    }
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Num(n) => format!("number {n}"),
        Tok::Str(s) => format!("text \"{s}\""),
        Tok::Err(e) => format!("error value {e}"),
        Tok::Ident(s) => format!("\"{s}\""),
        Tok::Quoted(s) => format!("'{s}'"),
        Tok::Bracket(s) => format!("[{s}]"),
        Tok::Op(o) => format!("operator {}", o.as_str()),
        Tok::LParen => "(".into(),
        Tok::RParen => ")".into(),
        Tok::LBrace => "{".into(),
        Tok::RBrace => "}".into(),
        Tok::Comma => "comma".into(),
        Tok::Semi => "semicolon".into(),
        Tok::Colon => "colon".into(),
        Tok::Bang => "!".into(),
        Tok::At => "@".into(),
        Tok::Hash => "#".into(),
        Tok::Percent => "%".into(),
        Tok::Space => "space".into(),
        Tok::End => "end of the formula".into(),
    }
}

struct Parser {
    toks: Vec<Lexed>,
    i: usize,
    depth: usize,
    /// How many results were called like functions.
    applied: usize,
    /// Whether a comma joins ranges here, which it does in parentheses.
    joins: bool,
}

/// The names `LET` and `LAMBDA` give to values, for a call of one of them.
pub fn bound_names(e: &Expr) -> impl Iterator<Item = &str> {
    let (args, step): (&[Expr], usize) = match e {
        Expr::Call(name, args) if name.eq_ignore_ascii_case("LET") => (args, 2),
        Expr::Call(name, args) if name.eq_ignore_ascii_case("LAMBDA") => (args, 1),
        _ => (&[], 1),
    };
    args[..args.len().saturating_sub(1)]
        .iter()
        .step_by(step)
        .filter_map(|a| match a {
            Expr::Name(n) | Expr::Optional(n) => Some(n.as_str()),
            _ => None,
        })
}

/// Settles what the names in a formula stand for, once all of it is read:
/// `f(2)` calls what `LET` or `LAMBDA` named `f`, and `SUM` alone is the
/// function `SUM` where one is expected.
struct Settle<'a> {
    /// The names that count here, from the outermost on.
    scope: Vec<String>,
    /// Whether the workbook gives a meaning to a name.
    is_name: &'a dyn Fn(&str) -> bool,
}

impl Settle<'_> {
    fn bound(&self, n: &str) -> Option<&String> {
        self.scope
            .iter()
            .rev()
            .find(|s| crate::formula::value::same_name(s, n))
    }

    /// `want` says that a function may be meant by its name alone.
    fn expr(&mut self, e: &mut Expr, want: bool) {
        // Chains lean to the left; that side is walked in a loop.
        let mut cur = e;
        let mut want = want;
        loop {
            match cur {
                Expr::Binary(_, a, b) => {
                    self.expr(b, false);
                    want = false;
                    cur = a;
                }
                Expr::Unary(_, a) => {
                    want = false;
                    cur = a;
                }
                Expr::Paren(a) => cur = a,
                other => return self.leaf(other, want),
            }
        }
    }

    fn leaf(&mut self, e: &mut Expr, want: bool) {
        match e {
            Expr::Name(n) if want => {
                let upper = n.to_ascii_uppercase();
                if super::functions::lookup(&upper).is_some()
                    && self.bound(n).is_none()
                    && !(self.is_name)(n)
                {
                    *e = Expr::Func(upper);
                }
            }
            Expr::Apply(f, args) => {
                if !matches!(**f, Expr::Name(_)) {
                    self.expr(f, true);
                }
                for a in args {
                    self.expr(a, true);
                }
            }
            Expr::Call(name, args) => {
                self.call(name, args, want);
                if super::functions::lookup(name).is_none() {
                    if let Some(n) = self.bound(name) {
                        *e = Expr::Apply(Box::new(Expr::Name(n.clone())), std::mem::take(args));
                    }
                }
            }
            _ => {}
        }
    }

    fn call(&mut self, name: &str, args: &mut [Expr], want: bool) {
        let before = self.scope.len();
        let last = args.len().saturating_sub(1);
        let known = super::functions::lookup(name).is_some();
        // The name in LET that counts once its value is read.
        let mut pending: Option<String> = None;
        for (i, a) in args.iter_mut().enumerate() {
            let binds = match name {
                "LET" => i % 2 == 0 && i < last,
                "LAMBDA" => i < last,
                _ => false,
            };
            if binds {
                if let Expr::Name(n) | Expr::Optional(n) = a {
                    if name == "LAMBDA" {
                        self.scope.push(n.clone());
                    } else {
                        pending = Some(n.clone());
                    }
                }
                continue;
            }
            let want = match name {
                "LET" => i < last || want,
                "LAMBDA" => true,
                "MAP" | "REDUCE" | "SCAN" | "BYROW" | "BYCOL" | "MAKEARRAY" => i == last,
                "GROUPBY" => i == 2,
                "PIVOTBY" => i == 3,
                "IF" | "CHOOSE" | "SWITCH" => i > 0 && want,
                "IFS" => i % 2 == 1 && want,
                // Functions above their names, inside another stack.
                "HSTACK" | "VSTACK" => want,
                _ => !known,
            };
            match a {
                // Several at once, as GROUPBY and BYROW take them.
                Expr::Call(stack, fs)
                    if want
                        && matches!(name, "GROUPBY" | "PIVOTBY" | "BYROW" | "BYCOL")
                        && matches!(stack.as_str(), "HSTACK" | "VSTACK") =>
                {
                    for f in fs {
                        self.expr(f, true);
                    }
                }
                // Elsewhere a list of functions is a slip.
                Expr::Call(stack, _) if matches!(stack.as_str(), "HSTACK" | "VSTACK") => {
                    self.expr(a, want && matches!(name, "HSTACK" | "VSTACK"));
                }
                a => self.expr(a, want),
            }
            self.scope.extend(pending.take());
        }
        self.scope.truncate(before);
    }
}

/// Whether what an expression gives may be a function to call.
fn gives_function(e: &Expr) -> bool {
    match e.unparen() {
        Expr::Apply(..) => true,
        // One of the names of a sheet, `Budget!Net(2)`.
        Expr::Name(n) => n.contains('!'),
        Expr::Call(name, _) => {
            matches!(
                name.as_str(),
                "LAMBDA"
                    | "LET"
                    | "IF"
                    | "IFS"
                    | "CHOOSE"
                    | "SWITCH"
                    | "INDEX"
                    | "IFERROR"
                    | "IFNA"
                    | "XLOOKUP"
                    | "REDUCE"
            ) || super::functions::lookup(name).is_none()
        }
        _ => false,
    }
}

impl Parser {
    fn skip_space(&mut self) {
        while self.toks[self.i].tok == Tok::Space {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> &Tok {
        self.skip_space();
        &self.toks[self.i].tok
    }

    fn pos(&self) -> usize {
        self.toks[self.i].pos
    }

    fn next(&mut self) -> Tok {
        self.skip_space();
        let t = self.toks[self.i].tok.clone();
        if t != Tok::End {
            self.i += 1;
        }
        t
    }

    /// The token `n` places ahead, spaces included.
    fn raw(&self, n: usize) -> &Tok {
        &self.toks[(self.i + n).min(self.toks.len() - 1)].tok
    }

    fn enter(&mut self) -> Result<(), ParseError> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err(ParseError::new(
                self.pos(),
                format!("the formula is nested deeper than {MAX_NESTING} levels"),
            ));
        }
        Ok(())
    }

    /// An expression with all its operators. What waits for its right side
    /// stands in a list, so that the five levels of precedence take no stack.
    fn expr(&mut self) -> Result<Expr, ParseError> {
        let mut waiting: Vec<(Expr, BinOp)> = Vec::new();
        let mut e = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::Op(op) => Some(*op),
                _ => None,
            };
            let binds = op.map_or(0, BinOp::precedence);
            while let Some((lhs, before)) = waiting.pop_if(|(_, o)| o.precedence() >= binds) {
                e = Expr::Binary(before, Box::new(lhs), Box::new(e));
            }
            let Some(op) = op else {
                return Ok(e);
            };
            self.next();
            waiting.push((e, op));
            e = self.unary()?;
        }
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        // Signs in front, counted so that `------1` cannot nest without end.
        let mut prefix = Vec::new();
        loop {
            match self.peek() {
                Tok::Op(BinOp::Sub) => prefix.push(UnOp::Neg),
                Tok::Op(BinOp::Add) => prefix.push(UnOp::Pos),
                Tok::At => prefix.push(UnOp::Implicit),
                _ => break,
            }
            if prefix.len() > MAX_NESTING {
                return Err(ParseError::new(self.pos(), "too many signs in a row"));
            }
            self.next();
        }
        let mut e = self.reference_expr()?;
        while *self.peek() == Tok::Percent {
            self.next();
            e = Expr::Unary(UnOp::Percent, Box::new(e));
        }
        for op in prefix.into_iter().rev() {
            e = Expr::Unary(op, Box::new(e));
        }
        Ok(e)
    }

    /// A primary with the reference operators around it. The comma that joins
    /// ranges binds closer than any sign: `(A1,B1*2)` is `(A1,B1)*2`.
    fn reference_expr(&mut self) -> Result<Expr, ParseError> {
        let mut e = self.shared_expr()?;
        while self.joins && *self.peek() == Tok::Comma {
            self.next();
            let rhs = self.shared_expr()?;
            e = Expr::Binary(BinOp::Union, Box::new(e), Box::new(rhs));
        }
        Ok(e)
    }

    /// A primary with the reference operators `:` and space around it.
    fn shared_expr(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.range_expr()?;
        loop {
            // A space is the intersection of two references, and only that.
            if *self.raw(0) != Tok::Space || !is_reference_like(&lhs) {
                break;
            }
            let starts_ref = match self.raw(1) {
                Tok::Ident(s) => {
                    !(matches!(self.raw(2), Tok::LParen) && !s.is_empty()) || is_ref_function(s)
                }
                Tok::Quoted(_) => true,
                Tok::LParen => true,
                _ => false,
            };
            if !starts_ref {
                break;
            }
            self.skip_space();
            let rhs = self.range_expr()?;
            if !is_reference_like(&rhs) {
                return Err(ParseError::new(
                    self.pos(),
                    "two values stand next to each other without an operator",
                )
                .hint(
                    "put an operator such as + or & between them, or a comma between arguments",
                ));
            }
            lhs = Expr::Binary(BinOp::Intersect, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn range_expr(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.postfix()?;
        // Whole columns and rows have their colon already.
        if matches!(&lhs, Expr::Ref(r) if !matches!(r.area.kind, AreaKind::Cell)) {
            let colon = self.i.checked_sub(2).and_then(|i| self.toks.get(i));
            lhs = trimmed(lhs, colon.and_then(|t| t.trim));
        }
        while *self.raw(0) == Tok::Colon {
            let pos = self.pos();
            let trim = self.toks[self.i].trim;
            self.next();
            let rhs = self.postfix()?;
            lhs = match (lhs, rhs) {
                (
                    Expr::Ref(Ref {
                        sheet,
                        area:
                            a @ Area {
                                kind: AreaKind::Cell,
                                ..
                            },
                    }),
                    Expr::Ref(Ref {
                        sheet: None,
                        area:
                            b @ Area {
                                kind: AreaKind::Cell,
                                ..
                            },
                    }),
                ) => {
                    // `B9:A1` is normalised to `A1:B9`, keeping each `$`.
                    let (c1, c1a, c2, c2a) = if a.range.c1 <= b.range.c1 {
                        (a.range.c1, a.abs[0], b.range.c1, b.abs[0])
                    } else {
                        (b.range.c1, b.abs[0], a.range.c1, a.abs[0])
                    };
                    let (r1, r1a, r2, r2a) = if a.range.r1 <= b.range.r1 {
                        (a.range.r1, a.abs[1], b.range.r1, b.abs[1])
                    } else {
                        (b.range.r1, b.abs[1], a.range.r1, a.abs[1])
                    };
                    Expr::Ref(Ref {
                        sheet,
                        area: Area {
                            kind: AreaKind::Range,
                            range: Range { r1, c1, r2, c2 },
                            abs: [c1a, r1a, c2a, r2a],
                        },
                    })
                }
                (l, r) => {
                    if !is_reference_like(&l) || !is_reference_like(&r) {
                        return Err(ParseError::new(
                            pos,
                            "a colon must stand between two references",
                        )
                        .hint("a range looks like A1:B9"));
                    }
                    Expr::Binary(BinOp::Range, Box::new(l), Box::new(r))
                }
            };
            lhs = trimmed(lhs, trim);
        }
        Ok(lhs)
    }

    fn postfix(&mut self) -> Result<Expr, ParseError> {
        let mut e = self.primary()?;
        while *self.raw(0) == Tok::LParen && gives_function(&e) {
            let pos = self.pos();
            self.i += 1;
            self.applied += 1;
            if self.applied > MAX_NESTING {
                return Err(ParseError::new(
                    pos,
                    format!("more than {MAX_NESTING} results are called like functions"),
                ));
            }
            self.enter()?;
            let args = self.args("it", pos)?;
            e = Expr::Apply(Box::new(e), args);
        }
        if *self.raw(0) == Tok::Hash {
            self.i += 1;
            e = Expr::Unary(UnOp::Spill, Box::new(e));
            if *self.raw(0) == Tok::Hash {
                return Err(ParseError::new(
                    self.pos_after_space(),
                    "a reference has one # at most",
                ));
            }
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        let pos = self.pos_after_space();
        match self.next() {
            Tok::Num(n) => {
                // `2:7` is a range of whole rows.
                if *self.raw(0) == Tok::Colon {
                    if let Some(r1) = row_of_num(n) {
                        let second = match self.raw(1) {
                            Tok::Num(m) => row_of_num(*m).map(|r| (r, false)),
                            Tok::Ident(s) if s.starts_with('$') => parse_row(s).map(|r| (r, true)),
                            _ => None,
                        };
                        if let Some((r2, abs2)) = second {
                            self.i += 2;
                            return Ok(rows_ref(None, r1, false, r2, abs2));
                        }
                    }
                }
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Err(e) => Ok(Expr::Error(e)),
            Tok::LParen => {
                self.enter()?;
                let joins = std::mem::replace(&mut self.joins, true);
                let e = self.expr()?;
                self.joins = joins;
                self.depth -= 1;
                match self.next() {
                    Tok::RParen => Ok(Expr::Paren(Box::new(e))),
                    Tok::Semi => Err(ParseError::new(
                        self.pos().saturating_sub(1),
                        "a semicolon is not allowed here",
                    )
                    .hint("separate arguments with a comma")),
                    _ => Err(ParseError::new(pos, "this ( is not closed")),
                }
            }
            Tok::LBrace => self.array(pos),
            Tok::Bracket(inner) => {
                if matches!(self.raw(0), Tok::Ident(_) | Tok::Quoted(_))
                    && matches!(self.raw(1), Tok::Bang)
                {
                    return Err(external(pos));
                }
                Ok(Expr::Table(table_ref(String::new(), &inner, pos)?))
            }
            Tok::Quoted(name) => {
                if *self.raw(0) != Tok::Bang {
                    return Err(
                        ParseError::new(pos, format!("'{name}' is not followed by !"))
                            .hint("a text is written in double quotes: \"text\""),
                    );
                }
                self.i += 1;
                // No sheet has one of these in its name, but a path has.
                if name.contains(['[', '\\', '/']) {
                    return Err(external(pos));
                }
                let sheet = match name.split_once(':') {
                    Some((a, b)) => SheetRef::Span(a.to_owned(), b.to_owned()),
                    None => SheetRef::One(name),
                };
                self.after_sheet(sheet, pos)
            }
            Tok::Ident(id) => self.ident(id, pos),
            Tok::End => Err(ParseError::new(pos, "the formula ends too early")),
            Tok::Semi => Err(ParseError::new(pos, "a semicolon is not allowed here")
                .hint("separate arguments with a comma, and write numbers with a point")),
            Tok::Op(BinOp::Eq) if pos == 0 => {
                Err(ParseError::new(pos, "the formula starts with two = signs"))
            }
            t => Err(ParseError::new(pos, format!("unexpected {}", describe(&t)))),
        }
    }

    fn pos_after_space(&mut self) -> usize {
        self.skip_space();
        self.pos()
    }

    fn array(&mut self, pos: usize) -> Result<Expr, ParseError> {
        let mut rows: Vec<Vec<Expr>> = vec![Vec::new()];
        let mut count = 0usize;
        loop {
            let vpos = self.pos_after_space();
            let mut sign = 1.0;
            let mut signed = false;
            if let Tok::Op(op @ (BinOp::Sub | BinOp::Add)) = self.peek().clone() {
                self.next();
                signed = true;
                if op == BinOp::Sub {
                    sign = -1.0;
                }
            }
            let v = match self.next() {
                Tok::Num(n) => Expr::Num(sign * n),
                Tok::Str(s) if !signed => Expr::Str(s),
                Tok::Err(e) if !signed => Expr::Error(e),
                Tok::Ident(s) if !signed && s.eq_ignore_ascii_case("TRUE") => Expr::Bool(true),
                Tok::Ident(s) if !signed && s.eq_ignore_ascii_case("FALSE") => Expr::Bool(false),
                _ => {
                    return Err(ParseError::new(
                        vpos,
                        "a constant array holds only numbers, texts, TRUE, FALSE and error values",
                    ));
                }
            };
            count += 1;
            if count > MAX_ARRAY_CONST {
                return Err(ParseError::new(
                    pos,
                    format!("a constant array holds more than {MAX_ARRAY_CONST} values"),
                ));
            }
            if let Some(row) = rows.last_mut() {
                row.push(v);
            }
            match self.next() {
                Tok::Comma => {}
                Tok::Semi => rows.push(Vec::new()),
                Tok::RBrace => break,
                _ => return Err(ParseError::new(pos, "this { is not closed")),
            }
        }
        let width = rows[0].len();
        if rows.iter().any(|r| r.len() != width) {
            return Err(ParseError::new(
                pos,
                "the rows of a constant array must all have the same length",
            ));
        }
        Ok(Expr::Array(rows))
    }

    fn ident(&mut self, id: String, pos: usize) -> Result<Expr, ParseError> {
        // A function call: the name stands directly before the parenthesis.
        if *self.raw(0) == Tok::LParen {
            self.i += 1;
            return self.call(&id, pos);
        }
        // A sheet in front of a reference.
        if *self.raw(0) == Tok::Bang {
            self.i += 1;
            if id.contains('\\') {
                return Err(external(pos));
            }
            return self.after_sheet(SheetRef::One(id), pos);
        }
        if *self.raw(0) == Tok::Colon && *self.raw(2) == Tok::Bang {
            if let Tok::Ident(last) = self.raw(1).clone() {
                self.i += 3;
                return self.after_sheet(SheetRef::Span(id, last), pos);
            }
        }
        // A table reference.
        if let Tok::Bracket(inner) = self.raw(0).clone() {
            self.i += 1;
            return Ok(Expr::Table(table_ref(id, &inner, pos)?));
        }
        if let Some(e) = self.area(&id, None) {
            return Ok(e);
        }
        // A function handed over as a value, as a file writes it.
        if let Some(n) = id
            .get(..7)
            .filter(|p| p.eq_ignore_ascii_case("_xleta."))
            .and_then(|_| id.get(7..))
        {
            return Ok(Expr::Func(n.to_ascii_uppercase()));
        }
        if id.contains('$') {
            return Err(
                ParseError::new(pos, format!("\"{id}\" is not a cell reference"))
                    .hint("a reference looks like B7, $B$7, B:D or 2:7"),
            );
        }
        if id.eq_ignore_ascii_case("TRUE") {
            return Ok(Expr::Bool(true));
        }
        if id.eq_ignore_ascii_case("FALSE") {
            return Ok(Expr::Bool(false));
        }
        Ok(Expr::Name(strip_prefixes(&id).to_owned()))
    }

    /// Reads `id` as a cell, or with what follows as whole columns or rows.
    fn area(&mut self, id: &str, sheet: Option<SheetRef>) -> Option<Expr> {
        if let Some(((cell, abs_col, abs_row), "")) = parse_cell_prefix(id) {
            return Some(Expr::Ref(Ref {
                sheet,
                area: Area {
                    kind: AreaKind::Cell,
                    range: Range::cell(cell),
                    abs: [abs_col, abs_row, abs_col, abs_row],
                },
            }));
        }
        if *self.raw(0) != Tok::Colon {
            return None;
        }
        if let Some(c1) = parse_col(id) {
            if let Tok::Ident(second) = self.raw(1) {
                if let Some(c2) = parse_col(second) {
                    let a2 = second.starts_with('$');
                    self.i += 2;
                    let a1 = id.starts_with('$');
                    let (c1, a1, c2, a2) = if c1 <= c2 {
                        (c1, a1, c2, a2)
                    } else {
                        (c2, a2, c1, a1)
                    };
                    return Some(Expr::Ref(Ref {
                        sheet,
                        area: Area {
                            kind: AreaKind::Cols,
                            range: Range {
                                r1: 0,
                                c1,
                                r2: MAX_ROWS - 1,
                                c2,
                            },
                            abs: [a1, false, a2, false],
                        },
                    }));
                }
            }
        }
        if id.starts_with('$') {
            if let Some(r1) = parse_row(id) {
                let second = match self.raw(1) {
                    Tok::Num(m) => row_of_num(*m).map(|r| (r, false)),
                    Tok::Ident(s) if s.starts_with('$') => parse_row(s).map(|r| (r, true)),
                    _ => None,
                };
                if let Some((r2, abs2)) = second {
                    self.i += 2;
                    return Some(rows_ref(sheet, r1, true, r2, abs2));
                }
            }
        }
        None
    }

    fn after_sheet(&mut self, sheet: SheetRef, pos: usize) -> Result<Expr, ParseError> {
        let empty = match &sheet {
            SheetRef::One(a) => a.is_empty(),
            SheetRef::Span(a, b) => a.is_empty() || b.is_empty(),
        };
        if empty {
            return Err(ParseError::new(pos, "the sheet name is empty"));
        }
        match self.raw(0).clone() {
            Tok::Ident(id) => {
                self.i += 1;
                if let Some(e) = self.area(&id, Some(sheet.clone())) {
                    return Ok(e);
                }
                if id.contains('$') {
                    return Err(ParseError::new(
                        pos,
                        format!("\"{id}\" is not a cell reference"),
                    ));
                }
                // A name that belongs to one sheet, `Budget!Total`.
                match sheet {
                    SheetRef::One(s) => Ok(Expr::Name(format!("{s}!{id}"))),
                    SheetRef::Span(..) => Err(ParseError::new(
                        pos,
                        "a name cannot be taken from several sheets at once",
                    )),
                }
            }
            Tok::Num(n) => {
                if let (Some(r1), Tok::Colon) = (row_of_num(n), self.raw(1)) {
                    let second = match self.raw(2) {
                        Tok::Num(m) => row_of_num(*m).map(|r| (r, false)),
                        Tok::Ident(s) if s.starts_with('$') => parse_row(s).map(|r| (r, true)),
                        _ => None,
                    };
                    if let Some((r2, abs2)) = second {
                        self.i += 3;
                        return Ok(rows_ref(Some(sheet), r1, false, r2, abs2));
                    }
                }
                Err(ParseError::new(pos, "a reference must follow the !"))
            }
            Tok::Err(ErrKind::Ref) => {
                self.i += 1;
                Ok(Expr::Error(ErrKind::Ref))
            }
            _ => Err(ParseError::new(pos, "a reference must follow the !")
                .hint("for example Budget!B7 or 'My Sheet'!A1:C9")),
        }
    }

    fn call(&mut self, name: &str, pos: usize) -> Result<Expr, ParseError> {
        if name.contains('$') || name.contains('\\') || name.contains('?') {
            return Err(ParseError::new(
                pos,
                format!("\"{name}\" is not the name of a function"),
            ));
        }
        self.enter()?;
        // `_xlpm.f(2)` calls what LET or LAMBDA named f, even if a function
        // has that name.
        if name
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("_xlpm."))
        {
            let name = strip_prefixes(name).to_owned();
            let args = self.args(&name, pos)?;
            return Ok(Expr::Apply(Box::new(Expr::Name(name)), args));
        }
        // A prefix says that the function is newer than the file format. It
        // is put back when the formula is written; for a function that is
        // not known here nobody could tell which, so the name keeps it.
        let bare = strip_prefixes(name).to_ascii_uppercase();
        let name = if super::functions::lookup(&bare).is_some()
            || matches!(bare.as_str(), "SINGLE" | "ANCHORARRAY")
        {
            bare
        } else {
            name.to_ascii_uppercase()
        };
        let mut args = self.args(&name, pos)?;
        // What a file stores for @ and #.
        if matches!(name.as_str(), "SINGLE" | "ANCHORARRAY") && args.len() == 1 {
            if let Some(a) = args.pop() {
                let (op, a) = match a {
                    a if name == "ANCHORARRAY" => (UnOp::Spill, a),
                    a @ (Expr::Binary(..) | Expr::Unary(..)) => {
                        (UnOp::Implicit, Expr::Paren(Box::new(a)))
                    }
                    a => (UnOp::Implicit, a),
                };
                return Ok(Expr::Unary(op, Box::new(a)));
            }
        }
        if name == "LAMBDA" {
            let last = args.len().saturating_sub(1);
            for a in &mut args[..last] {
                let optional = match a {
                    // `[y]` reads like a column of the table at hand.
                    Expr::Table(t) if t.table.is_empty() && t.items.is_empty() => {
                        match &t.columns {
                            Some((a, b)) if a == b && is_plain_name(a) => Some(a.clone()),
                            _ => None,
                        }
                    }
                    Expr::Name(n) => n
                        .get(..6)
                        .filter(|p| p.eq_ignore_ascii_case("_xlop."))
                        .and_then(|_| n.get(6..))
                        .filter(|n| is_plain_name(n))
                        .map(str::to_owned),
                    _ => None,
                };
                if let Some(n) = optional {
                    *a = Expr::Optional(n);
                }
            }
        }
        Ok(Expr::Call(name, args))
    }

    /// The arguments of a call, behind its opening parenthesis.
    fn args(&mut self, name: &str, pos: usize) -> Result<Vec<Expr>, ParseError> {
        let joins = std::mem::replace(&mut self.joins, false);
        let args = self.separated(name, pos);
        self.joins = joins;
        args
    }

    fn separated(&mut self, name: &str, pos: usize) -> Result<Vec<Expr>, ParseError> {
        let mut args = Vec::new();
        if *self.peek() == Tok::RParen {
            self.next();
            self.depth -= 1;
            return Ok(args);
        }
        loop {
            if matches!(self.peek(), Tok::Comma | Tok::RParen) {
                args.push(Expr::Missing);
            } else {
                args.push(self.expr()?);
            }
            if args.len() > MAX_ARGS {
                return Err(ParseError::new(
                    pos,
                    format!("{name} is given more than {MAX_ARGS} arguments"),
                ));
            }
            let at = self.pos_after_space();
            match self.next() {
                Tok::Comma => {}
                Tok::RParen => break,
                Tok::Semi => {
                    return Err(ParseError::new(at, "a semicolon is not allowed here")
                        .hint("separate arguments with a comma, and write numbers with a point"));
                }
                Tok::End => {
                    return Err(ParseError::new(
                        pos,
                        format!("the ( after {name} is not closed"),
                    ));
                }
                t => {
                    return Err(ParseError::new(
                        at,
                        format!("unexpected {} in the arguments of {name}", describe(&t)),
                    )
                    .hint("put an operator or a comma in front of it"));
                }
            }
        }
        self.depth -= 1;
        Ok(args)
    }
}

/// Whether a text can be the name of a parameter: a word that is neither a
/// cell nor a number.
fn is_plain_name(s: &str) -> bool {
    s.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !matches!(parse_cell_prefix(s), Some((_, "")))
}

fn external(pos: usize) -> ParseError {
    ParseError::new(pos, "references to other workbooks are not allowed")
        .hint("refer only to sheets of this workbook")
}

/// Drops the prefixes files put in front of newer functions and bound names.
pub(crate) fn strip_prefixes(id: &str) -> &str {
    let mut s = id;
    loop {
        let lower = s.get(..6).map(str::to_ascii_lowercase);
        match lower.as_deref() {
            Some("_xlfn." | "_xlws." | "_xlpm.") => s = &s[6..],
            _ => return s,
        }
    }
}

fn row_of_num(n: f64) -> Option<u32> {
    (n.fract() == 0.0 && n >= 1.0 && n <= f64::from(MAX_ROWS)).then(|| n as u32 - 1)
}

fn rows_ref(sheet: Option<SheetRef>, r1: u32, a1: bool, r2: u32, a2: bool) -> Expr {
    let (r1, a1, r2, a2) = if r1 <= r2 {
        (r1, a1, r2, a2)
    } else {
        (r2, a2, r1, a1)
    };
    Expr::Ref(Ref {
        sheet,
        area: Area {
            kind: AreaKind::Rows,
            range: Range {
                r1,
                c1: 0,
                r2,
                c2: crate::addr::MAX_COLS - 1,
            },
            abs: [false, a1, false, a2],
        },
    })
}

/// Whether an expression can give a reference, so that `:` and the space
/// operator make sense on it.
fn is_reference_like(e: &Expr) -> bool {
    match e {
        Expr::Ref(_) | Expr::Name(_) | Expr::Table(_) => true,
        Expr::Paren(inner) => is_reference_like(inner),
        Expr::Unary(UnOp::Spill, _) => true,
        Expr::Binary(BinOp::Range | BinOp::Union | BinOp::Intersect, ..) | Expr::Apply(..) => true,
        Expr::Call(name, _) => is_ref_function(name),
        _ => false,
    }
}

/// Functions that give a reference rather than a value.
fn is_ref_function(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    super::functions::may_give_reference(strip_prefixes(&upper))
}

fn table_ref(table: String, inner: &str, pos: usize) -> Result<TableRef, ParseError> {
    let bad = |what: &str| {
        ParseError::new(
            pos,
            format!("the table reference is not understood: {what}"),
        )
        .hint("examples: Sales[Amount], Sales[[#Totals],[Amount]], Sales[@Amount], [@Amount]")
    };
    let mut items = Vec::new();
    let mut cols: Vec<String> = Vec::new();
    let mut s = inner.trim();
    if let Some(rest) = s.strip_prefix('@') {
        items.push(TableItem::ThisRow);
        s = rest.trim();
    }
    if s.is_empty() {
        // `Table[]` and `Table[@]`.
    } else if s.starts_with('[') {
        // A list of bracketed parts with `,` and `:` between them.
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        let mut last_sep = ',';
        let mut range_open = false;
        while i < chars.len() {
            match chars[i] {
                ' ' => i += 1,
                ',' | ':' => {
                    last_sep = chars[i];
                    i += 1;
                }
                '[' => {
                    let mut part = String::new();
                    i += 1;
                    loop {
                        match chars.get(i) {
                            None => return Err(bad("a [ is not closed")),
                            Some('\'') => {
                                if let Some(n) = chars.get(i + 1) {
                                    part.push(*n);
                                }
                                i += 2;
                            }
                            Some(']') => {
                                i += 1;
                                break;
                            }
                            Some(c) => {
                                part.push(*c);
                                i += 1;
                            }
                        }
                    }
                    if part.trim_start().starts_with('#') {
                        match TableItem::parse(&part) {
                            Some(item) => items.push(item),
                            None => {
                                return Err(bad(&format!("\"{part}\" is not a part of a table"))
                                    .hint("the parts are #All, #Data, #Headers, #Totals and #This Row"));
                            }
                        }
                    } else {
                        if last_sep == ':' {
                            if cols.len() != 1 || range_open {
                                return Err(bad("a colon joins exactly two columns"));
                            }
                            range_open = true;
                        } else if !cols.is_empty() {
                            return Err(bad("columns are joined with a colon, not a comma"));
                        }
                        cols.push(part);
                    }
                    last_sep = ' ';
                }
                c => return Err(bad(&format!("unexpected \"{c}\""))),
            }
        }
    } else if s.starts_with('#') {
        match TableItem::parse(s) {
            Some(item) => items.push(item),
            None => {
                return Err(bad(&format!("\"{s}\" is not a part of a table"))
                    .hint("the parts are #All, #Data, #Headers, #Totals and #This Row"));
            }
        }
    } else {
        let mut name = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\'' {
                if let Some(n) = it.next() {
                    name.push(n);
                }
            } else {
                name.push(c);
            }
        }
        cols.push(name);
    }
    if cols.iter().any(String::is_empty) {
        return Err(bad("a column name is empty"));
    }
    let columns = match cols.len() {
        0 => None,
        1 => Some((cols[0].clone(), cols[0].clone())),
        _ => Some((cols[0].clone(), cols[1].clone())),
    };
    Ok(TableRef {
        table,
        items,
        columns,
    })
}

#[cfg(test)]
mod tests {
    use super::super::ast::display;
    use super::*;

    fn rt(s: &str) -> String {
        display(&parse(s).unwrap_or_else(|e| panic!("{s}: {e:?}")))
    }

    #[test]
    fn round_trips() {
        for f in [
            "1+2*3",
            "SUM(A1:B9)",
            "SUM($A$1:B$9,C:C,2:7,$2:$7)",
            "-A1^2",
            "A1%*100",
            "IF(A1>=10,\"big\",\"sm\"\"all\")",
            "'My Sheet'!A1+Other!B2:C3",
            "Jan:Dec!B2",
            "{1,2;3,-4}",
            "Sales[Amount]",
            "Sales[[#Totals],[Amount]]",
            "Sales[[#This Row],[Net Price]]*1.19",
            "SUM(Sales[[Jan]:[Mar]])",
            "A1:INDEX(B:B,5)",
            "SUM((A1:A3,C1:C3))",
            "A1:C3 B2:D4",
            "IF(A1,,0)",
            "A1#",
            "#N/A",
            "Rate*Budget!Total",
            "1.5E+20+0.001",
        ] {
            assert_eq!(rt(f), f, "{f}");
        }
        assert_eq!(rt("=sum(a1:b2)"), "SUM(A1:B2)");
        assert_eq!(rt("= 1 + 2"), "1+2");
        assert_eq!(rt("B9:A1"), "A1:B9");
        assert_eq!(rt("Sales[@Amount]"), "Sales[[#This Row],[Amount]]");
        assert_eq!(rt("_xlfn.XLOOKUP(1,A:A,B:B)"), "XLOOKUP(1,A:A,B:B)");
    }

    #[test]
    fn shapes() {
        // The sign binds tighter than the power, as in Excel.
        let e = parse("-2^2").unwrap();
        assert!(matches!(e, Expr::Binary(BinOp::Pow, ..)));
        // Powers group from the left.
        let Expr::Binary(BinOp::Pow, l, _) = parse("2^3^2").unwrap() else {
            panic!()
        };
        assert!(matches!(*l, Expr::Binary(BinOp::Pow, ..)));
        assert!(matches!(parse("TRUE").unwrap(), Expr::Bool(true)));
        assert!(matches!(parse("TRUE()").unwrap(), Expr::Call(..)));
        assert!(matches!(parse("Rate").unwrap(), Expr::Name(_)));
    }

    #[test]
    fn errors_have_hints() {
        let e = parse("SUM(A1;A2)").unwrap_err();
        assert!(e.hint.unwrap().contains("comma"));
        assert!(parse("SUM(A1").is_err());
        assert!(parse("1+").is_err());
        assert!(parse("A1 B1 +").is_err());
        assert!(parse("\"abc").is_err());
        assert!(
            parse("[Book.xlsx]Sheet1!A1")
                .unwrap_err()
                .message
                .contains("other workbooks")
        );
        assert!(
            parse("'[Book.xlsx]Sheet1'!A1")
                .unwrap_err()
                .message
                .contains("other workbooks")
        );
        assert!(parse("{=SUM(A1)}").is_err());
        assert!(parse("").is_err());
        assert!(parse("1,5").unwrap_err().hint.is_some());
        assert!(parse("$A").is_err());
    }

    #[test]
    fn limits() {
        let deep = format!(
            "{}1{}",
            "(".repeat(MAX_NESTING + 1),
            ")".repeat(MAX_NESTING + 1)
        );
        assert!(parse(&deep).unwrap_err().message.contains("nested"));
        let ok = format!("{}1{}", "(".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
        assert!(parse(&ok).is_ok());
        let long = format!("1{}", "+1".repeat(MAX_FORMULA_LEN / 2));
        assert!(parse(&long).unwrap_err().message.contains("characters"));
        let chain = format!("1{}", "+1".repeat(MAX_FORMULA_LEN / 2 - 1));
        assert!(parse(&chain).is_ok());
        let signs = format!("{}1", "-".repeat(MAX_NESTING + 2));
        assert!(parse(&signs).is_err());
        let args = format!("SUM({})", vec!["1"; MAX_ARGS + 1].join(","));
        assert!(parse(&args).is_err());
    }
}
