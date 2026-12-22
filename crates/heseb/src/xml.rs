//! A small reader for the XML inside workbooks.
//!
//! It walks a document piece by piece and says where each piece stands in
//! the text, so that a part can be changed in one place and copied byte for
//! byte everywhere else. The input may be hostile: there are no entities
//! beyond the five every XML document has, a document type is refused, and
//! depth and attribute counts are bounded.

use std::borrow::Cow;
use std::ops::Range;

/// The deepest nesting of elements.
pub const MAX_DEPTH: usize = 256;
/// The most attributes of one element.
pub const MAX_ATTRIBUTES: usize = 1024;

/// Why a part could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    /// What is wrong.
    pub message: &'static str,
    /// Where, as a byte offset.
    pub at: usize,
}

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at byte {}", self.message, self.at)
    }
}

/// A piece of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token<'a> {
    /// `<name a="b">` or, with `empty`, `<name a="b"/>`.
    Start {
        /// The name as written, with its prefix.
        name: &'a str,
        /// The attributes, as written.
        attrs: &'a str,
        /// Whether the element closes itself.
        empty: bool,
    },
    /// `</name>`.
    End {
        /// The name as written.
        name: &'a str,
    },
    /// Text between tags, as written, with its `&amp;` and the like.
    Text(&'a str),
    /// The inside of `<![CDATA[ ]]>`, which is text as it stands.
    CData(&'a str),
    /// A comment, a processing instruction or the XML declaration.
    Other,
}

/// The name without its prefix: `t` for `a:t`.
pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':') || b >= 0x80
}

/// Walks a document.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    src: &'a str,
    pos: usize,
    open: Vec<&'a str>,
    seen_root: bool,
}

impl<'a> Reader<'a> {
    /// A reader at the start of a document. A byte order mark is skipped.
    pub fn new(src: &'a str) -> Self {
        let pos = if src.starts_with('\u{feff}') { 3 } else { 0 };
        Self {
            src,
            pos,
            open: Vec::new(),
            seen_root: false,
        }
    }

    /// How deep the reader stands: the number of elements open.
    pub fn depth(&self) -> usize {
        self.open.len()
    }

    /// Where the reader stands.
    pub fn position(&self) -> usize {
        self.pos
    }

    fn fail<T>(&self, message: &'static str) -> Result<T, XmlError> {
        Err(XmlError {
            message,
            at: self.pos,
        })
    }

