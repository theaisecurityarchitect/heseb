//! The conditions of `SUMIF`, `COUNTIF` and their relatives: `">5"`,
//! `"<>done"`, `"a*"`.

use std::cmp::Ordering;

use crate::formula::ast::ErrKind;
use crate::formula::order::{self, Asked};
use crate::formula::value::{
    Value, length, long, num_cmp, parse_number, same_start, text_cmp_counted,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
enum Operand {
    Num(f64),
    Text(Words),
    Bool(bool),
    /// Nothing after the operator. The flag says whether an empty text
    /// counts as blank too.
    Blank(bool),
    Err(ErrKind),
}

/// A text a condition names.
#[derive(Debug, Clone, PartialEq)]
struct Words {
    /// In lower case.
    lower: String,
    wild: Wild,
    /// With each character as the one Excel may take it for.
    twin: Wild,
}

impl Words {
    fn new(lower: String) -> Self {
        let chars: Vec<char> = lower.chars().collect();
        Self {
            wild: Wild::new(&chars),
            twin: Wild::new(&order::folded(&lower, true).collect::<Vec<_>>()),
            lower,
        }
    }
}

/// A condition on one cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Criteria {
    op: Op,
    operand: Operand,
    /// The text as written that a cell has to hold, where nothing in it
    /// stands for something else.
    plain: Option<String>,
}

impl Criteria {
    /// Reads a condition from the value given to the function.
    pub fn new(v: &Value) -> Self {
        let eq = |operand| Self {
            op: Op::Eq,
            operand,
            plain: None,
        };
        match v {
            Value::Num(n) => eq(Operand::Num(*n)),
            Value::Bool(b) => eq(Operand::Bool(*b)),
            Value::Err(e) => eq(Operand::Err(*e)),
            Value::Text(s) => {
                let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
                    (Op::Ge, r)
                } else if let Some(r) = s.strip_prefix("<=") {
                    (Op::Le, r)
                } else if let Some(r) = s.strip_prefix("<>") {
                    (Op::Ne, r)
                } else if let Some(r) = s.strip_prefix('>') {
                    (Op::Gt, r)
                } else if let Some(r) = s.strip_prefix('<') {
                    (Op::Lt, r)
                } else if let Some(r) = s.strip_prefix('=') {
                    (Op::Eq, r)
                } else {
                    (Op::Eq, &**s)
                };
                let operand = if rest.is_empty() {
                    Operand::Blank(rest.len() == s.len())
                } else if let Some(n) = parse_number(rest) {
                    Operand::Num(n)
                } else if rest.eq_ignore_ascii_case("TRUE") {
                    Operand::Bool(true)
                } else if rest.eq_ignore_ascii_case("FALSE") {
                    Operand::Bool(false)
                } else if let Some(e) = ErrKind::parse(rest) {
                    Operand::Err(e)
                } else {
                    let lower = rest.chars().take(255).flat_map(char::to_lowercase);
                    Operand::Text(Words::new(lower.collect()))
                };
                let text = matches!(&operand, Operand::Text(_)) && !rest.contains(['*', '?', '~']);
                Self {
                    op,
                    operand,
                    plain: text.then(|| rest.chars().take(255).collect()),
                }
            }
            // A reference to an empty cell stands for zero.
            _ => eq(Operand::Num(0.0)),
        }
    }

    /// Reads a condition of a database function. There a text without an
    /// operator asks for what begins with it.
    pub fn of_database(v: &Value) -> Self {
        let mut c = Self::new(v);
        if let (Value::Text(s), Op::Eq, Operand::Text(words)) = (v, c.op, &mut c.operand) {
            if !s.starts_with('=') {
                *words = Words::new(format!("{}*", words.lower));
                c.plain = None;
            }
        }
        c
    }

    /// Whether a cell meets the condition.
    pub fn matches(&self, v: &Value) -> bool {
        self.matches_counted(v, &mut 0)
    }

    /// The same; `work` grows by the steps it counts as because of long texts.
    pub fn matches_counted(&self, v: &Value, work: &mut u64) -> bool {
        let by_order = |o: Ordering| match self.op {
            Op::Eq => o == Ordering::Equal,
            Op::Ne => o != Ordering::Equal,
            Op::Lt => o == Ordering::Less,
            Op::Le => o != Ordering::Greater,
            Op::Gt => o == Ordering::Greater,
            Op::Ge => o != Ordering::Less,
        };
        match &self.operand {
            Operand::Num(n) => match v {
                Value::Num(x) => by_order(num_cmp(*x, *n)),
                Value::Text(t) if matches!(self.op, Op::Eq | Op::Ne) => {
                    *work += length(v) / 8;
                    let same = parse_number(t).is_some_and(|x| num_cmp(x, *n) == Ordering::Equal);
                    same == (self.op == Op::Eq)
                }
                _ => self.op == Op::Ne,
            },
            Operand::Text(words) => match v {
                Value::Text(t) => match self.op {
                    Op::Eq | Op::Ne => {
                        if let Some(p) = &self.plain {
                            let start = same_start(t, p);
                            let (mut x, mut y) = (
                                t[start..].chars().flat_map(char::to_lowercase),
                                p[start..].chars().flat_map(char::to_lowercase),
                            );
                            let mut seen = 0usize;
                            let same = loop {
                                seen += 1;
                                match (x.next(), y.next()) {
                                    (None, None) => break true,
                                    (a, b) if a != b => break false,
                                    _ => {}
                                }
                            };
                            *work += start as u64 / 32 + long(seen) / 4;
                            if !same {
                                *work += order::check_texts(t, p, Ordering::Less, Asked::Same);
                            }
                            return same == (self.op == Op::Eq);
                        }
                        *work += length(v) / 8;
                        let text: Vec<char> = t.chars().flat_map(char::to_lowercase).collect();
                        let (fits, turns) = words.wild.fits(&text);
                        *work += long(turns) / 8;
                        if !(t.is_ascii() && words.lower.is_ascii()) {
                            let text: Vec<char> = order::folded(t, true).collect();
                            let (other, turns) = words.twin.fits(&text);
                            *work += (length(v) + long(turns)) / 8;
                            if other != fits {
                                order::note();
                            }
                        }
                        fits == (self.op == Op::Eq)
                    }
                    _ => {
                        let (order, cost) = text_cmp_counted(t, &words.lower);
                        *work += cost + order::check_texts(t, &words.lower, order, Asked::First);
                        by_order(order)
                    }
                },
                _ => self.op == Op::Ne,
            },
            Operand::Bool(b) => match v {
                Value::Bool(x) => by_order(x.cmp(b)),
                _ => self.op == Op::Ne,
            },
            Operand::Blank(text_too) => {
                let blank = match v {
                    Value::Empty => true,
                    Value::Text(t) => *text_too && t.is_empty(),
                    _ => false,
                };
                match self.op {
                    Op::Eq => blank,
                    Op::Ne => !matches!(v, Value::Empty),
                    _ => false,
                }
            }
            Operand::Err(e) => match v {
                Value::Err(x) => (x == e) == (self.op == Op::Eq),
                _ => self.op == Op::Ne,
            },
        }
    }
}

