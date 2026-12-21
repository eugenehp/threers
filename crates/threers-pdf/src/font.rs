//! Fonts (§9.5–9.10): what a string's codes are, their glyphs' outlines
//! and advances. Embedded programs are read (TrueType and OpenType through
//! threers-font's `Face`, bare CFF, Type 1); one that isn't embedded is
//! drawn with a face of the system's that's like it (Helvetica, Times,
//! Courier). Type 3 fonts' glyphs are content streams, run by the page.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use threers_font::{CffFont, Face, Glyph, Size};

use crate::document::Document;
use crate::encoding::{self, Base};
use crate::object::{Dict, Lexer, Obj, Stream, Tok};
use crate::raster::{Matrix, Path, Seg};
use crate::type1::Type1;

pub enum Program {
    TrueType(Arc<Face>, Size),
    Cff(CffFont),
    Type1(Type1),
    /// Glyph procedures by name, and the resources they're run with.
    Type3 {
        procs: Dict,
        resources: Option<Dict>,
    },
    None,
}

/// How codes come from a string, and what they are, for a Type 0 font.
#[derive(Clone, Debug, Default)]
pub struct CMap {
    /// (bytes, low, high)
    space: Vec<(usize, u32, u32)>,
    /// (bytes, low, high, first CID)
    ranges: Vec<(usize, u32, u32, u32)>,
    /// Whether codes are CIDs as they are (Identity).
    identity: bool,
    pub vertical: bool,
}

impl CMap {
    fn identity(vertical: bool) -> CMap {
        CMap {
            space: vec![(2, 0, 0xFFFF)],
            ranges: Vec::new(),
            identity: true,
            vertical,
        }
    }

    fn parse(b: &[u8]) -> CMap {
        let mut m = CMap::default();
        let mut l = Lexer::new(b, 0);
        let mut ops: Vec<Tok> = Vec::new();
        let code = |s: &[u8]| s.iter().fold(0u32, |a, &c| a << 8 | c as u32);
        loop {
            let t = l.next();
            match t {
                Tok::End => break,
                Tok::Word(b"endcodespacerange") => {
                    for p in ops.chunks(2) {
                        if let [Tok::Str(lo), Tok::Str(hi)] = p {
                            m.space.push((lo.len(), code(lo), code(hi)));
                        }
                    }
                    ops.clear();
                }
                Tok::Word(b"endcidrange") => {
                    for p in ops.chunks(3) {
                        if let [Tok::Str(lo), Tok::Str(hi), Tok::Int(c)] = p {
                            m.ranges.push((lo.len(), code(lo), code(hi), *c as u32));
                        }
                    }
                    ops.clear();
                }
                Tok::Word(b"endcidchar") => {
                    for p in ops.chunks(2) {
                        if let [Tok::Str(c), Tok::Int(cid)] = p {
                            let v = code(c);
                            m.ranges.push((c.len(), v, v, *cid as u32));
                        }
                    }
                    ops.clear();
                }
                Tok::Word(b"usecmap") => {
                    if let Some(Tok::Name(n)) = ops.last()
                        && n.starts_with("Identity")
                    {
                        m.identity = true;
                    }
                    ops.clear();
                }
                Tok::Word(b"begincodespacerange")
                | Tok::Word(b"begincidrange")
                | Tok::Word(b"begincidchar") => ops.clear(),
                Tok::Name(ref n) if n == "WMode" => {
                    if let Tok::Int(1) = l.next() {
                        m.vertical = true;
                    }
                }
                t @ (Tok::Str(_) | Tok::Int(_) | Tok::Name(_)) => ops.push(t),
                _ => {}
            }
        }
        if m.space.is_empty() {
            m.space.push((2, 0, 0xFFFF));
        }
        m
    }

    /// A string's codes, and how many bytes each took.
    fn codes(&self, s: &[u8]) -> Vec<(u32, usize)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < s.len() {
            let mut took = None;
            for n in 1..=4 {
                if i + n > s.len() {
                    break;
                }
                let c = s[i..i + n].iter().fold(0u32, |a, &b| a << 8 | b as u32);
                if self
                    .space
                    .iter()
                    .any(|&(len, lo, hi)| len == n && c >= lo && c <= hi)
                {
                    took = Some((c, n));
                    break;
                }
            }
            let (c, n) = took.unwrap_or_else(|| {
                let n = self
                    .space
                    .iter()
                    .map(|s| s.0)
                    .min()
                    .unwrap_or(1)
                    .min(s.len() - i);
                (s[i..i + n].iter().fold(0u32, |a, &b| a << 8 | b as u32), n)
            });
            out.push((c, n));
            i += n;
        }
        out
    }

    fn cid(&self, code: u32, n: usize) -> u32 {
        for &(len, lo, hi, first) in self.ranges.iter().rev() {
            if len == n && code >= lo && code <= hi {
                return first + (code - lo);
            }
        }
        if self.identity || self.ranges.is_empty() {
            code
        } else {
            0
        }
    }
}

