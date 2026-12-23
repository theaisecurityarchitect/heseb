//! The parts of a formula, and how a formula is written back as text.

use std::fmt::{self, Write as _};

use crate::addr::{MAX_COLS, MAX_ROWS, Range, col_name, quote_sheet};

/// An error value of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrKind {
    /// `#NULL!`: two ranges that do not meet.
    Null,
    /// `#DIV/0!`: a division by zero.
    Div0,
    /// `#VALUE!`: a value of the wrong kind.
    Value,
    /// `#REF!`: a reference to nothing.
    Ref,
    /// `#NAME?`: an unknown name.
    Name,
    /// `#NUM!`: a number that cannot be.
    Num,
    /// `#N/A`: no value available.
    NA,
    /// `#SPILL!`: a result that has no room.
    Spill,
    /// `#CALC!`: a calculation that cannot be done.
    Calc,
}

impl ErrKind {
    /// All error values.
    pub const ALL: [Self; 9] = [
        Self::Null,
        Self::Div0,
        Self::Value,
        Self::Ref,
        Self::Name,
        Self::Num,
        Self::NA,
        Self::Spill,
        Self::Calc,
    ];

    /// The error values a cell can hold without a formula that gives them.
    pub const GIVEN: [Self; 7] = [
        Self::Null,
        Self::Div0,
        Self::Value,
        Self::Ref,
        Self::Name,
        Self::Num,
        Self::NA,
    ];

    /// The text of the error as Excel shows it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Null => "#NULL!",
            Self::Div0 => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::NA => "#N/A",
            Self::Spill => "#SPILL!",
            Self::Calc => "#CALC!",
        }
    }

    /// The text of the error as a file stores it for a result. The form is
    /// older than `#SPILL!` and `#CALC!`; Excel stores `#VALUE!` for those
    /// and shows the right one once it has calculated.
    pub const fn stored(self) -> &'static str {
        match self {
            Self::Spill | Self::Calc => Self::Value.as_str(),
            _ => self.as_str(),
        }
    }

    /// Reads the text of an error, in any case.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|e| e.as_str().eq_ignore_ascii_case(s))
    }

    /// The number `ERROR.TYPE` gives.
    pub const fn code(self) -> u8 {
        match self {
            Self::Null => 1,
            Self::Div0 => 2,
            Self::Value => 3,
            Self::Ref => 4,
            Self::Name => 5,
            Self::Num => 6,
            Self::NA => 7,
            Self::Spill => 9,
            Self::Calc => 14,
        }
    }
}

impl fmt::Display for ErrKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What kind of area a reference names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaKind {
    /// One cell, `B2`.
    Cell,
    /// A rectangle, `B2:C9`.
    Range,
    /// Whole columns, `B:C`.
    Cols,
    /// Whole rows, `2:9`.
    Rows,
}

/// A cell or a range as written in a formula.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// The kind of area.
    pub kind: AreaKind,
    /// The cells.
    pub range: Range,
    /// Whether the first column, first row, last column and last row are
    /// fixed with `$`.
    pub abs: [bool; 4],
}

impl Area {
    /// An area of one cell without `$`.
    pub fn cell(row: u32, col: u32) -> Self {
        Self {
            kind: AreaKind::Cell,
            range: Range {
                r1: row,
                c1: col,
                r2: row,
                c2: col,
            },
            abs: [false; 4],
        }
    }

