//! Regular expressions as Excel reads them, in the manner of PCRE2.
//!
//! Only what is certain is answered. Where PCRE2 itself depends on how it was
//! built, or a pattern uses something rare, [`Unsure`] says so and the formula
//! is left to Excel. A pattern becomes a short program, which runs with a stack
//! of its own: neither patterns nor texts can exhaust the stack of the thread,
//! and the steps are counted.

use std::collections::HashMap;

/// Why a question is left to Excel.
#[derive(Debug, PartialEq, Eq)]
pub struct Unsure(pub String);

type Res<T> = Result<T, Unsure>;

fn unsure<T>(why: &str) -> Res<T> {
    Err(Unsure(why.to_owned()))
}

fn wrong<T>(why: &str) -> Res<T> {
    Err(Unsure(format!("the pattern is not valid: {why}")))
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
            Self::Ascii => return Ok(c.is_ascii()),
            _ => {}
        }
        if !c.is_ascii() {
            // With or without the classes of Unicode the answer is no for
            // these; for the others it depends on how Excel set up PCRE2.
            let plain = ('\u{a1}'..'\u{300}').contains(&c)
                || ('\u{2010}'..='\u{2027}').contains(&c)
                || ('\u{2030}'..='\u{203e}').contains(&c)
                || ('\u{20a0}'..='\u{20cf}').contains(&c);
            let no = match self {
                Self::Digit => plain || !c.is_numeric(),
                // Signs of double width count in newer versions.
                Self::Xdigit => !('\u{ff10}'..='\u{ff46}').contains(&c) && !c.is_numeric(),
                Self::Blank => Self::Horizontal.holds(c) == Ok(false),
                Self::Word | Self::Alpha | Self::Alnum | Self::Upper | Self::Lower => {
                    plain && !c.is_alphanumeric()
                }
                Self::Space => plain || c.is_alphanumeric(),
                _ => false,
            };
            if no {
                return Ok(false);
            }
            return unsure(&format!(
                "whether \"{c}\" belongs to a class such as \\w or \\d depends on how Excel is set up"
            ));
        }
        Ok(match self {
            Self::Digit => c.is_ascii_digit(),
            Self::Word => c.is_ascii_alphanumeric() || c == '_',
            Self::Space => matches!(c, ' ' | '\t'..='\r'),
            Self::Blank => matches!(c, ' ' | '\t'),
            Self::Alpha => c.is_ascii_alphabetic(),
            Self::Alnum => c.is_ascii_alphanumeric(),
            Self::Upper => c.is_ascii_uppercase(),
            Self::Lower => c.is_ascii_lowercase(),
            Self::Punct => c.is_ascii_punctuation(),
            Self::Xdigit => c.is_ascii_hexdigit(),
            Self::Cntrl => c.is_ascii_control(),
            Self::Print => c == ' ' || c.is_ascii_graphic(),
            Self::Graph => c.is_ascii_graphic(),
            Self::Horizontal | Self::Vertical | Self::Ascii => unreachable!("answered above"),
        })
    }
}

/// The other spellings of a letter, upper and lower.
fn variants(c: char) -> Vec<char> {
    let mut out = Vec::new();
    let mut add = |x: char| {
        if x != c && !out.contains(&x) {
            out.push(x);
        }
    };
    let single = |mut it: Box<dyn Iterator<Item = char>>| match (it.next(), it.next()) {
        (Some(x), None) => Some(x),
        _ => None,
    };
    let low = single(Box::new(c.to_lowercase())).unwrap_or(c);
    let up = single(Box::new(c.to_uppercase())).unwrap_or(c);
    add(low);
    add(up);
    if let Some(x) = single(Box::new(low.to_uppercase())) {
        add(x);
    }
    if let Some(x) = single(Box::new(up.to_lowercase())) {
        add(x);
    }
    match low {
        'k' => add('\u{212a}'),
        's' => add('\u{17f}'),
        _ => {}
    }
    out
}

/// One spelling that stands for all of a letter.
fn folded(c: char) -> char {
    let single = |mut it: Box<dyn Iterator<Item = char>>| match (it.next(), it.next()) {
        (Some(x), None) => Some(x),
        _ => None,
    };
    let up = single(Box::new(c.to_uppercase())).unwrap_or(c);
    single(Box::new(up.to_lowercase())).unwrap_or(up)
}

/// Whether a character beyond ASCII has an upper and a lower case.
fn cased(c: char) -> bool {
    !c.is_ascii() && (c.is_lowercase() || c.is_uppercase() || !variants(c).is_empty())
}