enum Kind {
    /// A glyph for each code (gids, or names for Type 1 and Type 3), and
    /// each code's advance (text space, /1000 already).
    Simple {
        names: Vec<Option<String>>,
        gids: Vec<u16>,
        widths: Vec<f64>,
    },
    /// (`adobe`: its CIDs Adobe's Japanese, Chinese or Korean set's, whose
    /// first 95 are ASCII's.)
    Cid {
        cmap: CMap,
        to_gid: Option<Vec<u16>>,
        widths: HashMap<u32, f64>,
        dw: f64,
        adobe: bool,
    },
}

pub struct Font {
    pub program: Program,
    /// Glyph units to text space.
    pub matrix: Matrix,
    kind: Kind,
    cache: Mutex<HashMap<u32, Option<Arc<Path>>>>,
    /// Codes' characters, as the font's ToUnicode map has them.
    to_unicode: HashMap<u32, String>,
    /// How far glyphs reach up and down (text space, of a size of 1).
    pub ascent: f64,
    pub descent: f64,
    /// Glyphs' characters, from the program's cmap (when first asked).
    rev: OnceLock<HashMap<u16, u32>>,
}

/// A ToUnicode CMap (§9.10.3): codes to the text they stand for.
fn to_unicode(b: &[u8]) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let code = |s: &[u8]| s.iter().fold(0u32, |a, &c| a << 8 | c as u32);
    let text = |s: &[u8]| {
        let units: Vec<u16> = s
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    // the last character of a range's start, stepped
    let stepped = |s: &[u8], k: u32| {
        let mut v = s.to_vec();
        if v.len() >= 2 {
            let n = v.len();
            let last = u16::from_be_bytes([v[n - 2], v[n - 1]]).wrapping_add(k as u16);
            v[n - 2..].copy_from_slice(&last.to_be_bytes());
        } else if let Some(x) = v.last_mut() {
            *x = x.wrapping_add(k as u8);
        }
        text(&v)
    };
    let mut ops: Vec<Obj> = Vec::new();
    let mut p = crate::object::Parser {
        lex: Lexer::new(b, 0),
        refs: false,
    };
    loop {
        let t = p.lex.next();
        match t {
            Tok::End => break,
            Tok::Word(b"endbfchar") => {
                for pair in ops.chunks(2) {
                    if let [Obj::Str(c), Obj::Str(t)] = pair {
                        out.insert(code(c), text(t));
                    }
                }
                ops.clear();
            }
            Tok::Word(b"endbfrange") => {
                for r in ops.chunks(3) {
                    match r {
                        [Obj::Str(lo), Obj::Str(hi), Obj::Str(t)] => {
                            let (lo, hi) = (code(lo), code(hi));
                            for c in lo..=hi.min(lo.saturating_add(65535)) {
                                out.insert(c, stepped(t, c - lo));
                            }
                        }
                        [Obj::Str(lo), Obj::Str(_), Obj::Array(list)] => {
                            let lo = code(lo);
                            for (k, t) in list.iter().enumerate() {
                                if let Obj::Str(t) = t {
                                    out.insert(lo + k as u32, text(t));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                ops.clear();
            }
            Tok::Word(b"beginbfchar") | Tok::Word(b"beginbfrange") => ops.clear(),
            Tok::Word(_) => {}
            t => {
                if let Some(o) = p.object_from(t, 0) {
                    ops.push(o);
                }
            }
        }
    }
    out
}

/// A descriptor's ascent and descent (text space), sensible.
fn extent(doc: &Document, fd: &Dict) -> (f64, f64) {
    let a = doc
        .get(fd, "Ascent")
        .as_f64()
        .map(|v| v / 1000.0)
        .filter(|v| (0.4..1.5).contains(v))
        .unwrap_or(0.8);
    let d = doc
        .get(fd, "Descent")
        .as_f64()
        .map(|v| v / 1000.0)
        .filter(|v| (-0.6..=0.0).contains(v))
        .unwrap_or(-0.2);
    (a, d)
}

/// A face's full name (name 4), in English where it has it.
fn name_table_full(face: &Face) -> String {
    let Some(t) = face.table(b"name") else {
        return String::new();
    };
    let u16at = |i: usize| {
        t.get(i..i + 2)
            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize)
    };
    let (count, strings) = (u16at(2), u16at(4));
    let mut best: (u8, String) = (0, String::new());
    for k in 0..count.min(512) {
        let r = 6 + k * 12;
        let (platform, lang, id, len, off) = (
            u16at(r),
            u16at(r + 4),
            u16at(r + 6),
            u16at(r + 8),
            u16at(r + 10),
        );
        if id != 4 {
            continue;
        }
        let Some(b) = t.get(strings + off..strings + off + len) else {
            continue;
        };
        let rank = match (platform, lang) {
            (3, 0x409) => 3,
            (1, 0) => 2,
            _ => 1,
        };
        if rank <= best.0 {
            continue;
        }
        let s = if platform == 3 || platform == 0 {
            String::from_utf16_lossy(
                &b.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect::<Vec<_>>(),
            )
        } else {
            b.iter().map(|&c| c as char).collect()
        };
        if !s.is_empty() {
            best = (rank, s);
        }
    }
    best.1
}

fn font_files() -> &'static Vec<PathBuf> {
    static FILES: OnceLock<Vec<PathBuf>> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut out = Vec::new();
        let mut dirs: Vec<PathBuf> = [
            "/System/Library/Fonts",
            "/Library/Fonts",
            "/usr/share/fonts",
            "/usr/local/share/fonts",
            "C:\\Windows\\Fonts",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        if let Some(h) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(h).join(".fonts"));
        }
        let mut seen = 0;
        while let Some(d) = dirs.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                seen += 1;
                if seen > 20_000 {
                    break;
                }
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| {
                    matches!(x.to_ascii_lowercase().as_str(), "ttf" | "ttc" | "otf")
                }) {
                    out.push(p);
                }
            }
        }
        out.sort();
        out
    })
}

