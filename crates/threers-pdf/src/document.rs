//! A PDF file opened: its cross-reference (tables, streams, object streams,
//! incremental updates; rebuilt by scanning where it's broken), objects
//! read when they're asked for, and the page tree flattened (§7.5, §7.7).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::filter;
use crate::object::{find, rfind, Dict, Lexer, Obj, Parser, Ref, Stream, Tok};

#[derive(Clone, Copy, Debug)]
enum Entry {
    At(usize),
    /// In object stream `.0`, its `.1`th.
    In(u32, u32),
}

/// An object stream's objects, by number.
type ObjStm = Arc<Vec<(u32, Obj)>>;

/// A page: its dictionary with what it inherits filled in.
#[derive(Clone, Debug)]
pub struct PageInfo {
    pub dict: Dict,
    pub crop: [f64; 4],
    pub rotate: i64,
    pub resources: Dict,
}

pub struct Document {
    data: Vec<u8>,
    xref: HashMap<u32, Entry>,
    pub trailer: Dict,
    cache: Mutex<HashMap<u32, Obj>>,
    /// Object streams' objects, read once.
    objstm: Mutex<HashMap<u32, ObjStm>>,
    pub pages: Vec<PageInfo>,
    pub(crate) fonts: Mutex<HashMap<Ref, Arc<crate::font::Font>>>,
    /// Images read, for every page and thread.
    pub(crate) images: Mutex<crate::image::Cache>,
    /// Encrypted: how objects are decrypted, and the dictionary's own
    /// number (not decrypted).
    crypt: Option<(crate::crypt::Crypt, u32)>,
}

/// Why a file can't be shown.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    NotPdf,
    /// Encrypted in a way this doesn't read.
    Encrypted,
    /// It needs a password (and this one, if one was given, isn't it).
    Password {
        given: bool,
    },
    NoPages,
    Damaged(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::NotPdf => f.write_str("not a PDF"),
            Error::Encrypted => f.write_str("it's encrypted in a way ter can't read"),
            Error::Password { given: false } => f.write_str("it needs a password"),
            Error::Password { given: true } => f.write_str("that isn't its password"),
            Error::NoPages => f.write_str("it has no pages"),
            Error::Damaged(e) => write!(f, "it's damaged: {e}"),
        }
    }
}

impl std::error::Error for Error {}

fn rect(o: &Obj) -> Option<[f64; 4]> {
    let v = o.numbers();
    if v.len() < 4 {
        return None;
    }
    let r = [
        v[0].min(v[2]),
        v[1].min(v[3]),
        v[0].max(v[2]),
        v[1].max(v[3]),
    ];
    (r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0).then_some(r)
}

impl Document {
    /// The file in `data`, opened with `password` (empty: none).
    /// The file, as it was opened.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    pub fn open(data: Vec<u8>, password: &[u8]) -> Result<Document, Error> {
        let head = &data[..data.len().min(1024)];
        if find(head, b"%PDF").is_none() && find(&data[..data.len().min(1 << 20)], b"obj").is_none()
        {
            return Err(Error::NotPdf);
        }
        let mut doc = Document {
            data,
            xref: HashMap::new(),
            trailer: Dict::default(),
            cache: Mutex::new(HashMap::new()),
            objstm: Mutex::new(HashMap::new()),
            pages: Vec::new(),
            fonts: Mutex::new(HashMap::new()),
            images: Mutex::default(),
            crypt: None,
        };
        let read = doc.read_xref();
        if read.is_err() || !doc.trailer.has("Root") || doc.catalog().is_none() {
            doc.rebuild();
        }
        if doc.trailer.has("Encrypt") {
            let e = doc.resolve(doc.trailer.get("Encrypt").unwrap());
            let own = match doc.trailer.get("Encrypt") {
                Some(Obj::Ref(r)) => r.0,
                _ => u32::MAX,
            };
            let id0 = match doc.get(&doc.trailer, "ID") {
                Obj::Array(a) => a
                    .first()
                    .and_then(Obj::as_str)
                    .map(<[u8]>::to_vec)
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let e = e.as_dict().cloned().unwrap_or_default();
            if !crate::crypt::Crypt::supported(&e) {
                return Err(Error::Encrypted);
            }
            let c = crate::crypt::Crypt::new(&e, &id0, password).ok_or(Error::Password {
                given: !password.is_empty(),
            })?;
            doc.crypt = Some((c, own));
            doc.cache.lock().unwrap().clear();
            doc.objstm.lock().unwrap().clear();
        }
        doc.pages = doc.collect_pages();
        if doc.pages.is_empty() {
            // (a tree that's broken: its pages found by scanning)
            doc.rebuild();
            doc.pages = doc.collect_pages();
        }
        if doc.pages.is_empty() {
            return Err(Error::NoPages);
        }
        Ok(doc)
    }