    /// The next piece and the bytes it takes up. `None` at the end, which
    /// is reached only when every element was closed.
    pub fn next_token(&mut self) -> Result<Option<(Token<'a>, Range<usize>)>, XmlError> {
        let bytes = self.src.as_bytes();
        let start = self.pos;
        if start >= bytes.len() {
            if !self.open.is_empty() {
                return self.fail("the document ends inside an element");
            }
            if !self.seen_root {
                return self.fail("the document has no element");
            }
            return Ok(None);
        }
        if bytes[start] != b'<' {
            let end = self.src[start..]
                .find('<')
                .map_or(bytes.len(), |i| start + i);
            let text = &self.src[start..end];
            if self.open.is_empty() && !text.trim().is_empty() {
                return self.fail("text outside the root element");
            }
            self.pos = end;
            return Ok(Some((Token::Text(text), start..end)));
        }
        let rest = &self.src[start..];
        if let Some(body) = rest.strip_prefix("<!--") {
            let Some(end) = body.find("-->") else {
                return self.fail("a comment is not closed");
            };
            self.pos = start + 4 + end + 3;
            return Ok(Some((Token::Other, start..self.pos)));
        }
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let Some(end) = body.find("]]>") else {
                return self.fail("a CDATA section is not closed");
            };
            if self.open.is_empty() {
                return self.fail("text outside the root element");
            }
            self.pos = start + 9 + end + 3;
            return Ok(Some((Token::CData(&body[..end]), start..self.pos)));
        }
        if let Some(body) = rest.strip_prefix("<?") {
            let Some(end) = body.find("?>") else {
                return self.fail("a processing instruction is not closed");
            };
            self.pos = start + 2 + end + 2;
            return Ok(Some((Token::Other, start..self.pos)));
        }
        if rest.starts_with("<!") {
            // A document type could define entities that expand without
            // end, or point outside the file. Workbooks have none.
            return self.fail("a document type declaration is not allowed");
        }
        if let Some(body) = rest.strip_prefix("</") {
            let Some(end) = body.find('>') else {
                return self.fail("an end tag is not closed");
            };
            let name = body[..end].trim_end();
            match self.open.pop() {
                Some(open) if open == name => {}
                _ => return self.fail("an end tag does not match its start tag"),
            }
            self.pos = start + 2 + end + 1;
            return Ok(Some((Token::End { name }, start..self.pos)));
        }
        // A start tag.
        let mut i = start + 1;
        while i < bytes.len() && is_name_byte(bytes[i]) {
            i += 1;
        }
        if i == start + 1 {
            return self.fail("a tag has no name");
        }
        let name = &self.src[start + 1..i];
        let attrs_start = i;
        // Find the end of the tag, stepping over quoted values.
        let mut quote: Option<u8> = None;
        loop {
            let Some(&b) = bytes.get(i) else {
                return self.fail("a start tag is not closed");
            };
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {
                    if b == b'<' {
                        return self.fail("a < inside an attribute");
                    }
                }
                None => match b {
                    b'"' | b'\'' => quote = Some(b),
                    b'>' => break,
                    b'<' => return self.fail("a < inside a tag"),
                    _ => {}
                },
            }
            i += 1;
        }
        let empty = i > attrs_start && bytes[i - 1] == b'/';
        let attrs_end = if empty { i - 1 } else { i };
        let attrs = &self.src[attrs_start..attrs_end];
        if self.open.is_empty() {
            if self.seen_root {
                return self.fail("a second root element");
            }
            self.seen_root = true;
        }
        if !empty {
            if self.open.len() >= MAX_DEPTH {
                return self.fail("the elements are nested too deeply");
            }
            self.open.push(name);
        }
        self.pos = i + 1;
        // The attributes are checked here once, so that later reading of
        // them cannot fail.
        let mut count = 0;
        for a in Attrs::new(attrs) {
            if a.is_none() {
                self.pos = attrs_start;
                return self.fail("an attribute is not well formed");
            }
            count += 1;
            if count > MAX_ATTRIBUTES {
                self.pos = attrs_start;
                return self.fail("an element has too many attributes");
            }
        }
        Ok(Some((Token::Start { name, attrs, empty }, start..self.pos)))
    }

    /// Reads on to the end of the element whose start tag was just read,
    /// and gives the bytes of its inside and the place right after its end
    /// tag. Call it only after a start tag that was not empty.
    pub fn skip_element(&mut self) -> Result<(Range<usize>, usize), XmlError> {
        let depth = self.open.len();
        let inner_start = self.pos;
        loop {
            match self.next_token()? {
                Some((Token::End { .. }, span)) if self.open.len() < depth => {
                    return Ok((inner_start..span.start, span.end));
                }
                Some(_) => {}
                None => return self.fail("the document ends inside an element"),
            }
        }
    }

    /// The text inside the element whose start tag was just read, with that
    /// of the elements within it.
    pub fn whole_text(&mut self) -> Result<String, XmlError> {
        self.whole_text_and_tags().map(|(text, _)| text)
    }

    /// The same, and whether there are elements within it.
    pub fn whole_text_and_tags(&mut self) -> Result<(String, bool), XmlError> {
        let depth = self.open.len();
        let mut out = String::new();
        let mut tags = false;
        loop {
            match self.next_token()? {
                Some((Token::Text(t), _)) => out.push_str(&unescape(t)),
                Some((Token::CData(t), _)) => out.push_str(&line_ends(t)),
                Some((Token::End { .. }, _)) if self.open.len() < depth => return Ok((out, tags)),
                Some((Token::Start { .. }, _)) => tags = true,
                Some(_) => {}
                None => return self.fail("the document ends inside an element"),
            }
        }
    }

    /// The text inside the element whose start tag was just read, with
    /// entities resolved and the text of elements within it left out.
    pub fn text(&mut self) -> Result<String, XmlError> {
        let depth = self.open.len();
        let mut out = String::new();
        loop {
            match self.next_token()? {
                Some((Token::Text(t), _)) if self.open.len() == depth => {
                    out.push_str(&unescape(t));
                }
                Some((Token::CData(t), _)) if self.open.len() == depth => {
                    out.push_str(&line_ends(t));
                }
                Some((Token::End { .. }, _)) if self.open.len() < depth => return Ok(out),
                Some(_) => {}
                None => return self.fail("the document ends inside an element"),
            }
        }
    }
}