/// Whether two characters are the same, with or without regard to case.
fn same(a: char, b: char, fold: bool) -> Res<bool> {
    if a == b {
        return Ok(true);
    }
    if !fold {
        return Ok(false);
    }
    if a.is_ascii() && b.is_ascii() {
        return Ok(a.eq_ignore_ascii_case(&b));
    }
    if folded(a) == folded(b) {
        return unsure(&format!(
            "whether \"{a}\" and \"{b}\" are the same without regard to case depends on how Excel is set up"
        ));
    }
    Ok(false)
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
    /// Whether it names characters beyond ASCII.
    wide: bool,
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
            wide: merged.last().is_some_and(|r| !r.1.is_ascii()),
            cost: 1 + kinds.len() as u64 / 4 + u64::from(fold) * 2,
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
            if c.is_ascii() && !self.wide {
                found = self.names(c.to_ascii_lowercase()) || self.names(c.to_ascii_uppercase());
            } else if cased(c) && self.wide {
                return unsure(&format!(
                    "whether \"{c}\" belongs to a class without regard to case depends on how Excel is set up"
                ));
            } else {
                for v in variants(c) {
                    if self.names(v) {
                        found = same(c, v, true)?;
                        break;
                    }
                }
            }
        }
        for (k, not) in &self.kinds {
            if found {
                break;
            }
            found = k.holds(c)? != *not;
        }
        if c > '\u{ffff}' && (found || self.not || self.kinds.iter().any(|k| k.1)) {
            return astral();
        }
        Ok(found != self.not)
    }
}