/// A font's family as its name says (`Arial-BoldMT`: `Arial`).
fn family_of(base: &str) -> String {
    let b = base.split('+').next_back().unwrap_or(base);
    let b = b.split([',', '-']).next().unwrap_or(b);
    let mut b = b.to_owned();
    for tail in ["PSMT", "MT", "PS", "Std", "Pro"] {
        if b.len() > tail.len() + 2 && b.ends_with(tail) {
            b.truncate(b.len() - tail.len());
        }
    }
    b
}

/// A face of the system's like the one named: its own family where the
/// system has it, else one of the class (sans, serif, mono…).
fn system_face(base: &str, class: &'static str, bold: bool, italic: bool) -> Option<Arc<Face>> {
    // by name, bold and italic
    type Faces = Mutex<HashMap<(String, bool, bool), Option<Arc<Face>>>>;
    static FACES: OnceLock<Faces> = OnceLock::new();
    let faces = FACES.get_or_init(|| Mutex::new(HashMap::new()));
    let family = family_of(base);
    let key = (format!("{family}/{class}"), bold, italic);
    if let Some(f) = faces.lock().unwrap().get(&key) {
        return f.clone();
    }
    let generic: &[&str] = match class {
        "serif" => &[
            "Times.ttc",
            "Times New Roman",
            "TimesNewRoman",
            "LiberationSerif",
            "DejaVuSerif",
            "NewYork",
            "Georgia",
        ],
        "mono" => &[
            "Courier.ttc",
            "Courier New",
            "CourierNew",
            "LiberationMono",
            "DejaVuSansMono",
            "Menlo",
        ],
        "symbol" => &["Symbol.ttf"],
        "dingbats" => &["ZapfDingbats"],
        _ => &[
            "Helvetica.ttc",
            "Arial.ttf",
            "Arial Bold",
            "Arial Italic",
            "LiberationSans",
            "DejaVuSans",
            "Roboto",
            "SFNS",
        ],
    };
    let mut wanted: Vec<String> = Vec::new();
    if family.len() >= 3 && !matches!(class, "symbol" | "dingbats") {
        wanted.push(family.clone());
    }
    wanted.extend(generic.iter().map(|s| s.to_string()));
    let style = |name: &str| {
        let n = name.to_ascii_lowercase();
        let b = n.contains("bold") || n.contains("black") || n.contains("heavy");
        let i = n.contains("italic") || n.contains("oblique");
        let odd = n.contains("light")
            || n.contains("narrow")
            || n.contains("condensed")
            || n.contains("rounded")
            || n.contains("hebrew")
            || n.contains("unicode")
            || (n.contains("mono") && class != "mono");
        (b == bold, i == italic, !odd)
    };
    let latin = |f: &Face| {
        matches!(class, "symbol" | "dingbats")
            || (f.glyph_index(0x61) != 0 && f.glyph_index(0x41) != 0)
    };
    let squash = |s: &str| s.replace([' ', '-', '_'], "").to_ascii_lowercase();
    // the best of each family wanted, in order: its style, else any of it
    let mut found: Option<Arc<Face>> = None;
    'families: for w in &wanted {
        let w = squash(w);
        let mut near: Option<Face> = None;
        for p in font_files().iter().filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| squash(n).contains(&w))
        }) {
            let Ok(data) = std::fs::read(p) else { continue };
            let count = if data.starts_with(b"ttcf") && data.len() > 12 {
                u32::from_be_bytes([data[8], data[9], data[10], data[11]]).min(64)
            } else {
                1
            };
            for i in 0..count {
                let Ok(face) = Face::new(data.clone(), i) else {
                    continue;
                };
                if !latin(&face) {
                    continue;
                }
                let full = if count > 1 {
                    name_table_full(&face)
                } else {
                    p.file_stem().unwrap().to_string_lossy().into_owned()
                };
                match style(&full) {
                    (true, true, true) => {
                        found = Some(Arc::new(face));
                        break 'families;
                    }
                    (_, _, true) if near.is_none() => near = Some(face),
                    _ => {}
                }
            }
        }
        if let Some(f) = near {
            found = Some(Arc::new(f));
            break;
        }
    }
    faces.lock().unwrap().insert(key, found.clone());
    found
}