    /// The same area moved by rows and columns; parts fixed with `$` stay.
    /// `None` if it would leave the sheet.
    pub fn shifted(&self, rows: i64, cols: i64) -> Option<Self> {
        let mv = |v: u32, d: i64, fixed: bool, max: u32| -> Option<u32> {
            if fixed {
                return Some(v);
            }
            let n = i64::from(v) + d;
            (0..i64::from(max)).contains(&n).then_some(n as u32)
        };
        let mut out = *self;
        let r = &self.range;
        match self.kind {
            AreaKind::Cols => {
                out.range.c1 = mv(r.c1, cols, self.abs[0], MAX_COLS)?;
                out.range.c2 = mv(r.c2, cols, self.abs[2], MAX_COLS)?;
            }
            AreaKind::Rows => {
                out.range.r1 = mv(r.r1, rows, self.abs[1], MAX_ROWS)?;
                out.range.r2 = mv(r.r2, rows, self.abs[3], MAX_ROWS)?;
            }
            AreaKind::Cell | AreaKind::Range => {
                out.range.c1 = mv(r.c1, cols, self.abs[0], MAX_COLS)?;
                out.range.r1 = mv(r.r1, rows, self.abs[1], MAX_ROWS)?;
                out.range.c2 = mv(r.c2, cols, self.abs[2], MAX_COLS)?;
                out.range.r2 = mv(r.r2, rows, self.abs[3], MAX_ROWS)?;
            }
        }
        if out.range.r1 > out.range.r2 {
            std::mem::swap(&mut out.range.r1, &mut out.range.r2);
            out.abs.swap(1, 3);
        }
        if out.range.c1 > out.range.c2 {
            std::mem::swap(&mut out.range.c1, &mut out.range.c2);
            out.abs.swap(0, 2);
        }
        Some(out)
    }
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = |b: bool| if b { "$" } else { "" };
        let r = &self.range;
        let a = &self.abs;
        match self.kind {
            AreaKind::Cell => write!(f, "{}{}{}{}", d(a[0]), col_name(r.c1), d(a[1]), r.r1 + 1),
            AreaKind::Range => write!(
                f,
                "{}{}{}{}:{}{}{}{}",
                d(a[0]),
                col_name(r.c1),
                d(a[1]),
                r.r1 + 1,
                d(a[2]),
                col_name(r.c2),
                d(a[3]),
                r.r2 + 1
            ),
            AreaKind::Cols => write!(
                f,
                "{}{}:{}{}",
                d(a[0]),
                col_name(r.c1),
                d(a[2]),
                col_name(r.c2)
            ),
            AreaKind::Rows => write!(f, "{}{}:{}{}", d(a[1]), r.r1 + 1, d(a[3]), r.r2 + 1),
        }
    }
}

/// The sheet in front of a `!`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SheetRef {
    /// One sheet.
    One(String),
    /// All sheets from the first to the last, `Jan:Dec!B2`.
    Span(String, String),
}

/// A reference to cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    /// The sheet, if one is named.
    pub sheet: Option<SheetRef>,
    /// The cells.
    pub area: Area,
}

/// A special part of a table, written `[#Headers]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableItem {
    /// `#All`: headers, data and totals.
    All,
    /// `#Data`: the data rows.
    Data,
    /// `#Headers`: the header row.
    Headers,
    /// `#Totals`: the totals row.
    Totals,
    /// `#This Row` or `@`: the row of the formula.
    ThisRow,
}

impl TableItem {
    /// The spelling in a formula.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "#All",
            Self::Data => "#Data",
            Self::Headers => "#Headers",
            Self::Totals => "#Totals",
            Self::ThisRow => "#This Row",
        }
    }

    /// Reads the spelling, in any case.
    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::All,
            Self::Data,
            Self::Headers,
            Self::Totals,
            Self::ThisRow,
        ]
        .into_iter()
        .find(|i| i.as_str().eq_ignore_ascii_case(s.trim()))
    }
}

/// A reference into a table, `Sales[[#Totals],[Amount]]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRef {
    /// The table. Empty inside the table itself, where `[@Amount]` is enough.
    pub table: String,
    /// The special parts named. Empty means the data rows.
    pub items: Vec<TableItem>,
    /// The first and the last column named. `None` means all columns.
    pub columns: Option<(String, String)>,
}

impl TableRef {
    /// Whether it names one cell: one column of the row of the formula, of
    /// the headers or of the totals.
    pub fn is_one_cell(&self) -> bool {
        matches!(
            self.items[..],
            [TableItem::ThisRow | TableItem::Headers | TableItem::Totals]
        ) && self.columns.as_ref().is_some_and(|(a, b)| a == b)
    }
}

/// An operator with one operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    /// `-x`
    Neg,
    /// `+x`
    Pos,
    /// `x%`
    Percent,
    /// `@x`: the one value in the row or column of the formula.
    Implicit,
    /// `x#`: the whole result that spilled from a cell.
    Spill,
}

