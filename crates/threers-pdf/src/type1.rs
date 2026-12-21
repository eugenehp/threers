//! Type 1 font programs (as `FontFile` embeds them, TeX's fonts among
//! them): the clear part's matrix and encoding, the eexec part decrypted,
//! its subroutines and charstrings, and charstrings run into outlines
//! (flex and `seac` accents included; hints passed over).

use std::collections::HashMap;

use crate::object::{find, Lexer, Tok};
use crate::raster::{Path, Seg};

pub struct Type1 {
    pub matrix: [f64; 6],
    /// The font's own encoding: a code's glyph name.
    pub encoding: HashMap<u8, String>,
    /// Whether it says it's the Standard Encoding.
    pub standard: bool,
    subrs: Vec<Vec<u8>>,
    pub glyphs: HashMap<String, Vec<u8>>,
}

fn decrypt(data: &[u8], key: u16, skip: usize) -> Vec<u8> {
    let mut r = key;
    let mut out = Vec::with_capacity(data.len());
    for &c in data {
        out.push(c ^ (r >> 8) as u8);
        r = (c as u16)
            .wrapping_add(r)
            .wrapping_mul(52845)
            .wrapping_add(22719);
    }
    out.drain(..skip.min(out.len()));
    out
}

/// PFB segments joined, where the program is in them.
fn unwrap_pfb(data: &[u8]) -> Vec<u8> {
    if data.first() != Some(&0x80) {
        return data.to_vec();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + 6 <= data.len() && data[i] == 0x80 && data[i + 1] != 3 {
        let n = u32::from_le_bytes([data[i + 2], data[i + 3], data[i + 4], data[i + 5]]) as usize;
        let end = (i + 6 + n).min(data.len());
        out.extend_from_slice(&data[i + 6..end]);
        i = end;
    }
    out
}

impl Type1 {
    /// The program; `clear`: the length of its clear part (`Length1`), 0
    /// to look for `eexec`.
    pub fn new(data: &[u8], clear: usize) -> Option<Type1> {
        let data = unwrap_pfb(data);
        let at = find(&data, b"eexec")
            .map(|e| e + 5)
            .or((clear > 0 && clear < data.len()).then_some(clear))?;
        let head = &data[..at];
        let mut body = &data[at..];
        while let Some((&c, rest)) = body.split_first() {
            if matches!(c, b'\r' | b'\n' | b' ' | b'\t') {
                body = rest;
            } else {
                break;
            }
        }
        // (hex-encoded where its first bytes are hex digits)
        let bin: Vec<u8> = if body.len() >= 4 && body[..4].iter().all(|c| c.is_ascii_hexdigit()) {
            let mut out = Vec::new();
            let mut half = None;
            for &c in body {
                let v = match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    b'A'..=b'F' => c - b'A' + 10,
                    _ => continue,
                };
                match half.take() {
                    Some(h) => out.push(h << 4 | v),
                    None => half = Some(v),
                }
            }
            out
        } else {
            body.to_vec()
        };
        let private = decrypt(&bin, 55665, 4);
        let mut t = Type1 {
            matrix: [0.001, 0.0, 0.0, 0.001, 0.0, 0.0],
            encoding: HashMap::new(),
            standard: false,
            subrs: Vec::new(),
            glyphs: HashMap::new(),
        };
        t.read_clear(head);
        t.read_private(&private);
        (!t.glyphs.is_empty()).then_some(t)
    }

    fn read_clear(&mut self, head: &[u8]) {
        if let Some(m) = find(head, b"/FontMatrix") {
            let mut l = Lexer::new(head, m + 11);
            let mut v = Vec::new();
            loop {
                match l.next() {
                    Tok::Int(i) => v.push(i as f64),
                    Tok::Real(r) => v.push(r),
                    Tok::ArrayOpen | Tok::Word(b"{") => {}
                    _ => break,
                }
                if v.len() == 6 {
                    break;
                }
            }
            if v.len() == 6 {
                self.matrix = [v[0], v[1], v[2], v[3], v[4], v[5]];
            }
        }
        if let Some(e) = find(head, b"/Encoding") {
            let mut l = Lexer::new(head, e + 9);
            if matches!(l.next(), Tok::Word(b"StandardEncoding")) {
                self.standard = true;
                return;
            }
            // `dup 65 /A put`, to `readonly def` or `def`
            let mut prev: Vec<Tok> = Vec::new();
            loop {
                let t = l.next();
                match &t {
                    Tok::End => break,
                    Tok::Word(b"def") | Tok::Word(b"readonly")
                        if prev.iter().any(|p| matches!(p, Tok::Word(b"put"))) =>
                    {
                        break
                    }
                    Tok::Word(b"put") => {
                        if let [.., Tok::Word(b"dup"), Tok::Int(c), Tok::Name(n)] = prev.as_slice()
                            && (0..256).contains(c)
                        {
                            self.encoding.insert(*c as u8, n.clone());
                        }
                    }
                    _ => {}
                }
                prev.push(t);
                if prev.len() > 8 {
                    prev.drain(..prev.len() - 4);
                }
            }
        }
    }

    fn read_private(&mut self, p: &[u8]) {
        let len_iv = find(p, b"/lenIV")
            .and_then(|i| match Lexer::new(p, i + 6).next() {
                Tok::Int(n) => Some(n),
                _ => None,
            })
            .unwrap_or(4);
        let cs = |b: &[u8]| {
            if len_iv < 0 {
                b.to_vec()
            } else {
                decrypt(b, 4330, len_iv as usize)
            }
        };
        // a binary token: `n RD <n bytes>` (or `-|`)
        let binary = |l: &mut Lexer| -> Option<Vec<u8>> {
            let Tok::Int(n) = l.next() else { return None };
            let Tok::Word(_) = l.next() else { return None };
            let start = l.pos + 1;
            let end = start.checked_add(n.max(0) as usize)?;
            let b = p.get(start..end)?;
            l.pos = end;
            Some(b.to_vec())
        };
        if let Some(s) = find(p, b"/Subrs") {
            let mut l = Lexer::new(p, s + 6);
            if let Tok::Int(n) = l.next() {
                self.subrs = vec![Vec::new(); n.clamp(0, 65536) as usize];
                loop {
                    match l.next() {
                        Tok::Word(b"dup") => {
                            let Tok::Int(i) = l.next() else { break };
                            let Some(b) = binary(&mut l) else { break };
                            if let Some(slot) = self.subrs.get_mut(i as usize) {
                                *slot = cs(&b);
                            }
                        }
                        Tok::Word(b"array")
                        | Tok::Word(b"NP")
                        | Tok::Word(b"|")
                        | Tok::Word(b"noaccess")
                        | Tok::Word(b"put") => {}
                        _ => break,
                    }
                }
            }
        }
        if let Some(c) = find(p, b"/CharStrings") {
            let mut l = Lexer::new(p, c + 12);
            loop {
                match l.next() {
                    Tok::Name(n) => {
                        let Some(b) = binary(&mut l) else { continue };
                        self.glyphs.insert(n, cs(&b));
                    }
                    Tok::End => break,
                    Tok::Word(b"end") if !self.glyphs.is_empty() => break,
                    _ => {}
                }
            }
        }
    }

    /// Glyph `name`'s outline (font units) and advance.
    pub fn glyph(&self, name: &str) -> Option<(Path, f64)> {
        let code = self.glyphs.get(name)?;
        let mut m = Machine {
            t: self,
            path: Path::default(),
            x: 0.0,
            y: 0.0,
            stack: Vec::new(),
            ps: Vec::new(),
            flex: None,
            width: 0.0,
            sbx: 0.0,
            depth: 0,
            done: false,
            open: false,
        };
        m.run(code);
        Some((m.path, m.width))
    }
}