/// A cmap subtable's glyph (platform, encoding): formats 0, 4 and 6.
fn cmap_lookup(face: &Face, platform: u16, enc: u16, c: u32) -> Option<u16> {
    let t = face.table(b"cmap")?;
    let u16at = |i: usize| t.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let n = u16at(2)? as usize;
    for k in 0..n.min(64) {
        let r = 4 + k * 8;
        if u16at(r)? != platform || u16at(r + 2)? != enc {
            continue;
        }
        let off = t
            .get(r + 4..r + 8)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))? as usize;
        let g = match u16at(off)? {
            0 => (c < 256)
                .then(|| t.get(off + 6 + c as usize).map(|&g| g as u16))
                .flatten(),
            6 => {
                let (first, count) = (u16at(off + 6)? as u32, u16at(off + 8)? as u32);
                (c >= first && c < first + count)
                    .then(|| u16at(off + 10 + 2 * (c - first) as usize))
                    .flatten()
            }
            4 => {
                let segs = u16at(off + 6)? as usize / 2;
                let ends = off + 14;
                let starts = ends + segs * 2 + 2;
                let deltas = starts + segs * 2;
                let ranges = deltas + segs * 2;
                let mut out = None;
                for s in 0..segs {
                    let end = u16at(ends + 2 * s)? as u32;
                    if c > end {
                        continue;
                    }
                    let start = u16at(starts + 2 * s)? as u32;
                    if c < start {
                        break;
                    }
                    let delta = u16at(deltas + 2 * s)?;
                    let ro = u16at(ranges + 2 * s)? as usize;
                    out = Some(if ro == 0 {
                        (c as u16).wrapping_add(delta)
                    } else {
                        let g = u16at(ranges + 2 * s + ro + 2 * (c - start) as usize)?;
                        if g == 0 {
                            0
                        } else {
                            g.wrapping_add(delta)
                        }
                    });
                    break;
                }
                out
            }
            _ => None,
        };
        if let Some(g) = g.filter(|&g| g != 0) {
            return Some(g);
        }
    }
    None
}

fn has_cmap(face: &Face, platform: u16, enc: u16) -> bool {
    let Some(t) = face.table(b"cmap") else {
        return false;
    };
    let u16at = |i: usize| {
        t.get(i..i + 2)
            .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
    };
    (0..u16at(2) as usize).any(|k| u16at(4 + k * 8) == platform && u16at(6 + k * 8) == enc)
}

/// Whether a CIDFont's characters are one of Adobe's sets (Japan1, GB1,
/// CNS1, Korea1).
fn self_info(doc: &Document, desc: &Dict) -> bool {
    let Some(info) = doc.get_dict(desc, "CIDSystemInfo") else {
        return false;
    };
    let s = |k: &str| {
        doc.get(&info, k)
            .as_str()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default()
    };
    s("Registry") == "Adobe"
        && matches!(s("Ordering").as_str(), "Japan1" | "GB1" | "CNS1" | "Korea1")
}

/// A TrueType glyph's name, from a format 2 `post` table (those past the
/// Macintosh set's 258).
fn post_name(face: &Face, gid: u16) -> Option<String> {
    let t = face.table(b"post")?;
    let u16at = |i: usize| t.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    if t.get(0..4)? != [0, 2, 0, 0] {
        return None;
    }
    let n = u16at(32)? as usize;
    let index = u16at(34 + 2 * gid as usize)? as usize;
    if gid as usize >= n || index < 258 {
        return None;
    }
    // the names: Pascal strings, in order
    let mut at = 34 + 2 * n;
    for _ in 0..index - 258 {
        at += 1 + *t.get(at)? as usize;
    }
    let len = *t.get(at)? as usize;
    Some(String::from_utf8_lossy(t.get(at + 1..at + 1 + len)?).into_owned())
}

/// A face's glyphs' characters (its Unicode cmap read backwards).
fn reverse_cmap(face: &Face) -> HashMap<u16, u32> {
    let mut m = HashMap::new();
    for u in (0x20u32..0x3000).chain(0xFB00..0xFB07) {
        let g = face.glyph_index(u);
        if g != 0 {
            m.entry(g).or_insert(u);
        }
    }
    m
}

/// The class of face a font's name or flags say it's like.
fn class_of(base: &str, flags: i64) -> (&'static str, bool, bool) {
    let n = base.to_ascii_lowercase();
    let bold = n.contains("bold")
        || n.contains("black")
        || n.contains("heavy")
        || n.contains("semibold")
        || n.contains("demi")
        || flags & (1 << 18) != 0;
    let italic = n.contains("italic") || n.contains("oblique") || flags & (1 << 6) != 0;
    let class = if n.contains("symbol") {
        "symbol"
    } else if n.contains("dingbat") {
        "dingbats"
    } else if n.contains("courier") || n.contains("mono") || n.contains("consol") || flags & 1 != 0
    {
        "mono"
    } else if n.contains("times")
        || n.contains("roman")
        || n.contains("serif") && !n.contains("sans")
        || n.contains("georgia")
        || n.contains("garamond")
        || n.contains("cambria")
        || n.contains("palatino")
        || n.contains("minion")
        || n.contains("book")
        || (flags & 2 != 0 && !n.contains("arial") && !n.contains("helvet") && !n.contains("sans"))
    {
        "serif"
    } else {
        "sans"
    };
    (class, bold, italic)
}

