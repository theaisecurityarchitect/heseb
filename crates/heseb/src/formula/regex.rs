//! Regular expressions as Excel reads them, in the manner of PCRE2.
//!
//! Only what is certain is answered. Where a pattern uses something rare,
//! [`Not::Unsure`] says so and the formula is left to Excel. A pattern becomes a short program, which runs with a stack
//! of its own: neither patterns nor texts can exhaust the stack of the thread,
//! and the steps are counted.

use std::collections::HashMap;

use super::letters::{self, Class, folded};

/// Why there is no answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Not {
    /// The question is left to Excel, for this reason.
    Unsure(String),
    /// The pattern or the replacement cannot be read, which is an error.
    Valid,
}

type Res<T> = Result<T, Not>;

fn unsure<T>(why: &str) -> Res<T> {
    Err(Not::Unsure(why.to_owned()))
}

const fn wrong<T>() -> Res<T> {
    Err(Not::Valid)
}

/// How deep groups may lie in each other.
const MAX_DEPTH: usize = 40;
/// How long a program may be, after repeats are written out.
const MAX_PROGRAM: usize = 50_000;
/// The most bytes a pattern may need in PCRE2, which refuses more than 64 KB
/// in its usual form.
const MAX_SIZE: usize = 60_000;
/// How many places to return to are kept.
const MAX_STACK: usize = 1_000_000;
/// How many places of groups are kept for all matches together.
const MAX_KEPT: usize = 1_000_000;
/// Why a class within a class is not answered.
const NESTED: &str = "the pattern has a class in brackets within another";
/// How often a pattern may repeat something by number.
const MAX_REPEAT: u32 = 65_535;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Digit,
    Word,
    Space,
    Horizontal,
    Vertical,
    Blank,
    Alpha,
    Alnum,
    Upper,
    Lower,
    Punct,
    Xdigit,
    Cntrl,
    Print,
    Graph,
    Ascii,
    /// `\p{L&}`; also `\p{Lu}` and the like without regard to case.
    Cased,
    /// `\p{Lt}`.
    Title,
    Number,
    Punctuation,
    Symbol,
    Any,
}

impl Kind {
    fn holds(self, c: char) -> Res<bool> {
        match self {
            Self::Horizontal => {
                return Ok(matches!(
                    c,
                    ' ' | '\t' | '\u{a0}' | '\u{1680}' | '\u{180e}' | '\u{2000}'
                        ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
                ));
            }
            Self::Vertical => {
                return Ok(matches!(
                    c,
                    '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
                ));
            }
            Self::Space if !c.is_ascii() => {
                return Ok(Self::Horizontal.holds(c)? || Self::Vertical.holds(c)?);
            }
            Self::Blank => return Self::Horizontal.holds(c),
            Self::Ascii => return Ok(c.is_ascii()),
            Self::Any => return Ok(true),
            _ => {}
        }
        if c.is_ascii() {
            match self {
                Self::Space => return Ok(matches!(c, ' ' | '\t'..='\r')),
                Self::Punct => return Ok(c.is_ascii_punctuation()),
                Self::Xdigit => return Ok(c.is_ascii_hexdigit()),
                _ => {}
            }
        }
        let Some(class) = letters::class(c) else {
            return unsure(&format!(
                "whether \"{c}\" belongs to a class such as \\w or \\d is not known"
            ));
        };
        let cased = matches!(class, Class::Upper | Class::Lower);
        let letter = cased || class == Class::Letter;
        let number = matches!(class, Class::Digit | Class::Number);
        let punctuation = matches!(class, Class::Punctuation | Class::Joiner);
        Ok(match self {
            Self::Digit => class == Class::Digit,
            Self::Word => letter || number || matches!(class, Class::Mark | Class::Joiner),
            Self::Alpha => letter,
            Self::Alnum => letter || number,
            Self::Upper => class == Class::Upper,
            Self::Lower => class == Class::Lower,
            Self::Cased => cased || letters::title(c),
            Self::Title => letters::title(c),
            Self::Number => number,
            Self::Punct | Self::Punctuation => punctuation,
            Self::Symbol => class == Class::Symbol,
            // Signs of double width count in newer versions.
            Self::Xdigit if ('\u{ff10}'..='\u{ff46}').contains(&c) => {
                return unsure(
                    "whether a sign of double width is a hexadecimal digit is not known",
                );
            }
            Self::Xdigit => false,
            Self::Cntrl => class == Class::Control,
            Self::Print => class != Class::Control && !matches!(c, '\u{2028}' | '\u{2029}'),
            Self::Graph => !matches!(class, Class::Control | Class::Space),
            Self::Horizontal
            | Self::Vertical
            | Self::Space
            | Self::Blank
            | Self::Ascii
            | Self::Any => unreachable!("answered above"),
        })
    }
}

/// Whether two characters are the same, with or without regard to case.
fn same(a: char, b: char, fold: bool) -> bool {
    a == b || fold && folded(a) == folded(b)
}

#[derive(Debug, Clone, Copy)]
enum Item {
    Range(char, char),
    Kind(Kind, bool),
}

#[derive(Debug)]
struct Set {
    not: bool,
    fold: bool,
    /// What it names one by one, in order and without overlaps.
    ranges: Vec<(char, char)>,
    kinds: Vec<(Kind, bool)>,
    /// The steps that asking it counts as.
    cost: u64,
}