/// An operator with two operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `a:b`: the range that holds both.
    Range,
    /// `a,b` in parentheses: both ranges.
    Union,
    /// `a b`: the cells both share.
    Intersect,
}

impl BinOp {
    /// The spelling in a formula.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Pow => "^",
            Self::Concat => "&",
            Self::Eq => "=",
            Self::Ne => "<>",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Range => ":",
            Self::Union => ",",
            Self::Intersect => " ",
        }
    }

    /// How tightly the operator binds; higher binds tighter.
    pub const fn precedence(self) -> u8 {
        match self {
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge => 1,
            Self::Concat => 2,
            Self::Add | Self::Sub => 3,
            Self::Mul | Self::Div => 4,
            Self::Pow => 5,
            Self::Union => 8,
            Self::Intersect => 9,
            Self::Range => 10,
        }
    }
}

/// A formula as a tree.
#[derive(Debug)]
pub enum Expr {
    /// A number.
    Num(f64),
    /// A text.
    Str(String),
    /// `TRUE` or `FALSE`.
    Bool(bool),
    /// An error value such as `#N/A`.
    Error(ErrKind),
    /// An argument left out, as the second in `IF(A1,,0)`.
    Missing,
    /// A reference to cells.
    Ref(Ref),
    /// A defined name, or a name bound by `LET` or `LAMBDA`.
    Name(String),
    /// A reference into a table.
    Table(TableRef),
    /// An operator with one operand.
    Unary(UnOp, Box<Expr>),
    /// An operator with two operands.
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// A parameter of a `LAMBDA` that may be left out, written `[name]`.
    Optional(String),
    /// A function handed over as a value, as `SUM` in `BYROW(A1:C9,SUM)`.
    Func(String),
    /// A function call.
    Call(String, Vec<Expr>),
    /// A call of what another expression gives, as in `LAMBDA(x,x+1)(5)`.
    Apply(Box<Expr>, Vec<Expr>),
    /// A constant array, `{1,2;3,4}`, by rows.
    Array(Vec<Vec<Expr>>),
    /// An expression in parentheses.
    Paren(Box<Expr>),
}

/// A chain such as `A1+A1+…` is a tree as deep as the chain is long. It is
/// copied along its left side in a loop, so that a long one does not
/// exhaust the stack.
impl Clone for Expr {
    fn clone(&self) -> Self {
        let mut spine: Vec<&Self> = Vec::new();
        let mut e = self;
        while let Self::Unary(_, a) | Self::Paren(a) | Self::Binary(_, a, _) = e {
            spine.push(e);
            e = a;
        }
        let mut out = match e {
            Self::Num(n) => Self::Num(*n),
            Self::Str(s) => Self::Str(s.clone()),
            Self::Bool(b) => Self::Bool(*b),
            Self::Error(k) => Self::Error(*k),
            Self::Ref(r) => Self::Ref(r.clone()),
            Self::Name(n) => Self::Name(n.clone()),
            Self::Table(t) => Self::Table(t.clone()),
            Self::Optional(n) => Self::Optional(n.clone()),
            Self::Func(n) => Self::Func(n.clone()),
            Self::Call(n, args) => Self::Call(n.clone(), args.clone()),
            Self::Apply(f, args) => Self::Apply(f.clone(), args.clone()),
            Self::Array(rows) => Self::Array(rows.clone()),
            // The others are on the left side, which ended here.
            _ => Self::Missing,
        };
        for e in spine.into_iter().rev() {
            out = match e {
                Self::Unary(op, _) => Self::Unary(*op, Box::new(out)),
                Self::Binary(op, _, b) => Self::Binary(*op, Box::new(out), b.clone()),
                _ => Self::Paren(Box::new(out)),
            };
        }
        out
    }
}