impl Font {
    pub fn load(doc: &Document, d: &Dict) -> Font {
        let subtype = d.name("Subtype").unwrap_or("Type1").to_owned();
        if subtype == "Type0" {
            return Font::load_type0(doc, d);
        }
        let base = doc
            .get(d, "BaseFont")
            .as_name()
            .map(|s| s.split('+').next_back().unwrap_or(s).to_owned())
            .unwrap_or_default();
        let fd = doc.get_dict(d, "FontDescriptor").unwrap_or_default();
        let flags = doc.get(&fd, "Flags").as_i64().unwrap_or(0);
        let symbolic = flags & 4 != 0;
        let (mut program, mut matrix) = if subtype == "Type3" {
            let m = doc.numbers(&doc.get(d, "FontMatrix"));
            let m = if m.len() == 6 {
                [m[0], m[1], m[2], m[3], m[4], m[5]]
            } else {
                [0.001, 0.0, 0.0, 0.001, 0.0, 0.0]
            };
            (
                Program::Type3 {
                    procs: doc.get_dict(d, "CharProcs").unwrap_or_default(),
                    resources: doc.get_dict(d, "Resources"),
                },
                m,
            )
        } else {
            embedded(doc, &fd)
        };
        // (not embedded: the system's like it)
        let mut substitute = false;
        if matches!(program, Program::None) && subtype != "Type3" {
            let (class, bold, italic) = class_of(&base, flags);
            if let Some(face) = system_face(&base, class, bold, italic) {
                let upem = face.units_per_em.max(16) as f64;
                let size = Size::char_size(&face, 0, face.units_per_em as i64 * 64, 72, 72);
                program = Program::TrueType(face, size);
                matrix = [1.0 / upem, 0.0, 0.0, 1.0 / upem, 0.0, 0.0];
                substitute = true;
            }
        }
        // a code's name: the differences, else the encoding named, else the font's own
        let enc = doc.get(d, "Encoding");
        let (base_enc, diffs) = match &enc {
            Obj::Name(n) => (encoding::base(n), Vec::new()),
            Obj::Dict(e) => (
                doc.get(e, "BaseEncoding")
                    .as_name()
                    .and_then(encoding::base),
                match doc.get(e, "Differences") {
                    Obj::Array(a) => a,
                    _ => Vec::new(),
                },
            ),
            _ => (None, Vec::new()),
        };
        let is_symbol_font = matches!(class_of(&base, 0).0, "symbol" | "dingbats");
        let mut names: Vec<Option<String>> = match (base_enc, &program) {
            (Some(b), _) => encoding::names(b),
            (None, Program::Type1(t)) if !t.standard && !t.encoding.is_empty() => (0..256)
                .map(|c| t.encoding.get(&(c as u8)).cloned())
                .collect(),
            (None, Program::Cff(_)) => vec![None; 256],
            (None, Program::TrueType(..)) if symbolic && !substitute => vec![None; 256],
            (None, _) if is_symbol_font => vec![None; 256],
            (None, Program::TrueType(..)) if !symbolic => encoding::names(Base::WinAnsi),
            _ => encoding::names(Base::Standard),
        };
        let mut code = 0usize;
        for o in &diffs {
            match doc.resolve(o) {
                Obj::Int(i) => code = i.max(0) as usize,
                Obj::Name(n) => {
                    if code < 256 {
                        names[code] = Some(n);
                    }
                    code += 1;
                }
                _ => {}
            }
        }
        // each code's glyph
        let gids: Vec<u16> = (0..256u32)
            .map(|c| match &program {
                Program::TrueType(face, _) => {
                    let by_name = names[c as usize]
                        .as_deref()
                        .and_then(encoding::unicode)
                        .map(|u| face.glyph_index(u))
                        .filter(|&g| g != 0);
                    let symbol = || {
                        [c, 0xF000 + c, 0xF100 + c, 0xF200 + c]
                            .iter()
                            .find_map(|&k| cmap_lookup(face, 3, 0, k))
                    };
                    let mac = || cmap_lookup(face, 1, 0, c);
                    let g = if symbolic && !substitute || !has_cmap(face, 3, 1) && !substitute {
                        symbol().or_else(mac).or(by_name)
                    } else {
                        by_name.or_else(symbol).or_else(mac)
                    };
                    g.or_else(|| {
                        (!has_cmap(face, 3, 1)
                            && !has_cmap(face, 3, 0)
                            && !has_cmap(face, 1, 0)
                            && (c as u16) < face.num_glyphs)
                            .then_some(c as u16)
                    })
                    .or_else(|| {
                        (is_symbol_font && substitute)
                            .then(|| face.glyph_index(c))
                            .filter(|&g| g != 0)
                    })
                    .unwrap_or(0)
                }
                Program::Cff(f) => names[c as usize]
                    .as_deref()
                    .and_then(|n| f.glyph_named(n))
                    .filter(|&g| g != 0)
                    .unwrap_or_else(|| f.glyph_of_code(c as u8)),
                _ => 0,
            })
            .collect();
        // advances: as the font dictionary has them, else the program's
        let first = doc.get(d, "FirstChar").as_i64().unwrap_or(0).max(0) as usize;
        let given = doc.numbers(&doc.get(d, "Widths"));
        let missing = doc.get(&fd, "MissingWidth").as_f64();
        let wscale = if subtype == "Type3" { matrix[0] } else { 0.001 };
        let widths: Vec<f64> = (0..256)
            .map(|c| {
                if c >= first && c - first < given.len() {
                    return given[c - first] * wscale;
                }
                if let Some(m) = missing.filter(|_| !given.is_empty()) {
                    return m * wscale;
                }
                match &program {
                    Program::TrueType(face, _) => face.h_metrics(gids[c]).0 as f64 * matrix[0],
                    Program::Type1(t) => names[c]
                        .as_deref()
                        .and_then(|n| t.glyph(n))
                        .map_or(0.0, |g| g.1 * t.matrix[0]),
                    _ => missing.unwrap_or(0.0) * wscale,
                }
            })
            .collect();
        let to_unicode = match doc.get(d, "ToUnicode") {
            Obj::Stream(st) => to_unicode(&doc.stream_bytes(&st)),
            _ => HashMap::new(),
        };
        let (ascent, descent) = extent(doc, &fd);
        Font {
            program,
            matrix,
            kind: Kind::Simple {
                names,
                gids,
                widths,
            },
            cache: Mutex::new(HashMap::new()),
            to_unicode,
            ascent,
            descent,
            rev: OnceLock::new(),
        }
    }