/// A piece of a pattern, so that an escaped star is not a star.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Piece {
    Any,
    One,
    Ch(char),
}

/// A pattern where `*` stands for any run of characters, `?` for one, and
/// `~` takes the next character as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Wild(Vec<Piece>);

impl Wild {
    /// Reads a pattern, which is expected in lower case.
    pub fn new(pattern: &[char]) -> Self {
        let mut toks = Vec::with_capacity(pattern.len());
        let mut i = 0;
        while i < pattern.len() {
            match pattern[i] {
                '~' if i + 1 < pattern.len() && matches!(pattern[i + 1], '*' | '?' | '~') => {
                    toks.push(Piece::Ch(pattern[i + 1]));
                    i += 1;
                }
                '*' => toks.push(Piece::Any),
                '?' => toks.push(Piece::One),
                c => toks.push(Piece::Ch(c)),
            }
            i += 1;
        }
        Self(toks)
    }

    /// Whether a text in lower case fits, and how many characters were
    /// looked at, where going back counts again.
    pub fn fits(&self, text: &[char]) -> (bool, usize) {
        walk(&self.0, text)
    }
}

fn walk(toks: &[Piece], text: &[char]) -> (bool, usize) {
    use Piece as T;
    // The classic two-pointer walk with one point to fall back to.
    let (mut p, mut t) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    let mut turns = 0usize;
    let fits = loop {
        if t >= text.len() {
            break toks[p.min(toks.len())..].iter().all(|x| *x == T::Any);
        }
        turns += 1;
        match toks.get(p) {
            Some(T::Ch(c)) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            Some(T::One) => {
                p += 1;
                t += 1;
            }
            Some(T::Any) => {
                star = Some(p);
                mark = t;
                p += 1;
            }
            _ => match star {
                Some(s) => {
                    p = s + 1;
                    mark += 1;
                    t = mark;
                }
                None => break false,
            },
        }
    };
    (fits, turns)
}

/// Whether a text holds wildcards.
pub fn has_wildcards(s: &str) -> bool {
    s.contains(['*', '?', '~'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(c: &str, v: Value) -> bool {
        Criteria::new(&Value::text(c)).matches(&v)
    }

    #[test]
    fn conditions() {
        assert!(m(">5", Value::Num(6.0)));
        assert!(!m(">5", Value::Num(5.0)));
        assert!(m("<>5", Value::text("x")));
        assert!(m("<>5", Value::Empty));
        assert!(m("5", Value::text("5")));
        assert!(m("a*", Value::text("Apple")));
        assert!(!m("a*", Value::text("Banana")));
        assert!(m("?pple", Value::text("apple")));
        assert!(m("a~*", Value::text("a*")));
        assert!(!m("a~*", Value::text("ab")));
        assert!(m("", Value::Empty));
        assert!(m("", Value::text("")));
        assert!(m("=", Value::Empty));
        assert!(!m("=", Value::text("")));
        assert!(m("<>", Value::Num(1.0)));
        assert!(!m("<>", Value::Empty));
        assert!(m("<>done", Value::Num(1.0)));
        assert!(m(">=m", Value::text("north")));
        assert!(m("TRUE", Value::Bool(true)));
        assert!(m("#N/A", Value::Err(ErrKind::NA)));
        assert!(Criteria::new(&Value::Num(3.0)).matches(&Value::Num(3.0)));
        assert!(m(">2026-01-01", Value::Num(46_374.0)));
    }

    #[test]
    fn wildcards_do_not_blow_up() {
        let p: Vec<char> = "*a*a*a*a*a*a*a*a*a*b".chars().collect();
        let t: Vec<char> = "a".repeat(2000).chars().collect();
        assert!(!Wild::new(&p).fits(&t).0);
    }
}