fn astral<T>() -> Res<T> {
    unsure("characters such as emoji may count as one or as two")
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
                    while self.peek().is_some_and(|c| c != '\n') {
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
                    out.push(Node::Char(c, self.flags.fold));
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
            return wrong("a quantifier has nothing to repeat");
        };
        if matches!(node, Node::Char('\u{10000}'.., _)) {
            return astral();
        }
        if matches!(node, Node::Edge(_) | Node::Look { .. }) {
            return unsure("the pattern repeats something that takes no characters");
        }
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
            return unsure("the pattern has one quantifier behind another");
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

    /// `{2}`, `{2,}`, `{2,5}`; anything else in braces stands for itself.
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
        let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        let (min, max) = match inner.split_once(',') {
            None => (inner.as_str(), Some(inner.as_str())),
            Some((a, "")) => (a, None),
            Some((a, b)) => (a, Some(b)),
        };
        if !digits(min) || !max.is_none_or(digits) {
            if inner.contains(|c: char| c.is_ascii_digit()) {
                return unsure("what such braces mean depends on the version of PCRE2");
            }
            return Ok(None);
        }
        let number = |s: &str| match s.parse::<u32>() {
            Ok(n) if n <= MAX_REPEAT => Ok(n),
            _ => wrong("a number in braces is too large"),
        };
        let min = number(min)?;
        let max = max.map(number).transpose()?;
        if max.is_some_and(|m| m < min) {
            return wrong("the numbers in braces are the wrong way round");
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
            return wrong("a quantifier has nothing to repeat");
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
                    return wrong("a class such as [:digit:] stands in a second pair of brackets");
                }
                let set = self.set()?;
                self.keep(set)
            }
            '(' => return self.group(),
            '\\' => self.escape()?,
            c => Node::Char(c, fold),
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
            return wrong("a comment does not end");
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
            return wrong("a \")\" is missing");
        }
        self.flags = before;
        Ok(())
    }

    fn capture(&mut self, name: Option<String>, before: Flags) -> Res<Node> {
        self.groups += 1;
        let n = self.groups;
        if let Some(name) = name {
            if self.names.insert(name, n).is_some() {
                return wrong("two groups have the same name");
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
                return wrong("a \")\" is missing");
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
            return wrong("a \"\\\" stands at the end");
        };
        self.pos += 1;
        if let Some((kind, not)) = shorthand(c) {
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
                    _ => return wrong("\\k needs the name of a group"),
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
                        _ => return wrong("it refers to a group that is not there"),
                    },
                    Ok(n) => Ref::Number(n),
                    Err(_) if braces && !before => {
                        let name = self.name('}')?;
                        return Ok(self.back(Ref::Name(name)));
                    }
                    Err(_) => return unsure("the pattern calls one of its groups"),
                };
                if braces && !self.eat('}') {
                    return wrong("a \"}\" is missing");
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
        Ok(match c {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'f' => '\u{c}',
            'e' => '\u{1b}',
            'a' => '\u{7}',
            'x' => {
                let (max, braces) = if self.eat('{') { (6, true) } else { (2, false) };
                let from = self.pos;
                while self.pos - from < max && self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                    self.pos += 1;
                }
                let digits: String = self.src[from..self.pos].iter().collect();
                if braces && !self.eat('}') || digits.is_empty() {
                    return unsure("\\x is not followed by the number of a character");
                }
                match u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    Some(c) => c,
                    None => return wrong("there is no character with that number"),
                }
            }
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
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return wrong("a \"]\" is missing");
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
                    None => '[',
                },
                '\\' => {
                    let Some(c) = self.peek() else {
                        return wrong("a \"]\" is missing");
                    };
                    self.pos += 1;
                    if let Some((kind, not)) = shorthand(c) {
                        items.push(Item::Kind(kind, not));
                        self.no_range()?;
                        continue;
                    }
                    self.one_escaped(c)?
                }
                c => c,
            };
            // A range, unless the "-" is the last in the class.
            if self.peek() == Some('-') && self.at(1).is_some_and(|c| c != ']') {
                self.pos += 1;
                let Some(c) = self.peek() else {
                    return wrong("a \"]\" is missing");
                };
                self.pos += 1;
                let to = match c {
                    '\\' => {
                        let Some(c) = self.peek() else {
                            return wrong("a \"]\" is missing");
                        };
                        self.pos += 1;
                        if shorthand(c).is_some() {
                            return wrong("a range in brackets ends with a class");
                        }
                        self.one_escaped(c)?
                    }
                    '[' if matches!(self.peek(), Some(':' | '.' | '=')) => {
                        return unsure("a range in brackets ends with a \"[\"");
                    }
                    c => c,
                };
                if to < one {
                    return wrong("a range in brackets is the wrong way round");
                }
                items.push(Item::Range(one, to));
            } else {
                items.push(Item::Range(one, one));
            }
        }
        let cased = |i: &Item| matches!(i, Item::Kind(Kind::Upper | Kind::Lower, _));
        if self.flags.fold && items.iter().any(cased) {
            return unsure(
                "what [:upper:] and [:lower:] mean without regard to case depends on how Excel is set up",
            );
        }
        Ok(Set::new(not, self.flags.fold, items))
    }

    fn one_escaped(&mut self, c: char) -> Res<char> {
        match c {
            'b' => Ok('\u{8}'),
            'Q' | 'E' => unsure("the pattern uses \\Q or \\E in brackets"),
            c => self.plain_escape(c),
        }
    }

    /// Behind a class in brackets, "-" only stands for itself at the end.
    fn no_range(&self) -> Res<()> {
        if self.peek() == Some('-') && self.at(1).is_some_and(|c| c != ']') {
            return unsure("a \"-\" stands behind a class in brackets");
        }
        Ok(())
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
            return unsure("the pattern uses a class of a language");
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
            _ => return unsure("there is no class of that name in brackets"),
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
        };
        let node = p.alternatives()?;
        if p.pos < src.len() {
            return wrong("a \")\" has no \"(\"");
        }
        let mut refs = Vec::with_capacity(p.refs.len());
        for (r, open) in &p.refs {
            let n = match r {
                Ref::Number(n) => Some(*n).filter(|n| *n <= p.groups),
                Ref::Name(name) => p.names.get(name).copied(),
            };
            match n {
                None => return wrong("it refers to a group that is not there"),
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
                    go_on = next.map_or(Ok(false), |n| same(*c, n, *fold))?;
                    pos += 1;
                }
                Step::Any(all) => {
                    go_on = match next {
                        None => false,
                        Some('\u{10000}'..) => return astral(),
                        Some('\n') => *all,
                        Some(c) if !all && other_break(c) => return breaks(),
                        Some(_) => true,
                    };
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
                            if !same(text[i], text[pos + i - a], *fold)? {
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

/// Characters that break lines only if PCRE2 was set up that way.
fn other_break(c: char) -> bool {
    matches!(
        c,
        '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn breaks<T>() -> Res<T> {
    unsure("which characters besides the line feed end a line depends on how Excel is set up")
}

fn edge(e: Edge, text: &[char], pos: usize) -> Res<bool> {
    let before = pos.checked_sub(1).map(|i| text[i]);
    let next = text.get(pos).copied();
    let left = text.len() - pos;
    let odd = |c: Option<char>| c.is_some_and(other_break);
    Ok(match e {
        Edge::Start => pos == 0,
        Edge::VeryEnd => left == 0,
        Edge::LineStart if odd(before) => return breaks(),
        Edge::LineStart => pos == 0 || before == Some('\n') && left > 0,
        Edge::LineEnd if odd(next) => return breaks(),
        Edge::LineEnd => left == 0 || next == Some('\n'),
        Edge::End if odd(next) && left <= 2 => return breaks(),
        Edge::End => left == 0 || left == 1 && next == Some('\n'),
        Edge::Word | Edge::NotWord => {
            let word = |c: Option<char>| c.map_or(Ok(false), |c| Kind::Word.holds(c));
            (word(before)? != word(next)?) == (e == Edge::Word)
        }
    })
}

/// All matches from left to right. Where an empty one touches another match,
/// programs differ in what they take for the next.
pub fn all(re: &Regex, text: &[char], steps: &mut u64) -> Res<Vec<Found>> {
    let mut out: Vec<Found> = Vec::new();
    let mut from = 0;
    // The end of the last match, if it was not empty.
    let mut touched = None;
    let mut kept = 0usize;
    let wide = text.iter().any(|c| *c > '\u{ffff}');
    while let Some(found) = re.find(text, from, false, steps)? {
        let (a, b) = found[0].unwrap_or((from, from));
        kept += found.len();
        if kept > MAX_KEPT {
            return unsure("the matches need too much memory");
        }
        if a == b && wide {
            return astral();
        }
        if a == b {
            if touched == Some(a) || re.find(text, a, true, steps)?.is_some() {
                return unsure("an empty match touches another one");
            }
            touched = None;
            from = b + 1;
        } else {
            touched = Some(b);
            from = b;
        }
        out.push(found);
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
                        if src.get(i) != Some(&'}') {
                            return unsure("\"${\" in the replacement names no group");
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
                        None => return unsure("\"$\" in the replacement names no group"),
                    }
                }
                '\\' => {
                    let Some(&c) = src.get(i) else {
                        return unsure("the replacement ends with a \"\\\"");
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
                        c if c.is_ascii_alphanumeric() => {
                            return unsure(&format!(
                                "the replacement uses \\{c}, which Heseb does not know"
                            ));
                        }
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
    /// holds more than `most`. Says whether the case is still being changed at
    /// the end: PCRE2 then goes on with that in the next match.
    pub fn write(
        &self,
        text: &[char],
        found: &Found,
        out: &mut Vec<char>,
        most: usize,
    ) -> Res<bool> {
        // The case asked for, and whether for one character only.
        let mut case: Option<(bool, bool)> = None;
        for piece in &self.0 {
            let one;
            let chars: &[char] = match piece {
                Piece::Char(c) => {
                    one = [*c];
                    &one
                }
                Piece::Group(n) => match found[*n] {
                    Some((a, b)) => &text[a..b],
                    None => return unsure("the replacement names a group that matched nothing"),
                },
                Piece::Case { upper, one } => {
                    if case.is_some_and(|(_, was)| was || *one) {
                        return unsure("the replacement changes the case twice at one place");
                    }
                    case = Some((*upper, *one));
                    continue;
                }
                Piece::End => {
                    case = None;
                    continue;
                }
            };
            for c in chars.iter().copied() {
                if out.len() > most {
                    return Ok(false);
                }
                let Some((upper, one)) = case else {
                    out.push(c);
                    continue;
                };
                if one {
                    case = None;
                }
                if cased(c) {
                    return unsure(&format!(
                        "whether \"{c}\" changes its case depends on how Excel is set up"
                    ));
                }
                out.push(if upper {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                });
            }
        }
        Ok(case.is_some())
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
            ("[[:a]+", "b:[a", Some(":[a")),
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
        for (pattern, text) in [
            ("(", "a"),
            (")", "a"),
            ("[a", "a"),
            ("*a", "a"),
            ("a**", "a"),
            ("[b-a]", "a"),
            ("a{3,2}", "a"),
            ("a\\", "a"),
            ("(a)\\2", "aa"),
            ("(a\\1)", "aa"),
            ("\\p{L}", "a"),
            ("(?R)", "a"),
            ("(?<=a*)b", "b"),
            ("\\w", "ä"),
            ("(?i)ä", "Ä"),
            (".", "😀"),
            ("a.", "a\r"),
            ("(a|a)*b", &"a".repeat(40)),
            (&deep, "a"),
            (large, "a"),
            ("(?:(?<=a*)b){0}c", "c"),
            ("(?:a[bc]){2000}|x", "x"),
            ("[:digit:]", "1"),
            ("[=a=]", "a"),
            ("[[:<:]]a", "a"),
            ("[[:Alpha:]]", "a"),
            ("[[.a.]]", "a"),
            ("(?i)[[:upper:]]", "a"),
            ("[[:blank:]]", "\u{a0}"),
            ("[[:xdigit:]]", "\u{ff21}"),
            ("(?i)σ", "ς"),
            ("(?i)[à-ý]", "É"),
            ("a\\E+", "aa"),
            ("a\\Q\\E+", "aa"),
            ("a\\d?(,)?+1", "a1"),
        ] {
            assert!(span(pattern, text).is_err(), "{pattern}");
        }
    }
}