    fn load_type0(doc: &Document, d: &Dict) -> Font {
        let cmap = match doc.get(d, "Encoding") {
            Obj::Name(n) => CMap::identity(n.ends_with("-V")),
            Obj::Stream(s) => CMap::parse(&doc.stream_bytes(&s)),
            _ => CMap::identity(false),
        };
        let desc = match doc.get(d, "DescendantFonts") {
            Obj::Array(a) => a
                .first()
                .map(|o| doc.resolve(o))
                .and_then(|o| o.as_dict().cloned())
                .unwrap_or_default(),
            _ => Dict::default(),
        };
        let fd = doc.get_dict(&desc, "FontDescriptor").unwrap_or_default();
        let (mut program, mut matrix) = embedded(doc, &fd);
        if matches!(program, Program::None) {
            let base = doc.get(d, "BaseFont").as_name().unwrap_or("").to_owned();
            let (class, bold, italic) =
                class_of(&base, doc.get(&fd, "Flags").as_i64().unwrap_or(0));
            if let Some(face) = system_face(&base, class, bold, italic) {
                let upem = face.units_per_em.max(16) as f64;
                let size = Size::char_size(&face, 0, face.units_per_em as i64 * 64, 72, 72);
                program = Program::TrueType(face, size);
                matrix = [1.0 / upem, 0.0, 0.0, 1.0 / upem, 0.0, 0.0];
            }
        }
        let to_gid = match doc.get(&desc, "CIDToGIDMap") {
            Obj::Stream(s) => Some(
                doc.stream_bytes(&s)
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect(),
            ),
            _ => None,
        };
        let dw = doc.get(&desc, "DW").as_f64().unwrap_or(1000.0) * 0.001;
        let mut widths = HashMap::new();
        if let Obj::Array(w) = doc.get(&desc, "W") {
            let w: Vec<Obj> = w.iter().map(|o| doc.resolve(o)).collect();
            let mut i = 0;
            while i < w.len() {
                let Some(c0) = w[i].as_i64() else { break };
                match w.get(i + 1) {
                    Some(Obj::Array(list)) => {
                        for (k, v) in list.iter().enumerate() {
                            if let Some(v) = doc.resolve(v).as_f64() {
                                widths.insert(c0 as u32 + k as u32, v * 0.001);
                            }
                        }
                        i += 2;
                    }
                    Some(o) => {
                        let (Some(c1), Some(v)) = (o.as_i64(), w.get(i + 2).and_then(Obj::as_f64))
                        else {
                            break;
                        };
                        for c in c0..=c1.min(c0 + 65536) {
                            widths.insert(c as u32, v * 0.001);
                        }
                        i += 3;
                    }
                    None => break,
                }
            }
        }
        let to_unicode = match doc.get(d, "ToUnicode") {
            Obj::Stream(st) => to_unicode(&doc.stream_bytes(&st)),
            _ => HashMap::new(),
        };
        let (ascent, descent) = extent(doc, &fd);
        let info = self_info(doc, &desc);
        Font {
            program,
            matrix,
            kind: Kind::Cid {
                cmap,
                to_gid,
                widths,
                dw,
                adobe: info,
            },
            cache: Mutex::new(HashMap::new()),
            to_unicode,
            ascent,
            descent,
            rev: OnceLock::new(),
        }
    }

    pub fn vertical(&self) -> bool {
        matches!(&self.kind, Kind::Cid { cmap, .. } if cmap.vertical)
    }

