//! The conditions of `SUMIF`, `COUNTIF` and their relatives: `">5"`,
//! `"<>done"`, `"a*"`.

use std::cmp::Ordering;

use crate::formula::ast::ErrKind;
use crate::formula::value::{Value, length, num_cmp, parse_number, text_cmp};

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
    Text(Vec<char>),
    Bool(bool),
    /// Nothing after the operator. The flag says whether an empty text
    /// counts as blank too.
    Blank(bool),
    Err(ErrKind),
}

/// A condition on one cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Criteria {
    op: Op,
    operand: Operand,
}

impl Criteria {
    /// Reads a condition from the value given to the function.
    pub fn new(v: &Value) -> Self {
        let eq = |operand| Self {
            op: Op::Eq,
            operand,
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
                    Operand::Text(
                        rest.chars()
                            .take(255)
                            .flat_map(char::to_lowercase)
                            .collect(),
                    )
                };
                Self { op, operand }
            }
            // A reference to an empty cell stands for zero.
            _ => eq(Operand::Num(0.0)),
        }
    }

    /// Reads a condition of a database function. There a text without an
    /// operator asks for what begins with it.
    pub fn of_database(v: &Value) -> Self {
        let mut c = Self::new(v);
        if let (Value::Text(s), Op::Eq, Operand::Text(pattern)) = (v, c.op, &mut c.operand) {
            if !s.starts_with('=') {
                pattern.push('*');
            }
        }
        c
    }

    /// The steps that asking a cell counts as, beside one.
    pub fn cost(&self, v: &Value) -> u64 {
        match &self.operand {
            Operand::Text(p) => length(v) / 8 * (1 + p.len() as u64 / 8),
            _ => length(v) / 8,
        }
    }

    /// Whether a cell meets the condition.
    pub fn matches(&self, v: &Value) -> bool {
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
                    let same = parse_number(t).is_some_and(|x| num_cmp(x, *n) == Ordering::Equal);
                    same == (self.op == Op::Eq)
                }
                _ => self.op == Op::Ne,
            },
            Operand::Text(pattern) => match v {
                Value::Text(t) => match self.op {
                    Op::Eq | Op::Ne => {
                        let text: Vec<char> = t.chars().flat_map(char::to_lowercase).collect();
                        wildcard_match(pattern, &text) == (self.op == Op::Eq)
                    }
                    _ => {
                        let p: String = pattern.iter().collect();
                        by_order(text_cmp(t, &p))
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

/// Whether `text` fits `pattern`, where `*` stands for any run of characters,
/// `?` for one, and `~` takes the next character as it is. Both sides are
/// expected in lower case.
pub fn wildcard_match(pattern: &[char], text: &[char]) -> bool {
    // Pattern as tokens, so that an escaped star is not a star.
    #[derive(Clone, Copy, PartialEq)]
    enum T {
        Any,
        One,
        Ch(char),
    }
    let mut toks = Vec::with_capacity(pattern.len());
    let mut i = 0;
    while i < pattern.len() {
        match pattern[i] {
            '~' if i + 1 < pattern.len() && matches!(pattern[i + 1], '*' | '?' | '~') => {
                toks.push(T::Ch(pattern[i + 1]));
                i += 1;
            }
            '*' => toks.push(T::Any),
            '?' => toks.push(T::One),
            c => toks.push(T::Ch(c)),
        }
        i += 1;
    }
    // The classic two-pointer walk with one point to fall back to.
    let (mut p, mut t) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while t < text.len() {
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
                None => return false,
            },
        }
    }
    toks[p.min(toks.len())..].iter().all(|x| *x == T::Any)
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
        assert!(!wildcard_match(&p, &t));
    }
}