    fn catalog(&self) -> Option<Dict> {
        self.resolve(self.trailer.get("Root")?).as_dict().cloned()
    }

    /// Where `startxref` says, and every section before it.
    fn read_xref(&mut self) -> Result<(), String> {
        let tail = self.data.len().saturating_sub(2048);
        let at = rfind(&self.data[tail..], b"startxref").ok_or("no startxref")? + tail;
        let mut l = Lexer::new(&self.data, at + 9);
        let Tok::Int(mut off) = l.next() else {
            return Err("no offset".into());
        };
        let mut seen = Vec::new();
        let mut first = true;
        while off >= 0 && !seen.contains(&off) {
            seen.push(off);
            let trailer = self.read_section(off as usize).or_else(|e| {
                // (offsets counted from a header that isn't at 0)
                let shift = find(&self.data[..self.data.len().min(1024)], b"%PDF").unwrap_or(0);
                if shift > 0 {
                    self.read_section(off as usize + shift)
                } else {
                    Err(e)
                }
            })?;
            if let Some(Obj::Int(x)) = trailer.get("XRefStm") {
                let _ = self.read_section(*x as usize);
            }
            if first {
                self.trailer = trailer.clone();
                first = false;
            } else {
                for (k, v) in trailer.0.iter() {
                    if !self.trailer.has(k) {
                        self.trailer.set(k, v.clone());
                    }
                }
            }
            off = match trailer.get("Prev") {
                Some(o) => o.as_i64().unwrap_or(-1),
                None => -1,
            };
        }
        Ok(())
    }

    /// A table (`xref` … `trailer`) or an xref stream at `at`: its trailer.
    fn read_section(&mut self, at: usize) -> Result<Dict, String> {
        let data = std::mem::take(&mut self.data);
        let r = self.read_section_in(&data, at);
        self.data = data;
        r
    }

    fn read_section_in(&mut self, data: &[u8], at: usize) -> Result<Dict, String> {
        let mut l = Lexer::new(data, at);
        match l.next() {
            Tok::Word(b"xref") => {
                loop {
                    let save = l.pos;
                    let (Tok::Int(start), Tok::Int(count)) = (l.next(), l.next()) else {
                        l.pos = save;
                        break;
                    };
                    for i in 0..count.max(0) as u32 {
                        let (o, _g, kind) = (l.next(), l.next(), l.next());
                        let num = start as u32 + i;
                        if let (Tok::Int(o), Tok::Word(b"n")) = (&o, &kind) {
                            self.xref.entry(num).or_insert(Entry::At(*o as usize));
                        } else if !matches!(kind, Tok::Word(b"f")) {
                            return Err("a bad xref entry".into());
                        }
                    }
                }
                if l.next() != Tok::Word(b"trailer") {
                    return Err("no trailer".into());
                }
                let mut p = Parser { lex: l, refs: true };
                match p.object() {
                    Some(Obj::Dict(d)) => Ok(d),
                    _ => Err("a bad trailer".into()),
                }
            }
            Tok::Int(_) => {
                let (Tok::Int(_), Tok::Word(b"obj")) = (l.next(), l.next()) else {
                    return Err("not an object".into());
                };
                let mut p = Parser { lex: l, refs: true };
                let Some(Obj::Dict(d)) = p.object() else {
                    return Err("not a dictionary".into());
                };
                let len = d.get("Length").and_then(Obj::as_i64).map(|n| n as usize);
                let raw = p.stream_after(len).ok_or("no stream")?;
                if d.name("Type") != Some("XRef") {
                    return Err("not an xref stream".into());
                }
                let bytes = filter::decode(&d, &raw, &|o| o.clone())?.data;
                let w: Vec<usize> = d
                    .get("W")
                    .map(|o| o.numbers().into_iter().map(|n| n as usize).collect())
                    .unwrap_or_default();
                if w.len() < 3 || w.iter().sum::<usize>() == 0 {
                    return Err("a bad W".into());
                }
                let size = d.get("Size").and_then(Obj::as_i64).unwrap_or(0);
                let index = d
                    .get("Index")
                    .map(|o| o.numbers())
                    .unwrap_or_else(|| vec![0.0, size as f64]);
                let field = |b: &[u8]| b.iter().fold(0usize, |a, &c| a << 8 | c as usize);
                let stride: usize = w.iter().sum();
                let mut rows = bytes.chunks_exact(stride);
                for pair in index.chunks(2) {
                    let (start, count) =
                        (pair[0] as u32, pair.get(1).copied().unwrap_or(0.0) as u32);
                    for i in 0..count {
                        let Some(row) = rows.next() else { break };
                        let kind = if w[0] == 0 { 1 } else { field(&row[..w[0]]) };
                        let a = field(&row[w[0]..w[0] + w[1]]);
                        let b = field(&row[w[0] + w[1]..]);
                        let e = match kind {
                            1 => Entry::At(a),
                            2 => Entry::In(a as u32, b as u32),
                            _ => continue,
                        };
                        self.xref.entry(start + i).or_insert(e);
                    }
                }
                Ok(d)
            }
            _ => Err("no xref there".into()),
        }
    }