    /// A string's codes (a Type 0 font's: CIDs), each with whether it's a
    /// one-byte 32, which word spacing widens.
    pub fn codes(&self, s: &[u8]) -> Vec<(u32, bool, u32)> {
        match &self.kind {
            Kind::Simple { .. } => s.iter().map(|&c| (c as u32, c == 32, c as u32)).collect(),
            Kind::Cid { cmap, .. } => cmap
                .codes(s)
                .into_iter()
                .map(|(c, n)| (cmap.cid(c, n), n == 1 && c == 32, c))
                .collect(),
        }
    }

    /// The text a code stands for (`raw`: as the string had it; `code`:
    /// its CID, a Type 0 font's): the ToUnicode map's, else its glyph's name's.
    pub fn unicode(&self, raw: u32, code: u32) -> Option<String> {
        let private =
            |t: &str| !t.is_empty() && t.chars().all(|c| (0xE000..0xF900).contains(&(c as u32)));
        if let Some(t) = self.to_unicode.get(&raw) {
            // (a private character, as some put a ligature: its glyph's name says more)
            if private(t)
                && let Some(n) = self.name_text(raw, code)
            {
                return Some(n);
            }
            return Some(t.clone());
        }
        match &self.kind {
            Kind::Simple { names, .. } => match names.get(raw as usize).cloned().flatten() {
                Some(n) => crate::encoding::text(&n),
                // (a symbolic font's codes, as themselves)
                None => char::from_u32(raw)
                    .filter(|c| !c.is_control())
                    .map(String::from),
            },
            Kind::Cid { adobe, .. } => {
                // a TrueType font's glyph, back to its character by its cmap
                let gid = self.gid(code);
                let by_cmap = match &self.program {
                    Program::TrueType(face, _) if gid != 0 => self
                        .rev
                        .get_or_init(|| reverse_cmap(face))
                        .get(&gid)
                        .and_then(|&u| char::from_u32(u))
                        .map(String::from),
                    _ => None,
                };
                // (Adobe's sets: CIDs 1–95 are ASCII's space to tilde)
                by_cmap.or_else(|| {
                    (*adobe && (1..=95).contains(&code))
                        .then(|| char::from_u32(0x1F + code).map(String::from))
                        .flatten()
                })
            }
        }
    }

    /// The text a code's glyph's name says: the encoding's name, else the
    /// font program's (TrueType's `post`, CFF's charset).
    fn name_text(&self, raw: u32, code: u32) -> Option<String> {
        if let Kind::Simple { names, .. } = &self.kind
            && let Some(t) = names
                .get(raw as usize)
                .cloned()
                .flatten()
                .and_then(|n| crate::encoding::text(&n))
        {
            return Some(t);
        }
        let gid = self.gid(code);
        let name = match &self.program {
            Program::TrueType(face, _) => post_name(face, gid),
            Program::Cff(f) => f.glyph_name(gid),
            _ => None,
        }?;
        crate::encoding::text(&name)
    }

    /// A code's advance, text space.
    pub fn width(&self, code: u32) -> f64 {
        match &self.kind {
            Kind::Simple { widths, .. } => widths.get(code as usize).copied().unwrap_or(0.0),
            Kind::Cid { widths, dw, .. } => widths.get(&code).copied().unwrap_or(*dw),
        }
    }

    /// A Type 3 glyph's procedure.
    pub fn proc(&self, doc: &Document, code: u32) -> Option<Stream> {
        let (Program::Type3 { procs, .. }, Kind::Simple { names, .. }) =
            (&self.program, &self.kind)
        else {
            return None;
        };
        let name = names.get(code as usize)?.as_deref()?;
        match doc.get(procs, name) {
            Obj::Stream(s) => Some(s),
            _ => None,
        }
    }

    /// A code's (a CID's) outline, glyph units.
    pub fn glyph(&self, code: u32) -> Option<Arc<Path>> {
        if let Some(p) = self.cache.lock().unwrap().get(&code) {
            return p.clone();
        }
        let p = self.load_glyph(code).map(Arc::new);
        self.cache.lock().unwrap().insert(code, p.clone());
        p
    }

    fn gid(&self, code: u32) -> u16 {
        match &self.kind {
            Kind::Simple { gids, .. } => gids.get(code as usize).copied().unwrap_or(0),
            Kind::Cid { to_gid, .. } => match (&self.program, to_gid) {
                (Program::Cff(f), _) => f.glyph_of_cid(code as u16),
                (_, Some(m)) => m.get(code as usize).copied().unwrap_or(0),
                _ => code as u16,
            },
        }
    }