impl PartialEq for Expr {
    fn eq(&self, other: &Self) -> bool {
        let mut stack = vec![(self, other)];
        while let Some(pair) = stack.pop() {
            let same = match pair {
                (Self::Num(a), Self::Num(b)) => a == b,
                (Self::Str(a), Self::Str(b))
                | (Self::Name(a), Self::Name(b))
                | (Self::Optional(a), Self::Optional(b))
                | (Self::Func(a), Self::Func(b)) => a == b,
                (Self::Bool(a), Self::Bool(b)) => a == b,
                (Self::Error(a), Self::Error(b)) => a == b,
                (Self::Missing, Self::Missing) => true,
                (Self::Ref(a), Self::Ref(b)) => a == b,
                (Self::Table(a), Self::Table(b)) => a == b,
                (Self::Paren(a), Self::Paren(b)) => {
                    stack.push((a, b));
                    true
                }
                (Self::Unary(p, a), Self::Unary(q, b)) => {
                    stack.push((a, b));
                    p == q
                }
                (Self::Binary(p, a, b), Self::Binary(q, c, d)) => {
                    stack.push((a, c));
                    stack.push((b, d));
                    p == q
                }
                (Self::Call(n, a), Self::Call(m, b)) => {
                    stack.extend(a.iter().zip(b));
                    n == m && a.len() == b.len()
                }
                (Self::Apply(f, a), Self::Apply(g, b)) => {
                    stack.push((f, g));
                    stack.extend(a.iter().zip(b));
                    a.len() == b.len()
                }
                (Self::Array(a), Self::Array(b)) => {
                    stack.extend(a.iter().flatten().zip(b.iter().flatten()));
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.len() == y.len())
                }
                _ => false,
            };
            if !same {
                return false;
            }
        }
        true
    }
}

impl Expr {
    /// Calls `f` on this expression and on every part of it. The walk uses no
    /// recursion, so deep formulas cannot exhaust the stack.
    pub fn walk<'a>(&'a self, mut f: impl FnMut(&'a Expr)) {
        let mut stack = vec![self];
        while let Some(e) = stack.pop() {
            f(e);
            match e {
                Self::Unary(_, a) | Self::Paren(a) => stack.push(a),
                Self::Binary(_, a, b) => {
                    stack.push(b);
                    stack.push(a);
                }
                Self::Call(_, args) => stack.extend(args.iter().rev()),
                Self::Apply(a, args) => {
                    stack.extend(args.iter().rev());
                    stack.push(a);
                }
                Self::Array(rows) => stack.extend(rows.iter().flatten().rev()),
                _ => {}
            }
        }
    }

    /// Calls `f` on every part, with the right to change it. No recursion.
    pub fn walk_mut(&mut self, f: &mut impl FnMut(&mut Expr)) {
        let mut stack: Vec<&mut Expr> = vec![self];
        while let Some(e) = stack.pop() {
            f(e);
            match e {
                Self::Unary(_, a) | Self::Paren(a) => stack.push(a),
                Self::Binary(_, a, b) => {
                    stack.push(b);
                    stack.push(a);
                }
                Self::Call(_, args) => stack.extend(args.iter_mut().rev()),
                Self::Apply(a, args) => {
                    stack.extend(args.iter_mut().rev());
                    stack.push(a);
                }
                Self::Array(rows) => stack.extend(rows.iter_mut().flatten().rev()),
                _ => {}
            }
        }
    }

    /// The expression without parentheses around it.
    pub fn unparen(&self) -> &Self {
        let mut e = self;
        while let Self::Paren(inner) = e {
            e = inner;
        }
        e
    }
}

/// How a formula is written out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// As a person types it in Excel.
    Display,
    /// As it is stored in a file: newer functions carry their prefix, names
    /// bound by `LET` carry theirs, table references are written in full.
    File,
}

/// Writes formulas as text.
pub struct Printer<'a> {
    /// The dialect.
    pub dialect: Dialect,
    /// The table the formula stands in, used for `[@Column]`.
    pub this_table: Option<&'a str>,
    /// Gives the prefix a function needs in a file, such as `_xlfn.`.
    pub prefix: &'a dyn Fn(&str) -> &'static str,
}