/// The attributes of a start tag, one after the other: the name as written
/// and the value as written. An item is `None` where the text is not an
/// attribute; a reader has checked that before it hands attributes out.
#[derive(Debug, Clone)]
pub struct Attrs<'a> {
    rest: &'a str,
    base: usize,
    done: bool,
}

impl<'a> Attrs<'a> {
    /// The attributes in the text between the name and the end of a tag.
    pub fn new(text: &'a str) -> Self {
        Self {
            rest: text,
            base: 0,
            done: false,
        }
    }
}

/// One attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attr<'a> {
    /// The name as written, with its prefix.
    pub name: &'a str,
    /// The value as written, with its `&amp;` and the like.
    pub raw: &'a str,
    /// Where the value stands in the text of the attributes, without its
    /// quotes.
    pub start: usize,
}

impl Attr<'_> {
    /// The value with entities resolved.
    pub fn value(&self) -> Cow<'_, str> {
        unescape(self.raw)
    }
}

impl<'a> Iterator for Attrs<'a> {
    type Item = Option<Attr<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let trimmed = self.rest.trim_start();
        self.base += self.rest.len() - trimmed.len();
        if trimmed.is_empty() {
            self.done = true;
            return None;
        }
        let bad = |s: &mut Self| {
            s.done = true;
            Some(None)
        };
        let bytes = trimmed.as_bytes();
        let mut i = 0;
        while i < bytes.len() && is_name_byte(bytes[i]) {
            i += 1;
        }
        if i == 0 {
            return bad(self);
        }
        let name = &trimmed[..i];
        let after = trimmed[i..].trim_start();
        let Some(after_eq) = after.strip_prefix('=') else {
            return bad(self);
        };
        let value = after_eq.trim_start();
        let quote = match value.as_bytes().first() {
            Some(b'"') => '"',
            Some(b'\'') => '\'',
            _ => return bad(self),
        };
        let Some(end) = value[1..].find(quote) else {
            return bad(self);
        };
        let raw = &value[1..1 + end];
        if raw.contains('<') {
            return bad(self);
        }
        let consumed = trimmed.len() - value.len() + 1 + end + 1;
        let start = self.base + (trimmed.len() - value.len()) + 1;
        self.rest = &trimmed[consumed..];
        self.base += consumed;
        // After a value comes white space or the end.
        if !self.rest.is_empty() && !self.rest.starts_with(|c: char| c.is_ascii_whitespace()) {
            return bad(self);
        }
        Some(Some(Attr { name, raw, start }))
    }
}

/// The value of an attribute by its name as written, such as `r` or
/// `r:id`.
pub fn attr<'a>(attrs: &'a str, name: &str) -> Option<Cow<'a, str>> {
    attr_raw(attrs, name).map(|a| unescape(a.raw))
}

/// An attribute by its name as written.
pub fn attr_raw<'a>(attrs: &'a str, name: &str) -> Option<Attr<'a>> {
    Attrs::new(attrs).flatten().find(|a| a.name == name)
}

/// The value of an attribute by its name without prefix, such as `id` for
/// `r:id`. Attributes that declare namespaces are passed over.
pub fn attr_local<'a>(attrs: &'a str, name: &str) -> Option<Cow<'a, str>> {
    Attrs::new(attrs)
        .flatten()
        .find(|a| !a.name.starts_with("xmlns") && local(a.name) == name)
        .map(|a| unescape(a.raw))
}

/// The ends of lines as XML wants them read: a carriage return that is not
/// written as `&#13;` is none.
pub(crate) fn line_ends(raw: &str) -> Cow<'_, str> {
    if raw.contains('\r') {
        raw.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        raw.into()
    }
}

/// Text with `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;` and numbered
/// characters resolved. Anything else that starts with `&` stays as it is.
/// Lines that end as Windows ends them come out ending with `\n`.
pub fn unescape(raw: &str) -> Cow<'_, str> {
    let raw = line_ends(raw);
    if !raw.contains('&') {
        return raw;
    }
    let raw = &*raw;
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.as_bytes().iter().take(12).position(|b| *b == b';');
        let resolved = end.and_then(|e| {
            let name = &rest[1..e];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let code = if let Some(hex) = name.strip_prefix("#x") {
                        u32::from_str_radix(hex, 16).ok()
                    } else if let Some(dec) = name.strip_prefix('#') {
                        dec.parse::<u32>().ok()
                    } else {
                        None
                    };
                    // Characters XML cannot hold stay unresolved.
                    code.and_then(char::from_u32).filter(|c| {
                        matches!(c, '\t' | '\n' | '\r')
                            || (*c >= ' ' && *c != '\u{fffe}' && *c != '\u{ffff}')
                    })
                }
            };
            ch.map(|c| (c, e + 1))
        });
        match resolved {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Text made safe to stand between tags. Characters XML cannot hold are
/// left out.
pub fn escape_text(text: &str) -> Cow<'_, str> {
    escape(text, false)
}