impl Set {
    fn new(not: bool, fold: bool, items: Vec<Item>) -> Self {
        let mut ranges = Vec::new();
        let mut kinds = Vec::new();
        for i in items {
            match i {
                Item::Range(a, b) => ranges.push((a, b)),
                Item::Kind(k, n) if !kinds.contains(&(k, n)) => kinds.push((k, n)),
                Item::Kind(..) => {}
            }
        }
        ranges.sort_unstable();
        let mut merged: Vec<(char, char)> = Vec::new();
        for (a, b) in ranges {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        Self {
            not,
            fold,
            cost: 1 + kinds.len() as u64 / 4 + u64::from(fold) * 8,
            ranges: merged,
            kinds,
        }
    }

    fn names(&self, c: char) -> bool {
        let after = self.ranges.partition_point(|r| r.0 <= c);
        after > 0 && c <= self.ranges[after - 1].1
    }

    fn has(&self, c: char) -> Res<bool> {
        let mut found = self.names(c);
        if !found && self.fold {
            found = if c.is_ascii() && !matches!(c, 'k' | 'K' | 's' | 'S') {
                self.names(c.to_ascii_lowercase()) || self.names(c.to_ascii_uppercase())
            } else {
                letters::any_spelling(c, |v| self.names(v))
            };
        }
        for (k, not) in &self.kinds {
            if found {
                break;
            }
            found = k.holds(c)? != *not;
        }
        Ok(found != self.not)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    /// `^` without `(?m)`, and `\A`.
    Start,
    /// `^` with `(?m)`.
    LineStart,
    /// `$` without `(?m)`, and `\Z`.
    End,
    /// `$` with `(?m)`.
    LineEnd,
    /// `\z`.
    VeryEnd,
    Word,
    NotWord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Greed {
    Much,
    Little,
    Keep,
}

#[derive(Debug)]
enum Node {
    Char(char, bool),
    /// `.`; with `(?s)` also line breaks.
    Any(bool),
    /// By its number; a repeat does not copy it.
    Set(usize),
    Edge(Edge),
    Group(Option<usize>, Box<Node>),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, u32, Option<u32>, Greed),
    Look {
        behind: bool,
        not: bool,
        node: Box<Node>,
    },
    Atomic(Box<Node>),
    Back(usize, bool),
}

impl Node {
    /// How many characters it takes, if that is always the same.
    fn width(&self) -> Option<usize> {
        match self {
            Self::Char(..) | Self::Any(_) | Self::Set(_) => Some(1),
            Self::Edge(_) | Self::Look { .. } => Some(0),
            Self::Group(_, n) | Self::Atomic(n) => n.width(),
            Self::Cat(v) => v.iter().try_fold(0usize, |s, n| s.checked_add(n.width()?)),
            Self::Alt(v) => {
                let first = v.first()?.width()?;
                v.iter().all(|n| n.width() == Some(first)).then_some(first)
            }
            Self::Repeat(n, min, max, _) => (Some(*min) == *max)
                .then(|| n.width()?.checked_mul(*min as usize))
                .flatten(),
            Self::Back(..) => None,
        }
    }
}

// ---- reading

#[derive(Clone, Copy, Default)]
struct Flags {
    fold: bool,
    lines: bool,
    dot_all: bool,
    spaced: bool,
}

enum Ref {
    Number(usize),
    Name(String),
}

struct Parser<'a> {
    src: &'a [char],
    pos: usize,
    flags: Flags,
    groups: usize,
    names: HashMap<String, usize>,
    /// References to groups, and the groups they stand in; they are checked
    /// when all groups are known.
    refs: Vec<(Ref, Vec<usize>)>,
    open: Vec<usize>,
    sets: Vec<Set>,
    depth: usize,
    /// Whether the pattern names a line feed or a carriage return.
    breaks: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.src.get(self.pos).copied()
    }

    fn at(&self, n: usize) -> Option<char> {
        self.src.get(self.pos + n).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let yes = self.peek() == Some(c);
        self.pos += usize::from(yes);
        yes
    }

    fn eat_all(&mut self, s: &str) -> bool {
        let yes = s.chars().enumerate().all(|(i, c)| self.at(i) == Some(c));
        if yes {
            self.pos += s.chars().count();
        }
        yes
    }