impl Printer<'_> {
    /// The formula as text, without a leading `=`.
    pub fn print(&self, e: &Expr) -> String {
        let mut out = String::new();
        let mut scopes: Vec<String> = Vec::new();
        self.expr(e, &mut out, &mut scopes);
        out
    }

    fn expr(&self, e: &Expr, out: &mut String, scopes: &mut Vec<String>) {
        match e {
            Expr::Num(n) => out.push_str(&fmt_number(*n)),
            Expr::Str(s) => {
                out.push('"');
                out.push_str(&s.replace('"', "\"\""));
                out.push('"');
            }
            Expr::Bool(b) => out.push_str(if *b { "TRUE" } else { "FALSE" }),
            Expr::Error(k) => out.push_str(k.as_str()),
            Expr::Missing => {}
            Expr::Ref(r) => {
                match &r.sheet {
                    Some(SheetRef::One(s)) => {
                        out.push_str(&quote_sheet(s));
                        out.push('!');
                    }
                    Some(SheetRef::Span(a, b)) => {
                        let plain = quote_sheet(a) == *a && quote_sheet(b) == *b;
                        if plain {
                            let _ = write!(out, "{a}:{b}!");
                        } else {
                            let _ = write!(
                                out,
                                "'{}:{}'!",
                                a.replace('\'', "''"),
                                b.replace('\'', "''")
                            );
                        }
                    }
                    None => {}
                }
                let _ = write!(out, "{}", r.area);
            }
            Expr::Name(n) => {
                if self.dialect == Dialect::File
                    && scopes
                        .iter()
                        .any(|s| crate::formula::value::same_name(s, n))
                {
                    out.push_str("_xlpm.");
                }
                // `Sheet!Name` is the name of a sheet.
                match n.rsplit_once('!') {
                    Some((sheet, name)) => {
                        out.push_str(&quote_sheet(sheet));
                        out.push('!');
                        out.push_str(name);
                    }
                    None => out.push_str(n),
                }
            }
            Expr::Optional(n) => {
                if self.dialect == Dialect::File {
                    out.push_str("_xlop.");
                    out.push_str(n);
                } else {
                    let _ = write!(out, "[{n}]");
                }
            }
            Expr::Func(n) => {
                if self.dialect == Dialect::File {
                    out.push_str("_xleta.");
                }
                out.push_str(n);
            }
            Expr::Apply(f, args) => {
                self.expr(f, out, scopes);
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    self.expr(a, out, scopes);
                }
                out.push(')');
            }
            Expr::Table(t) => self.table(t, out),
            Expr::Unary(op, a) => match op {
                UnOp::Neg => {
                    out.push('-');
                    self.expr(a, out, scopes);
                }
                UnOp::Pos => {
                    out.push('+');
                    self.expr(a, out, scopes);
                }
                UnOp::Percent => {
                    // 5%%% leans to the left as well.
                    let mut inner = a;
                    let mut more = 1;
                    while let Expr::Unary(UnOp::Percent, a) = &**inner {
                        inner = a;
                        more += 1;
                    }
                    self.expr(inner, out, scopes);
                    out.extend(std::iter::repeat_n('%', more));
                }
                UnOp::Implicit => {
                    if self.dialect == Dialect::File {
                        out.push_str("_xlfn.SINGLE(");
                        self.expr(a, out, scopes);
                        out.push(')');
                    } else {
                        out.push('@');
                        self.expr(a, out, scopes);
                    }
                }
                UnOp::Spill => {
                    if self.dialect == Dialect::File {
                        out.push_str("_xlfn.ANCHORARRAY(");
                        self.expr(a, out, scopes);
                        out.push(')');
                    } else {
                        self.expr(a, out, scopes);
                        out.push('#');
                    }
                }
            },
            Expr::Binary(..) => {
                // Long chains such as `A1+A2+…` lean to the left: walk that
                // side in a loop, so their length does not cost stack.
                let mut spine = Vec::new();
                let mut cur = e;
                while let Expr::Binary(op, a, b) = cur {
                    spine.push((*op, b));
                    cur = a;
                }
                self.expr(cur, out, scopes);
                for (op, b) in spine.into_iter().rev() {
                    out.push_str(op.as_str());
                    self.expr(b, out, scopes);
                }
            }
            Expr::Call(name, args)
                if self.dialect != Dialect::File
                    && matches!(&args[..], [Expr::Ref(r)] if r.area.kind != AreaKind::Cell)
                    && name.starts_with("_TRO_") =>
            {
                let mut range = String::new();
                self.expr(&args[0], &mut range, scopes);
                let dots = match name.as_str() {
                    "_TRO_ALL" => ".:.",
                    "_TRO_LEADING" => ".:",
                    _ => ":.",
                };
                // The last colon; another one may stand in the names of sheets.
                match range.rsplit_once(':') {
                    Some((from, to)) => {
                        out.push_str(from);
                        out.push_str(dots);
                        out.push_str(to);
                    }
                    None => out.push_str(&range),
                }
            }
            Expr::Call(name, args) => {
                let upper = name.to_ascii_uppercase();
                if self.dialect == Dialect::File {
                    out.push_str((self.prefix)(&upper));
                }
                // A prefix kept from the file is written as Excel writes it.
                let mut bare = upper.as_str();
                while let Some(dot) = bare.find('.').filter(|_| bare.starts_with("_XL")) {
                    out.push_str(&bare[..=dot].to_ascii_lowercase());
                    bare = &bare[dot + 1..];
                }
                out.push_str(bare);
                out.push('(');
                let binds = matches!(upper.as_str(), "LET" | "LAMBDA");
                let before = scopes.len();
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let is_binder = binds
                        && match upper.as_str() {
                            "LET" => i % 2 == 0 && i + 1 < args.len(),
                            _ => i + 1 < args.len(),
                        };
                    if is_binder {
                        if let Expr::Name(n) | Expr::Optional(n) = a {
                            scopes.push(n.clone());
                        }
                    }
                    self.expr(a, out, scopes);
                }
                scopes.truncate(before);
                out.push(')');
            }
            Expr::Array(rows) => {
                out.push('{');
                for (i, row) in rows.iter().enumerate() {
                    if i > 0 {
                        out.push(';');
                    }
                    for (j, v) in row.iter().enumerate() {
                        if j > 0 {
                            out.push(',');
                        }
                        self.expr(v, out, scopes);
                    }
                }
                out.push('}');
            }
            Expr::Paren(a) => {
                out.push('(');
                self.expr(a, out, scopes);
                out.push(')');
            }
        }
    }

    fn table(&self, t: &TableRef, out: &mut String) {
        let name = if t.table.is_empty() {
            self.this_table.unwrap_or("")
        } else {
            &t.table
        };
        let col = |c: &str| {
            let mut s = String::from("[");
            for ch in c.chars() {
                if matches!(ch, '[' | ']' | '#' | '\'' | '@') {
                    s.push('\'');
                }
                s.push(ch);
            }
            s.push(']');
            s
        };
        if self.dialect == Dialect::Display || t.table.is_empty() && self.this_table.is_none() {
            out.push_str(&t.table);
        } else {
            out.push_str(name);
        }
        let mut parts: Vec<String> = t
            .items
            .iter()
            .map(|i| format!("[{}]", i.as_str()))
            .collect();
        if let Some((a, b)) = &t.columns {
            if a == b {
                parts.push(col(a));
            } else {
                parts.push(format!("{}:{}", col(a), col(b)));
            }
        }
        match parts.len() {
            0 => out.push_str("[]"),
            1 if !parts[0].contains("]:[") => out.push_str(&parts[0]),
            _ => {
                out.push('[');
                out.push_str(&parts.join(","));
                out.push(']');
            }
        }
    }
}

/// A number as it is written in a formula: the shortest text that reads back
/// as the same number.
pub fn fmt_number(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let s = format!("{n}");
    // Rust never writes an exponent with `{}`; very large and very small
    // numbers are shorter and safer with one.
    if s.len() > 20 {
        // Excel writes the sign of the exponent always.
        let e = format!("{n:E}");
        return if e.contains("E-") {
            e
        } else {
            e.replace('E', "E+")
        };
    }
    s
}

/// A printer for display, without prefixes.
pub fn display(e: &Expr) -> String {
    Printer {
        dialect: Dialect::Display,
        this_table: None,
        prefix: &|_| "",
    }
    .print(e)
}