struct Machine<'a> {
    t: &'a Type1,
    path: Path,
    x: f64,
    y: f64,
    stack: Vec<f64>,
    ps: Vec<f64>,
    flex: Option<Vec<(f64, f64)>>,
    width: f64,
    sbx: f64,
    depth: u32,
    done: bool,
    open: bool,
}

impl Machine<'_> {
    fn move_to(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        if let Some(f) = &mut self.flex {
            f.push((self.x, self.y));
            return;
        }
        if self.open {
            self.path.segs.push(Seg::Close);
        }
        self.path.segs.push(Seg::Move(self.x, self.y));
        self.open = true;
    }

    fn line_to(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        self.path.segs.push(Seg::Line(self.x, self.y));
    }

    fn curve(&mut self, d: [f64; 6]) {
        let (x1, y1) = (self.x + d[0], self.y + d[1]);
        let (x2, y2) = (x1 + d[2], y1 + d[3]);
        let (x3, y3) = (x2 + d[4], y2 + d[5]);
        self.path.segs.push(Seg::Cubic(x1, y1, x2, y2, x3, y3));
        (self.x, self.y) = (x3, y3);
    }

    fn run(&mut self, code: &[u8]) {
        self.depth += 1;
        if self.depth > 16 {
            return;
        }
        let mut i = 0;
        while i < code.len() && !self.done {
            let v = code[i];
            i += 1;
            if v >= 32 {
                let n = match v {
                    32..=246 => v as i32 - 139,
                    247..=250 => (v as i32 - 247) * 256 + *code.get(i).unwrap_or(&0) as i32 + 108,
                    251..=254 => -(v as i32 - 251) * 256 - *code.get(i).unwrap_or(&0) as i32 - 108,
                    _ => {
                        let b = code.get(i..i + 4).unwrap_or(&[0, 0, 0, 0]);
                        i += 4;
                        i32::from_be_bytes([b[0], b[1], b[2], b[3]])
                    }
                };
                if (247..=254).contains(&v) {
                    i += 1;
                }
                self.stack.push(n as f64);
                continue;
            }
            let s = std::mem::take(&mut self.stack);
            let a = |k: usize| s.get(k).copied().unwrap_or(0.0);
            match v {
                13 => {
                    // hsbw
                    self.sbx = a(0);
                    self.width = a(1);
                    (self.x, self.y) = (a(0), 0.0);
                }
                9 => {
                    if self.open {
                        self.path.segs.push(Seg::Close);
                        self.open = false;
                    }
                }
                21 => self.move_to(a(0), a(1)),
                22 => self.move_to(a(0), 0.0),
                4 => self.move_to(0.0, a(0)),
                5 => self.line_to(a(0), a(1)),
                6 => self.line_to(a(0), 0.0),
                7 => self.line_to(0.0, a(0)),
                8 => self.curve([a(0), a(1), a(2), a(3), a(4), a(5)]),
                30 => self.curve([0.0, a(0), a(1), a(2), a(3), 0.0]),
                31 => self.curve([a(0), 0.0, a(1), a(2), 0.0, a(3)]),
                10 => {
                    let n = a(s.len().saturating_sub(1));
                    let mut rest = s.clone();
                    rest.pop();
                    self.stack = rest;
                    if let Some(sub) = self.t.subrs.get(n as usize) {
                        let sub = sub.clone();
                        self.run(&sub);
                    }
                    continue;
                }
                11 => {
                    self.stack = s;
                    break;
                }
                14 => {
                    if self.open {
                        self.path.segs.push(Seg::Close);
                        self.open = false;
                    }
                    self.done = true;
                }
                1 | 3 => {}
                12 => {
                    let e = *code.get(i).unwrap_or(&0);
                    i += 1;
                    match e {
                        7 => {
                            // sbw
                            self.sbx = a(0);
                            self.width = a(2);
                            (self.x, self.y) = (a(0), a(1));
                        }
                        12 => {
                            let mut st = s.clone();
                            let d = st.pop().unwrap_or(1.0);
                            let n = st.pop().unwrap_or(0.0);
                            st.push(if d == 0.0 { 0.0 } else { n / d });
                            self.stack = st;
                            continue;
                        }
                        16 => {
                            // callothersubr: its arguments onto the PostScript stack
                            let mut st = s.clone();
                            let other = st.pop().unwrap_or(0.0) as i32;
                            let n = st.pop().unwrap_or(0.0).max(0.0) as usize;
                            let args: Vec<f64> = st.split_off(st.len().saturating_sub(n));
                            self.stack = st;
                            match other {
                                1 => {
                                    self.flex = Some(Vec::new());
                                }
                                0 => {
                                    if let Some(f) = self.flex.take()
                                        && f.len() >= 7
                                    {
                                        self.path.segs.push(Seg::Cubic(
                                            f[1].0, f[1].1, f[2].0, f[2].1, f[3].0, f[3].1,
                                        ));
                                        self.path.segs.push(Seg::Cubic(
                                            f[4].0, f[4].1, f[5].0, f[5].1, f[6].0, f[6].1,
                                        ));
                                        (self.x, self.y) = f[6];
                                    }
                                    self.ps = vec![self.y, self.x];
                                }
                                2 => {}
                                _ => {
                                    self.ps = args.into_iter().rev().collect();
                                    // (hint replacement: the subroutine's number, back)
                                    if other == 3 {
                                        self.ps = vec![3.0];
                                    }
                                }
                            }
                            continue;
                        }
                        17 => {
                            let mut st = s;
                            st.push(self.ps.pop().unwrap_or(0.0));
                            self.stack = st;
                            continue;
                        }
                        33 => {
                            (self.x, self.y) = (a(0), a(1));
                        }
                        6 => {
                            // seac: a base glyph and an accent, from the Standard Encoding
                            let (asb, adx, ady, bchar, achar) =
                                (a(0), a(1), a(2), a(3) as usize, a(4) as usize);
                            let names = crate::encoding::names(crate::encoding::Base::Standard);
                            let (base, accent) = (
                                names.get(bchar).cloned().flatten(),
                                names.get(achar).cloned().flatten(),
                            );
                            let base_sbx = self.sbx;
                            if let Some((p, w)) = base.and_then(|n| self.t.glyph(&n)) {
                                self.path.segs.extend(p.segs);
                                self.width = w;
                            }
                            if let Some((p, _)) = accent.and_then(|n| self.t.glyph(&n)) {
                                // (as FreeType places it: the composite's side bearing added)
                                self.path.segs.extend(
                                    p.transformed(&[1.0, 0.0, 0.0, 1.0, adx - asb + base_sbx, ady])
                                        .segs,
                                );
                            }
                            self.open = false;
                            self.done = true;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        self.depth -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encrypt(plain: &[u8], key: u16) -> Vec<u8> {
        let mut r = key;
        plain
            .iter()
            .map(|&p| {
                let c = p ^ (r >> 8) as u8;
                r = (c as u16)
                    .wrapping_add(r)
                    .wrapping_mul(52845)
                    .wrapping_add(22719);
                c
            })
            .collect()
    }

    #[test]
    fn a_glyph_is_read_from_its_encrypted_charstring() {
        // hsbw 0 500; rmoveto 100 0; rlineto 300 0; rlineto 0 400; closepath; endchar
        let n = |v: i32| (v + 139) as u8;
        let big = |v: i32| {
            let v = v - 108;
            vec![(v / 256 + 247) as u8, (v % 256) as u8]
        };
        let mut cs = vec![0u8; 4];
        cs.extend([n(0)]);
        cs.extend(big(500));
        cs.push(13);
        cs.extend([n(100), n(0), 21]);
        cs.extend(big(300));
        cs.extend([n(0), 5, n(0)]);
        cs.extend(big(400));
        cs.extend([5, 9, 14]);
        let cs = encrypt(&cs, 4330);
        let mut private = b"\0\0\0\0dup /Private 8 dict dup begin /lenIV 4 def /Subrs 0 array\n/CharStrings 1 dict dup begin\n/square ".to_vec();
        private.extend(format!("{} RD ", cs.len()).bytes());
        private.extend(&cs);
        private.extend(b" ND\nend end");
        let mut font = b"%!PS-AdobeFont-1.0: Test\n/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n/Encoding 256 array\ndup 65 /square put\nreadonly def\ncurrentfile eexec\n".to_vec();
        font.extend(encrypt(&private, 55665));
        let t = Type1::new(&font, 0).expect("a font");
        assert_eq!(t.encoding.get(&65).map(String::as_str), Some("square"));
        let (p, w) = t.glyph("square").unwrap();
        assert_eq!(w, 500.0);
        assert_eq!(p.segs[0], Seg::Move(100.0, 0.0));
        assert_eq!(p.segs[2], Seg::Line(400.0, 400.0));
    }
}