    fn load_glyph(&self, code: u32) -> Option<Path> {
        let outline_path = |o: &threers_font::Outline, k: f64| -> Path {
            let mut p = Path::default();
            let Some(segs) = o.decompose() else { return p };
            let pt = |q: (i64, i64)| (q.0 as f64 * k, q.1 as f64 * k);
            let mut at = (0.0, 0.0);
            let mut open = false;
            for s in segs {
                match s {
                    threers_font::glyph::Segment::MoveTo(q) => {
                        if open {
                            p.segs.push(Seg::Close);
                        }
                        at = pt(q);
                        p.segs.push(Seg::Move(at.0, at.1));
                        open = true;
                    }
                    threers_font::glyph::Segment::LineTo(q) => {
                        at = pt(q);
                        p.segs.push(Seg::Line(at.0, at.1));
                    }
                    threers_font::glyph::Segment::ConicTo(c, q) => {
                        let (c, q) = (pt(c), pt(q));
                        p.segs.push(Seg::Cubic(
                            at.0 + 2.0 / 3.0 * (c.0 - at.0),
                            at.1 + 2.0 / 3.0 * (c.1 - at.1),
                            q.0 + 2.0 / 3.0 * (c.0 - q.0),
                            q.1 + 2.0 / 3.0 * (c.1 - q.1),
                            q.0,
                            q.1,
                        ));
                        at = q;
                    }
                    threers_font::glyph::Segment::CubicTo(c1, c2, q) => {
                        let (c1, c2, q) = (pt(c1), pt(c2), pt(q));
                        p.segs.push(Seg::Cubic(c1.0, c1.1, c2.0, c2.1, q.0, q.1));
                        at = q;
                    }
                }
            }
            if open {
                p.segs.push(Seg::Close);
            }
            p
        };
        match &self.program {
            Program::TrueType(face, size) => {
                let gid = self.gid(code);
                if gid == 0 {
                    return None;
                }
                let g = Glyph::load(face, size, gid).ok()?;
                Some(outline_path(&g.outline, 1.0 / 64.0))
            }
            Program::Cff(f) => {
                let gid = self.gid(code);
                if gid == 0 {
                    return None;
                }
                Some(outline_path(&f.outline(gid)?, 1.0 / 65536.0))
            }
            Program::Type1(t) => {
                let Kind::Simple { names, .. } = &self.kind else {
                    return None;
                };
                let name = names.get(code as usize)?.as_deref()?;
                t.glyph(name).map(|g| g.0)
            }
            _ => None,
        }
    }
}

/// The font program a descriptor embeds, and its matrix.
fn embedded(doc: &Document, fd: &Dict) -> (Program, Matrix) {
    let upem_matrix = |f: &Face| {
        let u = f.units_per_em.max(16) as f64;
        [1.0 / u, 0.0, 0.0, 1.0 / u, 0.0, 0.0]
    };
    let tt = |data: Vec<u8>| -> Option<(Program, Matrix)> {
        let face = Face::new(data, 0).ok()?;
        let m = upem_matrix(&face);
        let size = Size::char_size(&face, 0, face.units_per_em as i64 * 64, 72, 72);
        Some((Program::TrueType(Arc::new(face), size), m))
    };
    if let Obj::Stream(s) = doc.get(fd, "FontFile2")
        && let Some(p) = tt(doc.stream_bytes(&s))
    {
        return p;
    }
    if let Obj::Stream(s) = doc.get(fd, "FontFile3") {
        let data = doc.stream_bytes(&s);
        if (data.starts_with(b"OTTO")
            || data.starts_with(&[0, 1, 0, 0])
            || data.starts_with(b"true"))
            && let Some(p) = tt(data.clone())
        {
            return p;
        }
        if let Some(f) = CffFont::new(data) {
            let m = f.matrix;
            return (Program::Cff(f), m);
        }
    }
    if let Obj::Stream(s) = doc.get(fd, "FontFile") {
        let clear = doc.get(&s.dict, "Length1").as_i64().unwrap_or(0).max(0) as usize;
        let data = doc.stream_bytes(&s);
        // (a CFF or TrueType under the Type 1 key, as some writers put them)
        if let Some(t) = Type1::new(&data, clear) {
            let m = t.matrix;
            return (Program::Type1(t), m);
        }
        if let Some(p) = tt(data.clone()) {
            return p;
        }
        if let Some(f) = CffFont::new(data) {
            let m = f.matrix;
            return (Program::Cff(f), m);
        }
    }
    (Program::None, [0.001, 0.0, 0.0, 0.001, 0.0, 0.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cmap_reads_its_ranges_and_codespace() {
        let m = CMap::parse(b"1 begincodespacerange <00> <7f> <8000> <ffff> endcodespacerange 2 begincidrange <41> <5a> 100 <8000> <80ff> 500 endcidrange 1 begincidchar <8123> 7 endcidchar");
        let codes = m.codes(&[0x41, 0x81, 0x23, 0x80, 0x05]);
        assert_eq!(codes, vec![(0x41, 1), (0x8123, 2), (0x8005, 2)]);
        assert_eq!(
            (m.cid(0x41, 1), m.cid(0x8123, 2), m.cid(0x8005, 2)),
            (100, 7, 505)
        );
    }

    #[test]
    fn a_fonts_name_says_what_its_like() {
        assert_eq!(class_of("Times-BoldItalic", 0), ("serif", true, true));
        assert_eq!(class_of("Helvetica", 0), ("sans", false, false));
        assert_eq!(class_of("CourierNewPSMT", 0), ("mono", false, false));
        assert_eq!(class_of("Arial,Bold", 0), ("sans", true, false));
    }
}
