//! PDF's objects, and the lexer and parser that read them from a file or a
//! content stream (ISO 32000-1 §7.2–7.3).

use std::sync::Arc;

/// An indirect object's number and generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ref(pub u32, pub u16);

/// A dictionary: its keys (names, without the `/`) in the order read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict(pub Vec<(String, Obj)>);

/// A stream: its dictionary and its bytes as they are in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub dict: Dict,
    pub data: Arc<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Obj {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(Vec<u8>),
    Name(String),
    Array(Vec<Obj>),
    Dict(Dict),
    Stream(Stream),
    Ref(Ref),
}

impl Dict {
    pub fn get(&self, key: &str) -> Option<&Obj> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some_and(|o| !matches!(o, Obj::Null))
    }

    pub fn set(&mut self, key: &str, v: Obj) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some(e) => e.1 = v,
            None => self.0.push((key.to_owned(), v)),
        }
    }

    /// A name's value (`/Type /Page`: `Some("Page")`).
    pub fn name(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Obj::as_name)
    }
}

impl Obj {
    pub fn as_name(&self) -> Option<&str> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Obj::Int(i) => Some(i as f64),
            Obj::Real(r) => Some(r),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Obj::Int(i) => Some(i),
            Obj::Real(r) => Some(r as i64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Obj]> {
        match self {
            Obj::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) => Some(d),
            Obj::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&[u8]> {
        match self {
            Obj::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Obj::Bool(b) => Some(b),
            _ => None,
        }
    }

    /// Numbers in an array (others skipped).
    pub fn numbers(&self) -> Vec<f64> {
        self.as_array()
            .map(|a| a.iter().filter_map(Obj::as_f64).collect())
            .unwrap_or_default()
    }
}

/// What the lexer reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Tok<'a> {
    Int(i64),
    Real(f64),
    Str(Vec<u8>),
    Name(String),
    ArrayOpen,
    ArrayClose,
    DictOpen,
    DictClose,
    /// A bare word: `true`, `obj`, `R`, an operator.
    Word(&'a [u8]),
    End,
}

pub fn is_white(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

pub fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Clone)]
pub struct Lexer<'a> {
    pub b: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(b: &'a [u8], pos: usize) -> Lexer<'a> {
        Lexer { b, pos }
    }

    pub fn skip_white(&mut self) {
        while self.pos < self.b.len() {
            let c = self.b[self.pos];
            if is_white(c) {
                self.pos += 1;
            } else if c == b'%' {
                while self.pos < self.b.len() && !matches!(self.b[self.pos], b'\r' | b'\n') {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    pub fn next(&mut self) -> Tok<'a> {
        self.skip_white();
        let b = self.b;
        let Some(&c) = b.get(self.pos) else {
            return Tok::End;
        };
        match c {
            b'[' => {
                self.pos += 1;
                Tok::ArrayOpen
            }
            b']' => {
                self.pos += 1;
                Tok::ArrayClose
            }
            b'{' | b'}' => {
                self.pos += 1;
                Tok::Word(&b[self.pos - 1..self.pos])
            }
            b'<' if b.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Tok::DictOpen
            }
            b'>' if b.get(self.pos + 1) == Some(&b'>') => {
                self.pos += 2;
                Tok::DictClose
            }
            b'<' => {
                self.pos += 1;
                let mut out = Vec::new();
                let mut half: Option<u8> = None;
                while let Some(&c) = b.get(self.pos) {
                    self.pos += 1;
                    if c == b'>' {
                        break;
                    }
                    if let Some(v) = hex(c) {
                        match half.take() {
                            Some(h) => out.push(h << 4 | v),
                            None => half = Some(v),
                        }
                    }
                }
                if let Some(h) = half {
                    out.push(h << 4);
                }
                Tok::Str(out)
            }
            b'(' => {
                self.pos += 1;
                Tok::Str(self.literal())
            }
            b'/' => {
                self.pos += 1;
                let mut name = Vec::new();
                while let Some(&c) = b.get(self.pos) {
                    if is_white(c) || is_delim(c) {
                        break;
                    }
                    self.pos += 1;
                    if c == b'#'
                        && let (Some(h), Some(l)) = (
                            b.get(self.pos).copied().and_then(hex),
                            b.get(self.pos + 1).copied().and_then(hex),
                        )
                    {
                        name.push(h << 4 | l);
                        self.pos += 2;
                        continue;
                    }
                    name.push(c);
                }
                Tok::Name(
                    String::from_utf8(name)
                        .unwrap_or_else(|e| e.into_bytes().iter().map(|&c| c as char).collect()),
                )
            }
            b')' | b'>' => {
                self.pos += 1;
                self.next()
            }
            _ => {
                let start = self.pos;
                while let Some(&c) = b.get(self.pos) {
                    if is_white(c) || is_delim(c) {
                        break;
                    }
                    self.pos += 1;
                }
                if self.pos == start {
                    self.pos += 1;
                    return self.next();
                }
                let w = &b[start..self.pos];
                number(w).unwrap_or(Tok::Word(w))
            }
        }
    }

    fn literal(&mut self) -> Vec<u8> {
        let b = self.b;
        let mut out = Vec::new();
        let mut depth = 1;
        while let Some(&c) = b.get(self.pos) {
            self.pos += 1;
            match c {
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                b'\\' => {
                    let Some(&e) = b.get(self.pos) else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if b.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match b.get(self.pos) {
                                    Some(&d @ b'0'..=b'7') => {
                                        v = v * 8 + (d - b'0') as u32;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        _ => out.push(e),
                    }
                }
                _ => out.push(c),
            }
        }
        out
    }
}

fn number(w: &[u8]) -> Option<Tok<'static>> {
    let first = *w.first()?;
    if !(first.is_ascii_digit() || matches!(first, b'+' | b'-' | b'.')) {
        return None;
    }
    let s = std::str::from_utf8(w).ok()?;
    if let Ok(i) = s.parse::<i64>() {
        return Some(Tok::Int(i));
    }
    // (`--5`, `1.2.3`, `-.5`: as readers take them)
    let t = s.trim_start_matches(['+', '-']);
    let neg = s.len() - t.len() > 0 && s.starts_with('-');
    let mut seen_dot = false;
    let clean: String = t
        .chars()
        .take_while(|&c| {
            c.is_ascii_digit() || (c == '.' && !std::mem::replace(&mut seen_dot, true))
        })
        .collect();
    if clean.is_empty() || clean == "." {
        return if s.chars().all(|c| matches!(c, '+' | '-' | '.' | '0'..='9')) {
            Some(Tok::Real(0.0))
        } else {
            None
        };
    }
    let v: f64 = clean.parse().ok()?;
    Some(Tok::Real(if neg { -v } else { v }))
}

/// Reads objects from a lexer: `n g R` references where `refs`, and a
/// stream's bytes after its dictionary (its length, as given or found).
pub struct Parser<'a> {
    pub lex: Lexer<'a>,
    pub refs: bool,
}

impl<'a> Parser<'a> {
    pub fn new(b: &'a [u8], pos: usize, refs: bool) -> Parser<'a> {
        Parser {
            lex: Lexer::new(b, pos),
            refs,
        }
    }

    /// The next object; `None` at the end (or a stray close).
    pub fn object(&mut self) -> Option<Obj> {
        let t = self.lex.next();
        self.object_from(t, 0)
    }

    pub fn object_from(&mut self, t: Tok<'a>, depth: u32) -> Option<Obj> {
        if depth > 200 {
            return None;
        }
        Some(match t {
            Tok::Int(i) => {
                if self.refs && i >= 0 {
                    let save = self.lex.pos;
                    if let Tok::Int(g) = self.lex.next()
                        && g >= 0
                        && self.lex.next() == Tok::Word(b"R")
                    {
                        return Some(Obj::Ref(Ref(i as u32, g as u16)));
                    }
                    self.lex.pos = save;
                }
                Obj::Int(i)
            }
            Tok::Real(r) => Obj::Real(r),
            Tok::Str(s) => Obj::Str(s),
            Tok::Name(n) => Obj::Name(n),
            Tok::ArrayOpen => {
                let mut v = Vec::new();
                loop {
                    match self.lex.next() {
                        Tok::ArrayClose | Tok::End => break,
                        Tok::DictClose => continue,
                        t => match self.object_from(t, depth + 1) {
                            Some(o) => v.push(o),
                            None => break,
                        },
                    }
                }
                Obj::Array(v)
            }
            Tok::DictOpen => {
                let mut d = Dict::default();
                loop {
                    match self.lex.next() {
                        Tok::DictClose | Tok::End => break,
                        Tok::Name(k) => {
                            let t = self.lex.next();
                            if t == Tok::DictClose {
                                d.set(&k, Obj::Null);
                                break;
                            }
                            let v = self.object_from(t, depth + 1).unwrap_or(Obj::Null);
                            d.set(&k, v);
                        }
                        // (junk in a dictionary: passed over)
                        _ => {}
                    }
                }
                Obj::Dict(d)
            }
            Tok::Word(b"true") => Obj::Bool(true),
            Tok::Word(b"false") => Obj::Bool(false),
            Tok::Word(b"null") => Obj::Null,
            Tok::Word(_) | Tok::ArrayClose | Tok::DictClose | Tok::End => return None,
        })
    }

    /// After a dictionary: its stream's bytes, if `stream` follows. `len`:
    /// the length the dictionary gives, resolved.
    pub fn stream_after(&mut self, len: Option<usize>) -> Option<Vec<u8>> {
        let save = self.lex.pos;
        if self.lex.next() != Tok::Word(b"stream") {
            self.lex.pos = save;
            return None;
        }
        let b = self.lex.b;
        let mut start = self.lex.pos;
        if b.get(start) == Some(&b'\r') {
            start += 1;
        }
        if b.get(start) == Some(&b'\n') {
            start += 1;
        }
        // the length given, where `endstream` is there after it
        if let Some(n) = len {
            let end = start.saturating_add(n);
            if end <= b.len() {
                let mut l = Lexer::new(b, end);
                l.skip_white();
                if b[l.pos..].starts_with(b"endstream") {
                    self.lex.pos = l.pos + 9;
                    return Some(b[start..end].to_vec());
                }
            }
        }
        // else as far as `endstream`
        let rest = &b[start..];
        let at = find(rest, b"endstream").unwrap_or(rest.len());
        let mut end = start + at;
        while end > start && matches!(b[end - 1], b'\r' | b'\n') {
            end -= 1;
        }
        self.lex.pos = (start + at + 9).min(b.len());
        Some(b[start..end].to_vec())
    }
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let first = needle[0];
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        {
            let k = hay[i..hay.len() - needle.len() + 1]
                .iter()
                .position(|&c| c == first)?;
            i += k;
            if &hay[i..i + needle.len()] == needle {
                return Some(i);
            }
            i += 1;
        }
    }
    None
}

pub fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    (0..=hay.len() - needle.len())
        .rev()
        .find(|&i| &hay[i..i + needle.len()] == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_are_read_as_written() {
        let mut p = Parser::new(b"<< /Type /Page /Kids [1 0 R 2 0 R] /N -3.5 /S (a\\(b\\)\\101) /H <414> /E#20x true >>", 0, true);
        let Some(Obj::Dict(d)) = p.object() else {
            panic!()
        };
        assert_eq!(d.name("Type"), Some("Page"));
        assert_eq!(
            d.get("Kids"),
            Some(&Obj::Array(vec![Obj::Ref(Ref(1, 0)), Obj::Ref(Ref(2, 0))]))
        );
        assert_eq!(d.get("N"), Some(&Obj::Real(-3.5)));
        assert_eq!(d.get("S"), Some(&Obj::Str(b"a(b)A".to_vec())));
        assert_eq!(d.get("H"), Some(&Obj::Str(vec![0x41, 0x40])));
        assert_eq!(d.get("E x"), Some(&Obj::Bool(true)));
    }

    #[test]
    fn a_stream_is_its_length_or_as_far_as_endstream() {
        let mut p = Parser::new(b"<< /Length 5 >>\nstream\r\nhello\nendstream", 0, true);
        p.object();
        assert_eq!(p.stream_after(Some(5)), Some(b"hello".to_vec()));
        let mut p = Parser::new(b"<< /Length 99 >>\nstream\nhi there\nendstream", 0, true);
        p.object();
        assert_eq!(p.stream_after(Some(99)), Some(b"hi there".to_vec()));
    }
}