    /// The alternatives up to the end of the group.
    fn alternatives(&mut self) -> Res<Node> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return unsure("the groups of the pattern lie too deep in each other");
        }
        let mut all = vec![self.sequence()?];
        while self.eat('|') {
            all.push(self.sequence()?);
        }
        self.depth -= 1;
        Ok(if all.len() == 1 {
            all.remove(0)
        } else {
            Node::Alt(all)
        })
    }

    fn skip_spaces(&mut self) {
        while self.flags.spaced {
            match self.peek() {
                Some(
                    ' '
                    | '\t'..='\r'
                    | '\u{85}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{2028}'
                    | '\u{2029}',
                ) => self.pos += 1,
                Some('#') => {
                    while self.peek().is_some_and(|c| !matches!(c, '\n' | '\r')) {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn sequence(&mut self) -> Res<Node> {
        let mut out = Vec::new();
        loop {
            self.skip_spaces();
            let Some(c) = self.peek() else { break };
            if c == '|' || c == ')' {
                break;
            }
            if self.eat_all("\\Q") {
                let before = out.len();
                while let Some(c) = self.peek() {
                    if self.eat_all("\\E") {
                        break;
                    }
                    self.pos += 1;
                    out.push(Node::Char(self.literal(c), self.flags.fold));
                }
                if out.len() == before {
                    self.nothing_quoted()?;
                }
                self.repeats(&mut out)?;
                continue;
            }
            if self.eat_all("\\E") {
                self.nothing_quoted()?;
                continue;
            }
            if let Some(node) = self.atom()? {
                out.push(node);
                self.repeats(&mut out)?;
            } else if !out.is_empty() && matches!(self.peek(), Some('*' | '+' | '?' | '{')) {
                return unsure("a quantifier stands behind a comment or a flag");
            }
        }
        Ok(if out.len() == 1 {
            out.remove(0)
        } else {
            Node::Cat(out)
        })
    }

    /// A quantifier behind quotes with nothing in them.
    fn nothing_quoted(&self) -> Res<()> {
        if matches!(self.peek(), Some('*' | '+' | '?' | '{')) {
            return unsure("a quantifier stands behind \\E");
        }
        Ok(())
    }

    /// Quantifiers behind the last thing read.
    fn repeats(&mut self, out: &mut Vec<Node>) -> Res<()> {
        self.skip_spaces();
        let Some((min, max)) = self.quantifier()? else {
            return Ok(());
        };
        let Some(node) = out.pop() else {
            return wrong();
        };
        if matches!(node, Node::Edge(_)) {
            return wrong();
        }
        if matches!(node, Node::Look { .. }) {
            return unsure("the pattern repeats something that takes no characters");
        }
        self.skip_spaces();
        let greed = if self.eat('?') {
            Greed::Little
        } else if self.eat('+') {
            Greed::Keep
        } else {
            Greed::Much
        };
        if greed == Greed::Keep && min == 0 && matches!(node, Node::Group(..) | Node::Atomic(_)) {
            // PCRE2 has a fault here: it misses matches of a\d?(,)?+1.
            return unsure("the pattern has a group with \"?+\" or the like");
        }
        out.push(Node::Repeat(Box::new(node), min, max, greed));
        self.skip_spaces();
        if self.quantifier()?.is_some() {
            return wrong();
        }
        Ok(())
    }

    fn quantifier(&mut self) -> Res<Option<(u32, Option<u32>)>> {
        let simple = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => return self.braces(),
            _ => return Ok(None),
        };
        self.pos += 1;
        Ok(Some(simple))
    }

    /// `{2}`, `{2,}`, `{2,5}`, `{,5}`; anything else in braces stands for itself.
    fn braces(&mut self) -> Res<Option<(u32, Option<u32>)>> {
        let rest = &self.src[self.pos + 1..];
        let end = rest
            .iter()
            .take_while(|c| c.is_ascii_digit() || matches!(c, ',' | ' ' | '\t'))
            .count();
        if rest.get(end) != Some(&'}') {
            return Ok(None);
        }
        let inner: String = rest[..end].iter().collect();
        let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
        let (min, max) = match inner.split_once(',') {
            None => (inner.trim(), Some(inner.trim())),
            Some((a, b)) => (a.trim(), Some(b.trim()).filter(|b| !b.is_empty())),
        };
        // `{,5}` is from none on, but `{,}` and `{}` are no numbers.
        if !digits(min)
            || !max.is_none_or(digits)
            || min.is_empty() && max.is_none_or(str::is_empty)
        {
            return Ok(None);
        }
        let min = if min.is_empty() { "0" } else { min };
        let number = |s: &str| match s.parse::<u32>() {
            Ok(n) if n <= MAX_REPEAT => Ok(n),
            _ => wrong(),
        };
        let min = number(min)?;
        let max = max.map(number).transpose()?;
        if max.is_some_and(|m| m < min) {
            return wrong();
        }
        self.pos += end + 2;
        Ok(Some((min, max)))
    }

    /// One thing, or nothing where only a flag changes.
    fn atom(&mut self) -> Res<Option<Node>> {
        let Some(c) = self.peek() else {
            return Ok(None);
        };
        if matches!(c, '*' | '+' | '?') || c == '{' && self.quantifier()?.is_some() {
            return wrong();
        }
        self.pos += 1;
        let fold = self.flags.fold;
        Ok(Some(match c {
            '.' => Node::Any(self.flags.dot_all),
            '^' if self.flags.lines => Node::Edge(Edge::LineStart),
            '^' => Node::Edge(Edge::Start),
            '$' if self.flags.lines => Node::Edge(Edge::LineEnd),
            '$' => Node::Edge(Edge::End),
            '[' => {
                if self.posix_end().is_some() {
                    return wrong();
                }
                let set = self.set()?;
                self.keep(set)
            }
            '(' => return self.group(),
            '\\' => self.escape()?,
            c => Node::Char(self.literal(c), fold),
        }))
    }

    fn group(&mut self) -> Res<Option<Node>> {
        let before = self.flags;
        if self.peek() == Some('*') {
            return unsure("the pattern uses a verb such as (*SKIP)");
        }
        if !self.eat('?') {
            return self.capture(None, before).map(Some);
        }
        if self.eat('#') {
            while let Some(c) = self.peek() {
                self.pos += 1;
                if c == ')' {
                    return Ok(None);
                }
            }
            return wrong();
        }
        let look = |behind, not, node| Node::Look {
            behind,
            not,
            node: Box::new(node),
        };
        let node = if self.eat(':') {
            Node::Group(None, Box::new(self.alternatives()?))
        } else if self.eat('>') {
            Node::Atomic(Box::new(self.alternatives()?))
        } else if self.eat('=') {
            look(false, false, self.alternatives()?)
        } else if self.eat('!') {
            look(false, true, self.alternatives()?)
        } else if self.eat_all("<=") {
            look(true, false, self.alternatives()?)
        } else if self.eat_all("<!") {
            look(true, true, self.alternatives()?)
        } else if self.eat_all("P<") || self.eat('<') {
            let name = self.name('>')?;
            return self.capture(Some(name), before).map(Some);
        } else if self.eat('\'') {
            let name = self.name('\'')?;
            return self.capture(Some(name), before).map(Some);
        } else if self.eat_all("P=") {
            let name = self.name(')')?;
            return Ok(Some(self.back(Ref::Name(name))));
        } else {
            return self.inline_flags(before);
        };
        self.close(before)?;
        Ok(Some(node))
    }

    fn close(&mut self, before: Flags) -> Res<()> {
        if !self.eat(')') {
            return wrong();
        }
        self.flags = before;
        Ok(())
    }

    fn capture(&mut self, name: Option<String>, before: Flags) -> Res<Node> {
        self.groups += 1;
        let n = self.groups;
        if let Some(name) = name {
            if self.names.insert(name, n).is_some() {
                return wrong();
            }
        }
        self.open.push(n);
        let inner = self.alternatives()?;
        self.open.pop();
        self.close(before)?;
        Ok(Node::Group(Some(n), Box::new(inner)))
    }

    /// `(?i)` for the rest of the group, `(?i:…)` for what stands in it.
    fn inline_flags(&mut self, before: Flags) -> Res<Option<Node>> {
        let mut on = true;
        loop {
            let Some(c) = self.peek() else {
                return wrong();
            };
            self.pos += 1;
            match c {
                'i' => self.flags.fold = on,
                'm' => self.flags.lines = on,
                's' => self.flags.dot_all = on,
                'x' if self.peek() != Some('x') => self.flags.spaced = on,
                '-' if on => on = false,
                ')' => return Ok(None),
                ':' => {
                    let inner = self.alternatives()?;
                    self.close(before)?;
                    return Ok(Some(Node::Group(None, Box::new(inner))));
                }
                _ => {
                    return unsure(&format!(
                        "the pattern uses (?{c}…), which Heseb does not know"
                    ));
                }
            }
        }
    }

    fn name(&mut self, end: char) -> Res<String> {
        let mut s = String::new();
        loop {
            match self.peek() {
                Some(c) if c == end && !s.is_empty() => {
                    self.pos += 1;
                    return Ok(s);
                }
                Some(c)
                    if (c.is_ascii_alphabetic()
                        || c == '_'
                        || c.is_ascii_digit() && !s.is_empty())
                        && s.len() < 32 =>
                {
                    s.push(c);
                    self.pos += 1;
                }
                _ => return unsure("a group has a name Heseb cannot read"),
            }
        }
    }

    fn back(&mut self, to: Ref) -> Node {
        self.refs.push((to, self.open.clone()));
        Node::Back(self.refs.len() - 1, self.flags.fold)
    }

    fn escape(&mut self) -> Res<Node> {
        let fold = self.flags.fold;
        let Some(c) = self.peek() else {
            return wrong();
        };
        self.pos += 1;
        if let Some((kind, not)) = shorthand(c) {
            return Ok(self.keep(Set::new(not, false, vec![Item::Kind(kind, false)])));
        }
        if matches!(c, 'p' | 'P') {
            let (kind, not) = self.property(c == 'P')?;
            return Ok(self.keep(Set::new(not, false, vec![Item::Kind(kind, false)])));
        }
        Ok(match c {
            'b' => Node::Edge(Edge::Word),
            'B' => Node::Edge(Edge::NotWord),
            'A' => Node::Edge(Edge::Start),
            'Z' => Node::Edge(Edge::End),
            'z' => Node::Edge(Edge::VeryEnd),
            'N' if self.peek() != Some('{') => Node::Any(false),
            '1'..='9' => {
                if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    return unsure("a \"\\\" with several digits can mean two things");
                }
                self.back(Ref::Number(c as usize - '0' as usize))
            }
            'k' => {
                let end = match self.peek() {
                    Some('<') => '>',
                    Some('{') => '}',
                    Some('\'') => '\'',
                    _ => return wrong(),
                };
                self.pos += 1;
                let name = self.name(end)?;
                self.back(Ref::Name(name))
            }
            'g' => {
                let braces = self.eat('{');
                let before = self.eat('-');
                let from = self.pos;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) && self.pos - from < 5 {
                    self.pos += 1;
                }
                let digits: String = self.src[from..self.pos].iter().collect();
                let to = match digits.parse::<usize>() {
                    Ok(0) => return unsure("the pattern calls itself"),
                    Ok(n) if before => match (self.groups + 1).checked_sub(n) {
                        Some(n) if n > 0 => Ref::Number(n),
                        _ => return wrong(),
                    },
                    Ok(n) => Ref::Number(n),
                    Err(_) if braces && !before => {
                        let name = self.name('}')?;
                        return Ok(self.back(Ref::Name(name)));
                    }
                    Err(_) => return unsure("the pattern calls one of its groups"),
                };
                if braces && !self.eat('}') {
                    return wrong();
                }
                self.back(to)
            }
            c => Node::Char(self.plain_escape(c)?, fold),
        })
    }

    fn keep(&mut self, set: Set) -> Node {
        self.sets.push(set);
        Node::Set(self.sets.len() - 1)
    }

    /// The escapes that stand for one character, in and outside of classes.
    fn plain_escape(&mut self, c: char) -> Res<char> {
        let c = self.escaped(c)?;
        Ok(self.literal(c))
    }

    /// Notes whether the pattern names a line break.
    const fn literal(&mut self, c: char) -> char {
        self.breaks |= matches!(c, '\n' | '\r');
        c
    }

    fn escaped(&mut self, c: char) -> Res<char> {
        Ok(match c {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'f' => '\u{c}',
            'e' => '\u{1b}',
            'a' => '\u{7}',
            'x' => {
                let braces = self.eat('{');
                while braces && self.peek() == Some('0') && self.at(1) != Some('}') {
                    self.pos += 1;
                }
                let max = if braces { 6 } else { 2 };
                let from = self.pos;
                while self.pos - from < max && self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                    self.pos += 1;
                }
                let digits: String = self.src[from..self.pos].iter().collect();
                if braces && !self.eat('}') || digits.is_empty() {
                    return wrong();
                }
                match u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    Some(c) => c,
                    None => return wrong(),
                }
            }
            'F' | 'I' | 'J' | 'L' | 'M' | 'O' | 'T' | 'U' | 'Y' | 'i' | 'j' | 'l' | 'm' | 'q'
            | 'u' | 'y' => return wrong(),
            c if c.is_ascii_alphanumeric() => {
                return unsure(&format!(
                    "the pattern uses \\{c}, which Heseb does not know"
                ));
            }
            c => c,
        })
    }

    /// A class in brackets, behind the `[`.
    fn set(&mut self) -> Res<Set> {
        let not = self.eat('^');
        let breaks = self.breaks;
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return wrong();
            };
            self.pos += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            let one = match c {
                '[' if matches!(self.peek(), Some(':' | '.' | '=')) => match self.posix()? {
                    Some(item) => {
                        items.push(item);
                        self.no_range()?;
                        continue;
                    }
                    None => return unsure(NESTED),
                },
                '[' => return unsure(NESTED),
                // Two of these take away from a class or add to it.
                '&' | '-' | '|' | '~' if self.peek() == Some(c) => return unsure(NESTED),
                '\\' => {
                    let Some(c) = self.peek() else {
                        return wrong();
                    };
                    self.pos += 1;
                    let kind = match shorthand(c) {
                        None if matches!(c, 'p' | 'P') => Some(self.property(c == 'P')?),
                        kind => kind,
                    };
                    if let Some((kind, not)) = kind {
                        items.push(Item::Kind(kind, not));
                        self.no_range()?;
                        continue;
                    }
                    self.one_escaped(c)?
                }
                c => self.literal(c),
            };
            // A range, unless the "-" is the last in the class.
            if self.peek() == Some('-') && self.at(1).is_some_and(|c| c != ']') {
                self.pos += 1;
                let Some(c) = self.peek() else {
                    return wrong();
                };
                self.pos += 1;
                if c == '-' {
                    return unsure(NESTED);
                }
                let to = match c {
                    '\\' => {
                        let Some(c) = self.peek() else {
                            return wrong();
                        };
                        self.pos += 1;
                        if shorthand(c).is_some() || matches!(c, 'p' | 'P') {
                            return wrong();
                        }
                        self.one_escaped(c)?
                    }
                    '[' if matches!(self.peek(), Some(':' | '.' | '=')) => {
                        return wrong();
                    }
                    '[' => return unsure(NESTED),
                    c => self.literal(c),
                };
                if to < one {
                    return wrong();
                }
                items.push(Item::Range(one, to));
            } else {
                items.push(Item::Range(one, one));
            }
        }
        // All but one sign does not count as naming it.
        if not && matches!(items[..], [Item::Range(a, b)] if a == b) {
            self.breaks = breaks;
        }
        Ok(Set::new(not, self.flags.fold, items))
    }

    fn one_escaped(&mut self, c: char) -> Res<char> {
        match c {
            'b' => Ok('\u{8}'),
            'Q' | 'E' => unsure("the pattern uses \\Q or \\E in brackets"),
            'B' | 'R' | 'X' | 'A' | 'z' | 'Z' | 'N' | 'K' | 'G' => wrong(),
            c => self.plain_escape(c),
        }
    }

    /// Behind a class in brackets, "-" only stands for itself at the end.
    fn no_range(&self) -> Res<()> {
        if self.peek() == Some('-') && self.at(1).is_some_and(|c| c != ']') {
            return wrong();
        }
        Ok(())
    }

    /// The class in `\p{L}`, behind the `p`, and whether it stands for all
    /// others.
    fn property(&mut self, not: bool) -> Res<(Kind, bool)> {
        let mut name = String::new();
        if self.eat('{') {
            while let Some(c) = self.peek().filter(|c| *c != '}' && name.len() < 40) {
                self.pos += 1;
                name.push(c);
            }
            if !self.eat('}') {
                return wrong();
            }
        } else if let Some(c) = self.peek() {
            self.pos += 1;
            name.push(c);
        }
        let name = name.trim().to_ascii_lowercase();
        let (not, name) = match name.strip_prefix('^') {
            Some(n) => (!not, n),
            None => (not, name.as_str()),
        };
        let kind = match name {
            "l" => Kind::Alpha,
            "lu" | "ll" | "lt" if self.flags.fold => Kind::Cased,
            "l&" => Kind::Cased,
            "lt" => Kind::Title,
            "lu" => Kind::Upper,
            "ll" => Kind::Lower,
            "n" => Kind::Number,
            "nd" => Kind::Digit,
            "p" => Kind::Punctuation,
            "s" => Kind::Symbol,
            "any" => Kind::Any,
            "xan" => Kind::Alnum,
            "" => return wrong(),
            _ => {
                return unsure(&format!(
                    "the pattern uses \\p{{{name}}}, which Heseb does not know"
                ));
            }
        };
        Ok((kind, not))
    }

    /// Where `[:…:]`, `[.….]` or `[=…=]` ends, behind the first bracket.
    fn posix_end(&self) -> Option<usize> {
        let sign = self.peek().filter(|c| matches!(c, ':' | '.' | '='))?;
        let mut i = self.pos + 1;
        while let (Some(&a), Some(&b)) = (self.src.get(i), self.src.get(i + 1)) {
            if a == '\\' && matches!(b, ']' | '\\') {
                i += 1;
            } else if a == '[' && b == sign || a == ']' {
                return None;
            } else if a == sign && b == ']' {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    /// `[:alpha:]`, behind the first bracket.
    fn posix(&mut self) -> Res<Option<Item>> {
        let Some(end) = self.posix_end() else {
            return Ok(None);
        };
        if self.peek() != Some(':') {
            return wrong();
        }
        let name: String = self.src[self.pos + 1..end].iter().take(20).collect();
        let (not, word) = match name.strip_prefix('^') {
            Some(w) => (true, w),
            None => (false, name.as_str()),
        };
        let kind = match word {
            "alpha" => Kind::Alpha,
            "digit" => Kind::Digit,
            "alnum" => Kind::Alnum,
            "upper" => Kind::Upper,
            "lower" => Kind::Lower,
            "space" => Kind::Space,
            "blank" => Kind::Blank,
            "punct" => Kind::Punct,
            "xdigit" => Kind::Xdigit,
            "word" => Kind::Word,
            "cntrl" => Kind::Cntrl,
            "print" => Kind::Print,
            "graph" => Kind::Graph,
            "ascii" => Kind::Ascii,
            "<" | ">" => return unsure("the pattern uses [[:<:]] or [[:>:]]"),
            _ => return wrong(),
        };
        self.pos = end + 2;
        Ok(Some(Item::Kind(kind, not)))
    }
}

/// `\d`, `\W` and the like, and whether they stand for all others.
fn shorthand(c: char) -> Option<(Kind, bool)> {
    let kind = match c.to_ascii_lowercase() {
        'd' => Kind::Digit,
        'w' => Kind::Word,
        's' => Kind::Space,
        'h' => Kind::Horizontal,
        'v' => Kind::Vertical,
        _ => return None,
    };
    Some((kind, c.is_ascii_uppercase()))
}

// ---- the program

#[derive(Debug, Clone)]
enum Step {
    Char(char, bool),
    Any(bool),
    Set(usize),
    Edge(Edge),
    Back(usize, bool),
    /// Goes on at the first, and later perhaps at the second.
    Split(usize, usize),
    Jump(usize),
    /// Notes the place in a slot.
    Save(usize),
    /// Goes on at the target if nothing was taken since the slot was set.
    SkipIfEmpty(usize, usize),
    /// Notes how high the stack is.
    Mark(usize),
    /// Forgets the choices made since the mark.
    Commit(usize),
    /// Goes back by so many characters.
    Retreat(usize),
    /// Returns to the place noted in a slot.
    Return(usize),
    /// Forgets the choices since the mark and the one before, and fails.
    Refuse(usize),
    Done,
}

/// A pattern ready to be searched for.
#[derive(Debug)]
pub struct Regex {
    steps: Vec<Step>,
    sets: Vec<Set>,
    slots: usize,
    /// The groups in round brackets.
    pub groups: usize,
    /// The groups that have names.
    pub names: HashMap<String, usize>,
    /// Whether the pattern names a line feed or a carriage return.
    breaks: bool,
}

struct Compiler {
    /// How much PCRE2 may need for what was compiled so far.
    size: usize,
    /// How many ranges each set has.
    sets: Vec<usize>,
    steps: Vec<Step>,
    slots: usize,
    refs: Vec<usize>,
}

impl Compiler {
    fn push(&mut self, s: Step) -> Res<usize> {
        if self.steps.len() >= MAX_PROGRAM {
            return unsure("the pattern is too large");
        }
        self.steps.push(s);
        Ok(self.steps.len() - 1)
    }

    fn slot(&mut self) -> usize {
        self.slots += 1;
        self.slots - 1
    }

    fn node(&mut self, n: &Node) -> Res<()> {
        // A cautious guess at what PCRE2 needs for it: a class of single
        // characters is a table of 32 bytes.
        self.size += match n {
            Node::Set(s) => 40 + 8 * self.sets[*s],
            Node::Group(..) | Node::Atomic(_) | Node::Repeat(..) => 12,
            Node::Alt(v) => 8 * v.len(),
            _ => 8,
        };
        if self.size > MAX_SIZE {
            return unsure("the pattern may be too large for PCRE2");
        }
        match n {
            Node::Char(c, fold) => {
                self.push(Step::Char(*c, *fold))?;
            }
            Node::Any(all) => {
                self.push(Step::Any(*all))?;
            }
            Node::Set(s) => {
                self.push(Step::Set(*s))?;
            }
            Node::Edge(e) => {
                self.push(Step::Edge(*e))?;
            }
            Node::Back(r, fold) => {
                self.push(Step::Back(self.refs[*r], *fold))?;
            }
            Node::Cat(v) => {
                for n in v {
                    self.node(n)?;
                }
            }
            Node::Alt(v) => self.alternatives(v, &|_, _| Ok(()))?,
            Node::Group(None, n) => self.node(n)?,
            Node::Group(Some(i), n) => {
                self.push(Step::Save(i * 2))?;
                self.node(n)?;
                self.push(Step::Save(i * 2 + 1))?;
            }
            Node::Atomic(n) => {
                let mark = self.slot();
                self.push(Step::Mark(mark))?;
                self.node(n)?;
                self.push(Step::Commit(mark))?;
            }
            Node::Look { behind, not, node } => self.look(*behind, *not, node)?,
            Node::Repeat(n, min, max, greed) => {
                let mark = (*greed == Greed::Keep).then(|| self.slot());
                if let Some(m) = mark {
                    self.push(Step::Mark(m))?;
                }
                self.repeat(n, *min, *max, *greed == Greed::Little)?;
                if let Some(m) = mark {
                    self.push(Step::Commit(m))?;
                }
            }
        }
        Ok(())
    }

    fn alternatives(
        &mut self,
        v: &[Node],
        before: &dyn Fn(&mut Self, &Node) -> Res<()>,
    ) -> Res<()> {
        let mut ends = Vec::new();
        for (i, n) in v.iter().enumerate() {
            let split = (i + 1 < v.len())
                .then(|| self.push(Step::Split(0, 0)))
                .transpose()?;
            before(self, n)?;
            self.node(n)?;
            if let Some(s) = split {
                ends.push(self.push(Step::Jump(0))?);
                self.steps[s] = Step::Split(s + 1, self.steps.len());
            }
        }
        let end = self.steps.len();
        for e in ends {
            self.steps[e] = Step::Jump(end);
        }
        Ok(())
    }

    fn look(&mut self, behind: bool, not: bool, node: &Node) -> Res<()> {
        let (place, mark) = (self.slot(), self.slot());
        self.push(Step::Save(place))?;
        self.push(Step::Mark(mark))?;
        let split = not.then(|| self.push(Step::Split(0, 0))).transpose()?;
        if behind {
            let one = std::slice::from_ref(node);
            let all = if let Node::Alt(v) = node { v } else { one };
            self.alternatives(all, &|c, n| match n.width() {
                Some(w) => c.push(Step::Retreat(w)).map(|_| ()),
                None => unsure(
                    "how long the text before may be in (?<=…) depends on the version of PCRE2",
                ),
            })?;
        } else {
            self.node(node)?;
        }
        if let Some(s) = split {
            self.push(Step::Refuse(mark))?;
            self.steps[s] = Step::Split(s + 1, self.steps.len());
        } else {
            self.push(Step::Commit(mark))?;
            self.push(Step::Return(place))?;
        }
        Ok(())
    }

    fn repeat(&mut self, n: &Node, min: u32, max: Option<u32>, little: bool) -> Res<()> {
        if max == Some(0) {
            // It never matches, but it has to be valid all the same.
            let before = self.steps.len();
            self.node(n)?;
            self.steps.truncate(before);
            return Ok(());
        }
        let split = |on: usize, out: usize| {
            if little {
                Step::Split(out, on)
            } else {
                Step::Split(on, out)
            }
        };
        let empty = n.width().unwrap_or(0) == 0;
        // A pass that takes nothing ends the loop, also the last one that has
        // to be.
        let mut last = None;
        for i in 0..min {
            let before = self.steps.len();
            if empty && max.is_none() && i + 1 == min {
                let slot = self.slot();
                self.push(Step::Save(slot))?;
                self.node(n)?;
                last = Some((slot, self.push(Step::SkipIfEmpty(slot, 0))?));
                break;
            }
            self.node(n)?;
            if self.steps.len() == before {
                return Ok(());
            }
        }
        match max {
            Some(max) => {
                let mut outs = Vec::new();
                for _ in min..max {
                    outs.push(self.push(Step::Split(0, 0))?);
                    self.node(n)?;
                }
                let end = self.steps.len();
                for s in outs {
                    self.steps[s] = split(s + 1, end);
                }
            }
            None => {
                let start = self.push(Step::Split(0, 0))?;
                let slot = empty.then(|| self.slot());
                if let Some(slot) = slot {
                    self.push(Step::Save(slot))?;
                }
                self.node(n)?;
                if let Some(slot) = slot {
                    let after = self.steps.len() + 2;
                    self.push(Step::SkipIfEmpty(slot, after))?;
                }
                self.push(Step::Jump(start))?;
                self.steps[start] = split(start + 1, self.steps.len());
                if let Some((slot, at)) = last {
                    self.steps[at] = Step::SkipIfEmpty(slot, self.steps.len());
                }
            }
        }
        Ok(())
    }
}

// ---- running

/// What to do when the way taken leads nowhere.
enum Undo {
    Go { step: usize, pos: usize },
    Slot { slot: usize, was: usize },
}

const NOWHERE: usize = usize::MAX;

/// The places where the groups of a match start and end, as positions in the
/// text; the first pair is the match itself.
pub type Found = Vec<Option<(usize, usize)>>;

impl Regex {
    /// Reads a pattern.
    pub fn new(pattern: &str, fold: bool) -> Res<Self> {
        let src: Vec<char> = pattern.chars().collect();
        let mut p = Parser {
            src: &src,
            pos: 0,
            flags: Flags {
                fold,
                ..Flags::default()
            },
            groups: 0,
            names: HashMap::new(),
            refs: Vec::new(),
            open: Vec::new(),
            sets: Vec::new(),
            depth: 0,
            breaks: false,
        };
        let node = p.alternatives()?;
        if p.pos < src.len() {
            return wrong();
        }
        let mut refs = Vec::with_capacity(p.refs.len());
        for (r, open) in &p.refs {
            let n = match r {
                Ref::Number(n) => Some(*n).filter(|n| *n <= p.groups),
                Ref::Name(name) => p.names.get(name).copied(),
            };
            match n {
                None => return wrong(),
                Some(n) if open.contains(&n) => {
                    return unsure("a group of the pattern refers to itself");
                }
                Some(n) => refs.push(n),
            }
        }
        let mut c = Compiler {
            size: 0,
            sets: p.sets.iter().map(|s| s.ranges.len()).collect(),
            steps: Vec::new(),
            slots: (p.groups + 1) * 2,
            refs,
        };
        c.node(&node)?;
        c.push(Step::Done)?;
        Ok(Self {
            steps: c.steps,
            sets: p.sets,
            slots: c.slots,
            groups: p.groups,
            names: p.names,
            breaks: p.breaks,
        })
    }

    /// How much work it was to read the pattern.
    pub const fn size(&self) -> u64 {
        self.steps.len() as u64
    }

    /// The first match from a place on. `filled` asks for one that starts
    /// right there and is not empty. `steps` is the budget, and is used up.
    pub fn find(
        &self,
        text: &[char],
        from: usize,
        filled: bool,
        steps: &mut u64,
    ) -> Res<Option<Found>> {
        let last = if filled { from } else { text.len() };
        *steps = steps.saturating_sub(self.slots as u64);
        let mut slots = vec![NOWHERE; self.slots];
        let mut stack = Vec::new();
        for start in from..=last {
            // Between a carriage return and its line feed no match starts,
            // unless the pattern names one of them.
            if start > from
                && !self.breaks
                && text[start - 1] == '\r'
                && text.get(start) == Some(&'\n')
            {
                continue;
            }
            if let Some(end) = self.run(text, start, filled, &mut slots, &mut stack, steps)? {
                slots[0] = start;
                slots[1] = end;
                return Ok(Some(
                    slots[..(self.groups + 1) * 2]
                        .chunks(2)
                        .map(|p| (p[1] != NOWHERE).then_some((p[0], p[1])))
                        .collect(),
                ));
            }
        }
        Ok(None)
    }

    /// Tries one place; gives the end of the match. Without a match all
    /// slots are as before.
    fn run(
        &self,
        text: &[char],
        start: usize,
        filled: bool,
        slots: &mut [usize],
        stack: &mut Vec<Undo>,
        steps: &mut u64,
    ) -> Res<Option<usize>> {
        let (mut pc, mut pos) = (0, start);
        stack.clear();
        loop {
            if *steps == 0 {
                return unsure("the search takes too many steps");
            }
            *steps -= 1;
            if stack.len() > MAX_STACK {
                return unsure("the search needs too much memory");
            }
            let mut set = |slots: &mut [usize], slot: usize, to: usize| {
                stack.push(Undo::Slot {
                    slot,
                    was: slots[slot],
                });
                slots[slot] = to;
            };
            let next = text.get(pos).copied();
            let mut go_on = true;
            match &self.steps[pc] {
                Step::Char(c, fold) => {
                    go_on = next.is_some_and(|n| same(*c, n, *fold));
                    pos += 1;
                }
                Step::Any(all) => {
                    go_on = next.is_some_and(|c| *all || !breaks_line(c));
                    pos += 1;
                }
                Step::Set(i) => {
                    *steps = steps.saturating_sub(self.sets[*i].cost);
                    go_on = next.map_or(Ok(false), |n| self.sets[*i].has(n))?;
                    pos += 1;
                }
                Step::Edge(e) => go_on = edge(*e, text, pos)?,
                Step::Back(group, fold) => {
                    let (a, b) = (slots[group * 2], slots[group * 2 + 1]);
                    go_on = b != NOWHERE && pos + (b - a) <= text.len();
                    if go_on {
                        for i in a..b {
                            *steps = steps.saturating_sub(1);
                            if !same(text[i], text[pos + i - a], *fold) {
                                go_on = false;
                                break;
                            }
                        }
                        pos += b - a;
                    }
                }
                Step::Split(first, second) => {
                    stack.push(Undo::Go { step: *second, pos });
                    pc = *first;
                    continue;
                }
                Step::Jump(to) => {
                    pc = *to;
                    continue;
                }
                Step::Save(slot) => set(slots, *slot, pos),
                Step::SkipIfEmpty(slot, to) => {
                    if slots[*slot] == pos {
                        pc = *to;
                        continue;
                    }
                }
                Step::Mark(slot) => {
                    let height = stack.len();
                    stack.push(Undo::Slot {
                        slot: *slot,
                        was: slots[*slot],
                    });
                    slots[*slot] = height;
                }
                Step::Commit(slot) => {
                    let height = slots[*slot];
                    *steps = steps.saturating_sub((stack.len() - height) as u64);
                    let mut kept = height;
                    for i in height..stack.len() {
                        if matches!(stack[i], Undo::Slot { .. }) {
                            stack.swap(kept, i);
                            kept += 1;
                        }
                    }
                    stack.truncate(kept);
                }
                Step::Retreat(n) => {
                    go_on = pos >= *n;
                    pos = pos.saturating_sub(*n);
                }
                Step::Return(slot) => pos = slots[*slot],
                Step::Refuse(slot) => {
                    let height = slots[*slot];
                    while stack.len() > height {
                        if let Some(Undo::Slot { slot, was }) = stack.pop() {
                            slots[slot] = was;
                        }
                    }
                    go_on = false;
                }
                Step::Done => {
                    if !filled || pos > start {
                        return Ok(Some(pos));
                    }
                    go_on = false;
                }
            }
            if go_on {
                pc += 1;
                continue;
            }
            loop {
                match stack.pop() {
                    None => return Ok(None),
                    Some(Undo::Slot { slot, was }) => slots[slot] = was,
                    Some(Undo::Go { step, pos: p }) => {
                        pc = step;
                        pos = p;
                        break;
                    }
                }
            }
        }
    }
}

/// The two characters that end a line, each alone or both together.
const fn breaks_line(c: char) -> bool {
    matches!(c, '\n' | '\r')
}

/// How many characters the end of a line at this place has.
fn line_end(text: &[char], pos: usize) -> usize {
    match (text.get(pos), text.get(pos + 1)) {
        (Some('\r'), Some('\n')) => 2,
        (Some(c), _) if breaks_line(*c) => 1,
        _ => 0,
    }
}

fn edge(e: Edge, text: &[char], pos: usize) -> Res<bool> {
    let before = pos.checked_sub(1).map(|i| text[i]);
    let next = text.get(pos).copied();
    let left = text.len() - pos;
    Ok(match e {
        Edge::Start => pos == 0,
        Edge::VeryEnd => left == 0,
        Edge::LineStart => pos == 0 || before.is_some_and(breaks_line) && left > 0,
        Edge::LineEnd => left == 0 || next.is_some_and(breaks_line),
        Edge::End => left == line_end(text, pos),
        Edge::Word | Edge::NotWord => {
            let word = |c: Option<char>| c.map_or(Ok(false), |c| Kind::Word.holds(c));
            (word(before)? != word(next)?) == (e == Edge::Word)
        }
    })
}

/// All matches from left to right. An empty one may touch another match at
/// both of its ends.
pub fn all(re: &Regex, text: &[char], steps: &mut u64) -> Res<Vec<Found>> {
    let mut out: Vec<Found> = Vec::new();
    let mut from = 0;
    let mut kept = 0usize;
    while let Some(found) = re.find(text, from, false, steps)? {
        let (a, b) = found[0].unwrap_or((from, from));
        kept += found.len();
        if kept > MAX_KEPT {
            return unsure("the matches need too much memory");
        }
        out.push(found);
        from = b;
        if a == b {
            // One that is not empty may begin at the same place.
            from = b + 1;
            if line_end(text, b) == 2 {
                return unsure("an empty match stands before a carriage return with a line feed");
            }
            if let Some(filled) = re.find(text, a, true, steps)? {
                from = filled[0].map_or(from, |(_, end)| end);
                kept += filled.len();
                out.push(filled);
            } else if text.get(a).is_some_and(|c| *c > '\u{ffff}') {
                // Excel goes on in the middle of such a character.
                return unsure("an empty match stands before a character such as an emoji");
            }
        }
        if from > text.len() {
            break;
        }
    }
    Ok(out)
}

/// What stands in place of a match.
#[derive(Debug)]
enum Piece {
    Char(char),
    Group(usize),
    /// `\U` and `\L` up to `\E`, `\u` and `\l` for one character.
    Case {
        upper: bool,
        one: bool,
    },
    End,
}

/// A replacement: `$1`, `${1}`, `$name`, `$0`, `$$`, `\n`, `\U…\E`.
#[derive(Debug)]
pub struct Template(Vec<Piece>);

impl Template {
    /// Reads a replacement for a pattern.
    pub fn new(src: &str, re: &Regex) -> Res<Self> {
        let src: Vec<char> = src.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(&c) = src.get(i) {
            i += 1;
            match c {
                '$' if src.get(i) == Some(&'$') => {
                    i += 1;
                    out.push(Piece::Char('$'));
                }
                '$' if matches!(src.get(i), Some('&')) => {
                    i += 1;
                    out.push(Piece::Group(0));
                }
                '$' if matches!(src.get(i), Some('`' | '\'' | '_')) => {
                    return unsure("the replacement uses a part of the text around the match");
                }
                '$' => {
                    let braces = src.get(i) == Some(&'{');
                    i += usize::from(braces);
                    let from = i;
                    let number = src.get(i).is_some_and(char::is_ascii_digit);
                    while src.get(i).is_some_and(|c| {
                        c.is_ascii_digit() || !number && (c.is_ascii_alphabetic() || *c == '_')
                    }) {
                        i += 1;
                    }
                    let name: String = src[from..i].iter().collect();
                    if braces {
                        match src.get(i) {
                            Some('}') => {}
                            Some(':' | ' ') => {
                                return unsure("the replacement uses a condition in \"${\"");
                            }
                            _ => return wrong(),
                        }
                        i += 1;
                    }
                    let n = if number {
                        name.parse().ok().filter(|n| *n <= re.groups)
                    } else {
                        re.names.get(&name).copied()
                    };
                    match n {
                        Some(n) => out.push(Piece::Group(n)),
                        None => return wrong(),
                    }
                }
                '\\' => {
                    let Some(&c) = src.get(i) else {
                        return wrong();
                    };
                    i += 1;
                    let case = |upper, one| Piece::Case { upper, one };
                    out.push(match c {
                        'U' => case(true, false),
                        'L' => case(false, false),
                        'u' => case(true, true),
                        'l' => case(false, true),
                        'E' => Piece::End,
                        'n' => Piece::Char('\n'),
                        'r' => Piece::Char('\r'),
                        't' => Piece::Char('\t'),
                        'a' => Piece::Char('\u{7}'),
                        'b' => Piece::Char('\u{8}'),
                        'v' => Piece::Char('\u{b}'),
                        'f' => Piece::Char('\u{c}'),
                        'e' => Piece::Char('\u{1b}'),
                        '1'..='9' if !src.get(i).is_some_and(char::is_ascii_digit) => {
                            let n = c as usize - '0' as usize;
                            if n > re.groups {
                                return wrong();
                            }
                            Piece::Group(n)
                        }
                        '0'..='9' | 'x' | 'o' | 'c' | 'g' | 'Q' | 'N' => {
                            return unsure(&format!(
                                "the replacement uses \\{c}, which Heseb does not know"
                            ));
                        }
                        c if c.is_ascii_alphanumeric() => return wrong(),
                        c => Piece::Char(c),
                    });
                }
                c => out.push(Piece::Char(c)),
            }
        }
        Ok(Self(out))
    }

    /// How many pieces it has.
    pub const fn size(&self) -> u64 {
        self.0.len() as u64
    }

    /// Writes the replacement of one match behind `out`, and stops when that
    /// holds more than `most`.
    pub fn write(&self, text: &[char], found: &Found, out: &mut Vec<char>, most: usize) -> Res<()> {
        // Whether the next letter, and those behind it, become large or small.
        let (mut next, mut rest) = (None, None);
        for piece in &self.0 {
            let one;
            let chars: &[char] = match piece {
                Piece::Char(c) => {
                    one = [*c];
                    &one
                }
                // One that matched nothing leaves nothing.
                Piece::Group(n) => found[*n].map_or(&[], |(a, b)| &text[a..b]),
                // For one letter ends what was asked for all.
                Piece::Case { upper, one: true } => {
                    (next, rest) = (Some(*upper), None);
                    continue;
                }
                Piece::Case { upper, .. } => {
                    rest = Some(*upper);
                    continue;
                }
                Piece::End => {
                    (next, rest) = (None, None);
                    continue;
                }
            };
            for c in chars.iter().copied() {
                if out.len() > most {
                    return Ok(());
                }
                out.push(match next.take().or(rest) {
                    None => c,
                    Some(false) => letters::lower(c),
                    Some(true) => match letters::upper(c) {
                        Some(c) => c,
                        None => {
                            return unsure(&format!("how Excel writes \"{c}\" large is not known"));
                        }
                    },
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(pattern: &str, text: &str) -> Res<Option<String>> {
        let text: Vec<char> = text.chars().collect();
        let found = Regex::new(pattern, false)?.find(&text, 0, false, &mut 1_000_000)?;
        Ok(found.map(|f| {
            f.iter()
                .map(|g| g.map_or("-".into(), |(a, b)| text[a..b].iter().collect::<String>()))
                .collect::<Vec<_>>()
                .join("|")
        }))
    }

    /// Checked against Perl, which agrees on these.
    #[test]
    fn matches() {
        for (pattern, text, want) in [
            ("a|ab", "ab", Some("a")),
            ("(a+)(b?)", "caab", Some("aab|aa|b")),
            ("a+?b", "aab", Some("aab")),
            ("a*+a", "aaa", None),
            ("(?>a|ab)c", "abc", None),
            ("(a)|(b)", "b", Some("b|-|b")),
            ("(\\w)\\1", "hello", Some("ll|l")),
            ("(?<x>[ab])\\k<x>", "abb", Some("bb|b")),
            ("(?<=\\$)\\d+", "a1 $23", Some("23")),
            ("(?<!a|b)c", "acbcdc", Some("c")),
            ("^b$", "a\nb", None),
            ("(?m)^b$", "a\nb\nc", Some("b")),
            ("a.c", "a\nc", None),
            ("(?s)a.c", "a\nc", Some("a\nc")),
            ("(?i)AB|x", "ab", Some("ab")),
            ("a(?i:B)c", "aBC", None),
            ("(?x) a b # text", "ab", Some("ab")),
            ("a{2}", "a{2}", None),
            ("a{x}", "a{x}", Some("a{x}")),
            ("[]a]+", "a]", Some("a]")),
            ("[^]a]", "a]b", Some("b")),
            ("[a\\-z]+", "a-z", Some("a-z")),
            ("[[:upper:]]+", "abCD", Some("CD")),
            ("\\Qa.b\\E+", "a.bb", Some("a.bb")),
            ("(a*)*", "b", Some("|")),
            ("(?:a?)*?b", "aab", Some("aab")),
            ("(?=(a+))a", "aa", Some("a|aa")),
            ("\\x41\\x{42}", "AB", Some("AB")),
            ("[^0-9]+", "1äö2", Some("äö")),
            ("", "a", Some("")),
            ("(a|b?)+c", "abc", Some("abc|")),
            ("(?:a?){2,}b", "aab", Some("aab")),
            ("(?:(a)b){0}c\\1?|c", "c", Some("c|-")),
            (
                "a{00000000000000000000000000000000000000000000002}",
                "aa",
                Some("aa"),
            ),
            ("(?x)a\u{85}b\u{2028}", "ab", Some("ab")),
            ("[[:blank:]]+", "a \tb", Some(" \t")),
            ("[[:digit:]x]+", "a1x", Some("1x")),
            ("\\w+", "1 Größe", Some("1")),
            ("[^\\W\\d]+", "1 Größe", Some("Größe")),
            ("\\p{Lu}\\p{Ll}+", "a Öl", Some("Öl")),
            ("(?i)ä", "Ä", Some("Ä")),
            ("(?i)[à-ý]", "É", Some("É")),
            ("(?i)σ", "ς", Some("ς")),
            ("(?i)ß", "ẞ", Some("ẞ")),
            ("(?i)i", "ı", None),
            ("(?i)[[:upper:]]", "a", None),
            ("(?i)\\p{Lu}", "a", Some("a")),
            ("^.$", "😀", Some("😀")),
            ("a.", "a\r", None),
            ("a$", "a\r\n", Some("a")),
            ("(?m)^b", "a\rb", Some("b")),
            ("[^a]b", "a\r\nb", None),
            ("[^a\\r]b", "a\r\nb", Some("\nb")),
            ("a{,2}", "aaa", Some("aa")),
            ("a{ 1 , 2 }", "aaa", Some("aa")),
            ("(a)?b", "b", Some("b|-")),
            ("(?i)[k-m]+", "xKLm", Some("KLm")),
            ("[c-ea-cx]+", "zabcdexy", Some("abcdex")),
        ] {
            assert_eq!(
                span(pattern, text),
                Ok(want.map(str::to_owned)),
                "{pattern}"
            );
        }
    }

    #[test]
    fn what_is_not_certain() {
        let deep = "(".repeat(5000);
        let large = "(?:(?:a{1000}){1000}){1000}";
        for pattern in [
            "(",
            ")",
            "[a",
            "*a",
            "a**",
            "[b-a]",
            "a{3,2}",
            "a\\",
            "(a)\\2",
            "[:digit:]",
            "[[=a=]]",
            "[[:Alpha:]]",
            "[[.a.]]",
            "\\q",
            "[\\w-a]",
            "^*",
            "\\b+",
            "a{65536}",
            "(?<n>a)(?<n>b)",
            "\\p",
        ] {
            assert_eq!(span(pattern, "a"), Err(Not::Valid), "{pattern}");
        }
        for (pattern, text) in [
            ("(a\\1)", "aa"),
            ("(?R)", "a"),
            ("(?<=a*)b", "b"),
            ("(a|a)*b", &"a".repeat(40)),
            (&deep, "a"),
            (large, "a"),
            ("(?:(?<=a*)b){0}c", "c"),
            ("(?:a[bc]){2000}|x", "x"),
            ("[[:<:]]a", "a"),
            ("[[:xdigit:]]", "\u{ff21}"),
            ("a\\E+", "aa"),
            ("[a&&b]", "a"),
            ("[a[b]]", "a"),
            ("[a--b]", "a"),
            ("\\p{Foo}", "a"),
            ("\\w", "\u{1f130}"),
            ("a\\Q\\E+", "aa"),
            ("a\\d?(,)?+1", "a1"),
        ] {
            assert!(
                matches!(span(pattern, text), Err(Not::Unsure(_))),
                "{pattern}"
            );
        }
    }
}