/// More than may be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

/// A document in which every text stands in one piece: without comments and
/// instructions, which may stand in the middle of a word, and with CDATA
/// written as other text. Whatever reads a part sees the text a program for
/// spreadsheets sees. `None` if there is nothing to do, or if it is not sound
/// XML, which the one who reads it will say. It takes up to `most` bytes.
pub fn in_one_piece(xml: &str, most: u64) -> Result<Option<String>, TooLong> {
    const AT_ONCE: usize = 1 << 16;
    let head = usize::from(xml.starts_with("<?"));
    if !xml.contains("<!") && !xml[head..].contains("<?") {
        return Ok(None);
    }
    let mut out = String::with_capacity(xml.len());
    let mut copied = 0;
    // Whether the text that follows is joined to something.
    let mut joined = false;
    let mut r = Reader::new(xml);
    loop {
        let (t, span) = match r.next_token() {
            Ok(Some(next)) => next,
            Ok(None) => break,
            Err(_) => return Ok(None),
        };
        match t {
            Token::CData(text) => {
                out.push_str(&xml[copied..span.start]);
                let text = line_ends(text);
                let mut rest = &*text;
                while !rest.is_empty() {
                    let mut end = rest.len().min(AT_ONCE);
                    while !rest.is_char_boundary(end) {
                        end -= 1;
                    }
                    out.push_str(&escape_text(&rest[..end]));
                    rest = &rest[end..];
                    if out.len() as u64 > most {
                        return Err(TooLong);
                    }
                }
            }
            // The first is the declaration.
            Token::Other if span.start > 0 => out.push_str(&xml[copied..span.start]),
            // What was apart may not come to be the end of a CDATA section.
            Token::Text(text) if joined => {
                joined = false;
                let brackets = text.len() - text.trim_start_matches(']').len();
                if !text[brackets..].starts_with('>') {
                    continue;
                }
                out.push_str(&text[..brackets]);
                out.push_str("&gt;");
                copied = span.start + brackets + 1;
                continue;
            }
            _ => {
                joined = false;
                continue;
            }
        }
        joined = true;
        copied = span.end;
    }
    out.push_str(&xml[copied..]);
    if out.len() as u64 > most {
        return Err(TooLong);
    }
    Ok(Some(out))
}

/// The same for what need not be sound XML, such as old drawings.
pub fn loosely_in_one_piece(text: &str) -> Cow<'_, str> {
    if !text.contains("<!--") && !text.contains("<![CDATA[") && !text.contains("<?") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let (before, tail) = rest.split_at(at);
        out.push_str(before);
        let pieces = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")];
        let found =
            (pieces.iter()).find_map(|(open, close)| Some((tail.strip_prefix(open)?, close)));
        rest = match found {
            None => {
                out.push('<');
                &tail[1..]
            }
            Some((body, close)) => {
                let Some(end) = body.find(close) else {
                    out.push_str(tail);
                    return Cow::Owned(out);
                };
                if *close == "]]>" {
                    out.push_str(&escape_text(&body[..end]));
                }
                &body[end + close.len()..]
            }
        };
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Text made safe to stand in an attribute in double quotes.
pub fn escape_attr(text: &str) -> Cow<'_, str> {
    escape(text, true)
}

fn allowed(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}')
}