    /// Every `n g obj` in the file, the last of each number kept; the
    /// trailer from the last `trailer` (or xref stream) with a root, else
    /// the catalog found.
    fn rebuild(&mut self) {
        let data = std::mem::take(&mut self.data);
        let mut xref = HashMap::new();
        let mut i = 0;
        while let Some(k) = find(&data[i..], b"obj") {
            let at = i + k;
            i = at + 3;
            // back over `n g `
            let mut s = at;
            let mut parts = 0;
            while parts < 2 && s > 0 {
                while s > 0 && crate::object::is_white(data[s - 1]) {
                    s -= 1;
                }
                let e = s;
                while s > 0 && data[s - 1].is_ascii_digit() {
                    s -= 1;
                }
                if s == e {
                    break;
                }
                parts += 1;
            }
            if parts < 2 {
                continue;
            }
            let mut l = Lexer::new(&data, s);
            if let Tok::Int(n) = l.next() {
                xref.insert(n as u32, Entry::At(s));
            }
        }
        self.xref = xref;
        self.cache.lock().unwrap().clear();
        let mut trailer = Dict::default();
        let mut from = 0;
        while let Some(k) = find(&data[from..], b"trailer") {
            let at = from + k + 7;
            from = at;
            if let Some(Obj::Dict(d)) = Parser::new(&data, at, true).object()
                && d.has("Root")
            {
                trailer = d;
            }
        }
        self.data = data;
        // xref streams' dictionaries, and object streams' objects
        let nums: Vec<u32> = self.xref.keys().copied().collect();
        for n in nums {
            if let Obj::Stream(s) = self.object(n) {
                match s.dict.name("Type") {
                    Some("XRef") if !trailer.has("Root") && s.dict.has("Root") => {
                        trailer = s.dict.clone()
                    }
                    Some("ObjStm") => {
                        if let Some(objs) = self.objstm_objects(n) {
                            for (k, (num, _)) in objs.iter().enumerate() {
                                self.xref.entry(*num).or_insert(Entry::In(n, k as u32));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if !trailer.has("Root") {
            let mut keys: Vec<u32> = self.xref.keys().copied().collect();
            keys.sort();
            if let Some(&n) = keys.iter().find(|&&n| {
                self.object(n)
                    .as_dict()
                    .is_some_and(|d| d.name("Type") == Some("Catalog"))
            }) {
                trailer.set("Root", Obj::Ref(Ref(n, 0)));
            }
        }
        for (k, v) in self.trailer.0.clone() {
            if !trailer.has(&k) && k != "Prev" {
                trailer.set(&k, v);
            }
        }
        self.trailer = trailer;
    }

    fn objstm_objects(&self, n: u32) -> Option<Arc<Vec<(u32, Obj)>>> {
        if let Some(v) = self.objstm.lock().unwrap().get(&n) {
            return Some(v.clone());
        }
        let Obj::Stream(s) = self.object(n) else {
            return None;
        };
        let data = self.decode(&s).ok()?.data;
        let count = s.dict.get("N").and_then(Obj::as_i64).unwrap_or(0).max(0) as usize;
        let first = s
            .dict
            .get("First")
            .and_then(Obj::as_i64)
            .unwrap_or(0)
            .max(0) as usize;
        let mut l = Lexer::new(&data, 0);
        let mut heads = Vec::new();
        for _ in 0..count {
            let (Tok::Int(num), Tok::Int(off)) = (l.next(), l.next()) else {
                break;
            };
            heads.push((num as u32, off as usize));
        }
        let objs: Vec<(u32, Obj)> = heads
            .iter()
            .map(|&(num, off)| {
                (
                    num,
                    Parser::new(&data, first + off, true)
                        .object()
                        .unwrap_or(Obj::Null),
                )
            })
            .collect();
        let objs = Arc::new(objs);
        self.objstm.lock().unwrap().insert(n, objs.clone());
        Some(objs)
    }

    /// Object `n` (Null where there's none).
    pub fn object(&self, n: u32) -> Obj {
        if let Some(o) = self.cache.lock().unwrap().get(&n) {
            return o.clone();
        }
        let o = match self.xref.get(&n) {
            Some(&Entry::At(at)) => self.read_at(at, n).unwrap_or(Obj::Null),
            Some(&Entry::In(s, k)) if s != n => self
                .objstm_objects(s)
                .and_then(|v| {
                    v.get(k as usize)
                        .filter(|(num, _)| *num == n)
                        .or_else(|| v.iter().find(|(num, _)| *num == n))
                        .map(|x| x.1.clone())
                })
                .unwrap_or(Obj::Null),
            _ => Obj::Null,
        };
        self.cache.lock().unwrap().insert(n, o.clone());
        o
    }

    fn read_at(&self, at: usize, n: u32) -> Option<Obj> {
        let mut l = Lexer::new(&self.data, at);
        let (Tok::Int(num), Tok::Int(generation), Tok::Word(b"obj")) =
            (l.next(), l.next(), l.next())
        else {
            return None;
        };
        if num as u32 != n {
            return None;
        }
        let mut p = Parser { lex: l, refs: true };
        let mut o = p.object()?;
        let crypt = self.crypt.as_ref().filter(|c| c.1 != n).map(|c| &c.0);
        if let Some(c) = crypt {
            c.strings(n, generation as u16, &mut o);
        }
        if let Obj::Dict(d) = &o {
            let len = match d.get("Length") {
                Some(Obj::Int(i)) => Some(*i as usize),
                // (its length elsewhere: not this one, which would loop)
                Some(Obj::Ref(r)) if r.0 != n => self.object(r.0).as_i64().map(|i| i as usize),
                _ => None,
            };
            if let Some(data) = p.stream_after(len) {
                let data = match crypt {
                    Some(c) if d.name("Type") != Some("XRef") => {
                        c.stream(n, generation as u16, &data)
                    }
                    _ => data,
                };
                return Some(Obj::Stream(Stream {
                    dict: d.clone(),
                    data: Arc::new(data),
                }));
            }
        }
        Some(o)
    }

    /// `o`, or what it refers to (refs to refs too).
    pub fn resolve(&self, o: &Obj) -> Obj {
        let mut o = o.clone();
        for _ in 0..16 {
            match o {
                Obj::Ref(r) => o = self.object(r.0),
                _ => return o,
            }
        }
        Obj::Null
    }

    /// A dictionary's value, resolved.
    pub fn get(&self, d: &Dict, key: &str) -> Obj {
        d.get(key).map_or(Obj::Null, |o| self.resolve(o))
    }

    pub fn get_dict(&self, d: &Dict, key: &str) -> Option<Dict> {
        match self.get(d, key) {
            Obj::Dict(d) => Some(d),
            Obj::Stream(s) => Some(s.dict),
            _ => None,
        }
    }

    /// An array's numbers, each resolved.
    pub fn numbers(&self, o: &Obj) -> Vec<f64> {
        match self.resolve(o) {
            Obj::Array(a) => a.iter().filter_map(|x| self.resolve(x).as_f64()).collect(),
            _ => Vec::new(),
        }
    }

    /// A stream's filters undone.
    pub fn decode(&self, s: &Stream) -> Result<filter::Decoded, String> {
        filter::decode(&s.dict, &s.data, &|o| self.resolve(o))
    }

    /// A stream's bytes, every filter undone (an image codec's left as is).
    pub fn stream_bytes(&self, s: &Stream) -> Vec<u8> {
        self.decode(s).map(|d| d.data).unwrap_or_default()
    }

    fn collect_pages(&self) -> Vec<PageInfo> {
        let mut out = Vec::new();
        let Some(cat) = self.catalog() else {
            return self.scan_pages();
        };
        let Some(root) = cat.get("Pages").cloned() else {
            return self.scan_pages();
        };
        let inherit = (None, None, None, None);
        let mut seen = Vec::new();
        self.walk(&root, inherit, &mut out, &mut seen, 0);
        if out.is_empty() {
            return self.scan_pages();
        }
        out
    }

    /// (Media box, crop box, rotation, resources) as inherited.
    #[allow(clippy::type_complexity)]
    fn walk(
        &self,
        node: &Obj,
        inh: (
            Option<[f64; 4]>,
            Option<[f64; 4]>,
            Option<i64>,
            Option<Dict>,
        ),
        out: &mut Vec<PageInfo>,
        seen: &mut Vec<u32>,
        depth: u32,
    ) {
        if depth > 64 {
            return;
        }
        if let Obj::Ref(r) = node {
            if seen.contains(&r.0) {
                return;
            }
            seen.push(r.0);
        }
        let Some(d) = self.resolve(node).as_dict().cloned() else {
            return;
        };
        let media = self.get(&d, "MediaBox");
        let media = rect(&Obj::Array(
            self.numbers(&media).into_iter().map(Obj::Real).collect(),
        ))
        .or(inh.0);
        let crop = rect(&Obj::Array(
            self.numbers(&self.get(&d, "CropBox"))
                .into_iter()
                .map(Obj::Real)
                .collect(),
        ))
        .or(inh.1);
        let rotate = self.get(&d, "Rotate").as_i64().or(inh.2);
        let resources = self.get_dict(&d, "Resources").or(inh.3.clone());
        let kids = self.get(&d, "Kids");
        let is_page =
            d.name("Type") == Some("Page") || (d.name("Type").is_none() && !d.has("Kids"));
        if is_page {
            let media = media.unwrap_or([0.0, 0.0, 612.0, 792.0]);
            // the crop box, within the media box
            let crop = crop
                .map(|c| {
                    [
                        c[0].max(media[0]),
                        c[1].max(media[1]),
                        c[2].min(media[2]),
                        c[3].min(media[3]),
                    ]
                })
                .filter(|c| c[2] > c[0] && c[3] > c[1])
                .unwrap_or(media);
            out.push(PageInfo {
                dict: d,
                crop,
                rotate: rotate.unwrap_or(0).rem_euclid(360) / 90 * 90,
                resources: resources.unwrap_or_default(),
            });
            return;
        }
        if let Obj::Array(kids) = kids {
            for k in &kids {
                self.walk(
                    k,
                    (media, crop, rotate, resources.clone()),
                    out,
                    seen,
                    depth + 1,
                );
            }
        }
    }

    /// Pages where the tree's lost: every `/Type /Page` object, in order.
    fn scan_pages(&self) -> Vec<PageInfo> {
        let mut nums: Vec<u32> = self.xref.keys().copied().collect();
        nums.sort();
        let mut out = Vec::new();
        for n in nums {
            if let Obj::Dict(d) = self.object(n)
                && d.name("Type") == Some("Page")
            {
                let mut seen = Vec::new();
                self.walk(
                    &Obj::Ref(Ref(n, 0)),
                    (None, None, None, None),
                    &mut out,
                    &mut seen,
                    0,
                );
            }
        }
        out
    }
}