fn escape(text: &str, attribute: bool) -> Cow<'_, str> {
    let needs = |c: char| {
        matches!(c, '&' | '<' | '>')
            || !allowed(c)
            || (attribute && matches!(c, '"' | '\t' | '\n' | '\r'))
            || c == '\r'
    };
    if !text.chars().any(needs) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\t' if attribute => out.push_str("&#9;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c if !allowed(c) => {}
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(src: &str) -> Result<Vec<String>, XmlError> {
        let mut r = Reader::new(src);
        let mut out = Vec::new();
        while let Some((t, span)) = r.next_token()? {
            assert_eq!(&src[span.clone()].len(), &span.len());
            out.push(match t {
                Token::Start { name, attrs, empty } => {
                    format!("<{name}|{}|{}>", attrs.trim(), if empty { "/" } else { "" })
                }
                Token::End { name } => format!("</{name}>"),
                Token::Text(t) => format!("T:{t}"),
                Token::CData(t) => format!("C:{t}"),
                Token::Other => "O".to_owned(),
            });
        }
        Ok(out)
    }

    #[test]
    fn a_document_is_walked() {
        let src = "\u{feff}<?xml version=\"1.0\"?>\n<a x='1' y = \"a>b\"><!-- c --><b:c/>t &amp; u<![CDATA[<raw>]]></a>\n";
        let t = tokens(src).expect("tokens");
        assert_eq!(
            t,
            [
                "O",
                "T:\n",
                "<a|x='1' y = \"a>b\"|>",
                "O",
                "<b:c||/>",
                "T:t &amp; u",
                "C:<raw>",
                "</a>",
                "T:\n"
            ]
        );
        assert_eq!(attr("x='1' y = \"a&gt;b\"", "y").as_deref(), Some("a>b"));
        assert_eq!(
            attr_local(" r:id=\"rId3\" xmlns:id=\"u\"", "id").as_deref(),
            Some("rId3")
        );
        assert_eq!(local("a:t"), "t");
    }

    #[test]
    fn spans_cover_the_whole_text() {
        let src = "<a><b k=\"v\">x</b><c/></a>";
        let mut r = Reader::new(src);
        let mut joined = String::new();
        while let Some((_, span)) = r.next_token().expect("token") {
            joined.push_str(&src[span]);
        }
        assert_eq!(joined, src);
        let mut r = Reader::new(src);
        r.next_token().expect("a");
        r.next_token().expect("b");
        assert_eq!(r.text().expect("text"), "x");
        let mut r = Reader::new(src);
        r.next_token().expect("a");
        let (inner, after) = r.skip_element().expect("skip");
        assert_eq!(&src[inner], "<b k=\"v\">x</b><c/>");
        assert_eq!(after, src.len());
    }

    #[test]
    fn what_is_not_xml_is_turned_down() {
        for bad in [
            "",
            "   ",
            "text",
            "<a>",
            "<a></b>",
            "<a/><b/>",
            "</a>",
            "<a x=1/>",
            "<a x='1/>",
            "<a x='1' x/>",
            "<a x='1'y='2'/>",
            "<a x='<'/>",
            "<a><!-- </a>",
            "<a><![CDATA[ </a>",
            "<a><?pi </a>",
            "<>",
            "<a",
            "<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>",
            "<a><!ENTITY x 'y'></a>",
            "<a/>trailing",
        ] {
            assert!(tokens(bad).is_err(), "{bad:?}");
        }
        let deep = format!("{}{}", "<a>".repeat(300), "</a>".repeat(300));
        assert_eq!(
            tokens(&deep).expect_err("deep").message,
            "the elements are nested too deeply"
        );
        let many: String = (0..2000).map(|i| format!(" a{i}='1'")).collect();
        assert!(tokens(&format!("<a{many}/>")).is_err());
        // Every cut of a document is answered, not crashed on.
        let src = "<?xml version=\"1.0\"?><a x='1'><b>t&amp;</b><![CDATA[c]]><!--d--></a>";
        for cut in 0..src.len() {
            let _ = tokens(&src[..cut]);
        }
    }

    #[test]
    fn entities() {
        assert_eq!(
            unescape("a &lt; b &amp;&amp; c &#65;&#x42; &quot;&apos;"),
            "a < b && c AB \"'"
        );
        // Unknown and broken ones stay as they are.
        assert_eq!(
            unescape("&nbsp; &#0; &#xD800; &; & &#99999999999;"),
            "&nbsp; &#0; &#xD800; &; & &#99999999999;"
        );
        assert_eq!(
            escape_text("a<b>&\"c\"\u{1}\r"),
            "a&lt;b&gt;&amp;\"c\"&#13;"
        );
        assert_eq!(escape_attr("a\"b\n<"), "a&quot;b&#10;&lt;");
        assert_eq!(unescape(&escape_attr("x\ty\"z&")), "x\ty\"z&");
        // A long run of many-byte characters after an & is no trap.
        assert_eq!(unescape("&äöüäöüäöüäöü;"), "&äöüäöüäöüäöü;");
    }
}
