//! Colour spaces turned to RGB (§8.6), and the functions tint transforms
//! and shadings take colours from (§7.10).

use std::sync::Arc;

use crate::document::Document;
use crate::object::{Lexer, Obj, Tok};

#[derive(Clone, Debug)]
pub enum Space {
    Gray,
    Rgb,
    Cmyk,
    Lab {
        white: [f64; 3],
        range: [f64; 4],
    },
    Indexed {
        base: Arc<Space>,
        hival: usize,
        lookup: Arc<Vec<u8>>,
    },
    /// Separation (one name) or DeviceN: its components, the space they're
    /// turned into, and how.
    Tint {
        n: usize,
        alt: Arc<Space>,
        f: Arc<Function>,
        none: bool,
    },
    /// Patterns; an uncoloured one's colours in the base space.
    Pattern(Option<Arc<Space>>),
}

impl Space {
    pub fn n(&self) -> usize {
        match self {
            Space::Gray | Space::Indexed { .. } => 1,
            Space::Rgb | Space::Lab { .. } => 3,
            Space::Cmyk => 4,
            Space::Tint { n, .. } => *n,
            Space::Pattern(b) => b.as_ref().map_or(0, |b| b.n()),
        }
    }

    /// The colour a space starts at (`cs`, §8.6.8).
    pub fn initial(&self) -> Vec<f64> {
        match self {
            Space::Cmyk => vec![0.0, 0.0, 0.0, 1.0],
            Space::Lab { range, .. } => vec![
                0.0,
                range[0].max(0.0).min(range[1]),
                range[2].max(0.0).min(range[3]),
            ],
            Space::Tint { n, .. } => vec![1.0; *n],
            s => vec![0.0; s.n()],
        }
    }

    /// An image's components' default decode ranges (`bpc` bits).
    pub fn decode_default(&self, bpc: u32) -> Vec<(f64, f64)> {
        match self {
            Space::Indexed { .. } => vec![(0.0, ((1u32 << bpc) - 1) as f64)],
            Space::Lab { range, .. } => {
                vec![(0.0, 100.0), (range[0], range[1]), (range[2], range[3])]
            }
            s => vec![(0.0, 1.0); s.n()],
        }
    }

    pub fn rgb(&self, c: &[f64]) -> [u8; 3] {
        let f = |v: f64| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let at = |i: usize| c.get(i).copied().unwrap_or(0.0);
        match self {
            Space::Gray => [f(at(0)); 3],
            Space::Rgb => [f(at(0)), f(at(1)), f(at(2))],
            Space::Cmyk => {
                let (cc, m, y, k) = (at(0), at(1), at(2), at(3));
                [
                    f((1.0 - cc) * (1.0 - k)),
                    f((1.0 - m) * (1.0 - k)),
                    f((1.0 - y) * (1.0 - k)),
                ]
            }
            Space::Lab { white, .. } => lab(at(0), at(1), at(2), white),
            Space::Indexed {
                base,
                hival,
                lookup,
            } => {
                let i = (at(0).round().max(0.0) as usize).min(*hival);
                let n = base.n();
                let comps: Vec<f64> = (0..n)
                    .map(|k| lookup.get(i * n + k).copied().unwrap_or(0) as f64 / 255.0)
                    .collect();
                // (a Lab base's components span its ranges)
                let comps = match &**base {
                    Space::Lab { range, .. } => vec![
                        comps[0] * 100.0,
                        range[0] + comps[1] * (range[1] - range[0]),
                        range[2] + comps[2] * (range[3] - range[2]),
                    ],
                    _ => comps,
                };
                base.rgb(&comps)
            }
            Space::Tint {
                alt, f: func, none, ..
            } => {
                if *none {
                    return [255; 3];
                }
                alt.rgb(&func.eval(c))
            }
            Space::Pattern(b) => b.as_ref().map_or([0; 3], |b| b.rgb(c)),
        }
    }
}

fn lab(l: f64, a: f64, b: f64, w: &[f64; 3]) -> [u8; 3] {
    let g = |x: f64| {
        if x >= 6.0 / 29.0 {
            x * x * x
        } else {
            108.0 / 841.0 * (x - 4.0 / 29.0)
        }
    };
    let m = (l + 16.0) / 116.0;
    let (x, y, z) = (
        w[0] * g(m + a / 500.0),
        w[1] * g(m),
        w[2] * g(m - b / 200.0),
    );
    // (D50 white to sRGB, Bradford-adapted)
    let r = 3.1339 * x - 1.6170 * y - 0.4906 * z;
    let gg = -0.9785 * x + 1.9160 * y + 0.0333 * z;
    let bb = 0.0720 * x - 0.2290 * y + 1.4057 * z;
    let s = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0 + 0.5) as u8
    };
    [s(r), s(gg), s(bb)]
}

/// A colour space from its object (a name, or an array), resources' named
/// ones looked up by `named`.
pub fn space(doc: &Document, o: &Obj, named: &dyn Fn(&str) -> Option<Obj>, depth: u32) -> Space {
    if depth > 8 {
        return Space::Gray;
    }
    let o = doc.resolve(o);
    match &o {
        Obj::Name(n) => match n.as_str() {
            "DeviceGray" | "G" | "CalGray" => Space::Gray,
            "DeviceRGB" | "RGB" | "CalRGB" => Space::Rgb,
            "DeviceCMYK" | "CMYK" => Space::Cmyk,
            "Pattern" => Space::Pattern(None),
            "Indexed" | "I" => Space::Gray,
            other => match named(other) {
                Some(o) => space(doc, &o, named, depth + 1),
                None => Space::Gray,
            },
        },
        Obj::Array(a) => {
            let kind = a
                .first()
                .map(|k| doc.resolve(k))
                .and_then(|k| k.as_name().map(str::to_owned))
                .unwrap_or_default();
            let arg = |i: usize| a.get(i).map(|x| doc.resolve(x)).unwrap_or(Obj::Null);
            match kind.as_str() {
                "DeviceGray" | "CalGray" | "G" => Space::Gray,
                "DeviceRGB" | "CalRGB" | "RGB" => Space::Rgb,
                "DeviceCMYK" | "CMYK" => Space::Cmyk,
                "Lab" => {
                    let d = arg(1);
                    let d = d.as_dict().cloned().unwrap_or_default();
                    let w = doc.numbers(&doc.get(&d, "WhitePoint"));
                    let r = doc.numbers(&doc.get(&d, "Range"));
                    Space::Lab {
                        white: if w.len() >= 3 {
                            [w[0], w[1], w[2]]
                        } else {
                            [0.9505, 1.0, 1.089]
                        },
                        range: if r.len() >= 4 {
                            [r[0], r[1], r[2], r[3]]
                        } else {
                            [-100.0, 100.0, -100.0, 100.0]
                        },
                    }
                }
                "ICCBased" => {
                    let s = arg(1);
                    let d = s.as_dict().cloned().unwrap_or_default();
                    if let Some(alt) = d.get("Alternate") {
                        let alt = space(doc, alt, named, depth + 1);
                        if !matches!(alt, Space::Pattern(_)) {
                            return alt;
                        }
                    }
                    match doc.get(&d, "N").as_i64() {
                        Some(1) => Space::Gray,
                        Some(4) => Space::Cmyk,
                        _ => Space::Rgb,
                    }
                }
                "Indexed" | "I" => {
                    let base = space(doc, &arg(1), named, depth + 1);
                    let hival = arg(2).as_i64().unwrap_or(0).clamp(0, 255) as usize;
                    let lookup = match arg(3) {
                        Obj::Str(s) => s,
                        Obj::Stream(s) => doc.stream_bytes(&s),
                        _ => Vec::new(),
                    };
                    Space::Indexed {
                        base: Arc::new(base),
                        hival,
                        lookup: Arc::new(lookup),
                    }
                }
                "Separation" | "DeviceN" => {
                    let names = arg(1);
                    let n = match &names {
                        Obj::Array(v) => v.len().max(1),
                        _ => 1,
                    };
                    let none = match &names {
                        Obj::Name(x) => x == "None",
                        Obj::Array(v) => {
                            !v.is_empty()
                                && v.iter().all(|x| doc.resolve(x).as_name() == Some("None"))
                        }
                        _ => false,
                    };
                    let alt = space(doc, &arg(2), named, depth + 1);
                    let f = function(doc, &arg(3)).unwrap_or(Function::Exp {
                        c0: vec![0.0; alt.n()],
                        c1: vec![1.0; alt.n()],
                        n: 1.0,
                        domain: [0.0, 1.0],
                    });
                    Space::Tint {
                        n,
                        alt: Arc::new(alt),
                        f: Arc::new(f),
                        none,
                    }
                }
                "Pattern" => {
                    Space::Pattern(a.get(1).map(|b| Arc::new(space(doc, b, named, depth + 1))))
                }
                _ => Space::Gray,
            }
        }
        _ => Space::Gray,
    }
}

#[derive(Clone, Debug)]
pub enum Function {
    Sampled {
        size: Vec<usize>,
        domain: Vec<f64>,
        range: Vec<f64>,
        encode: Vec<f64>,
        decode: Vec<f64>,
        samples: Vec<f64>,
        outs: usize,
    },
    Exp {
        c0: Vec<f64>,
        c1: Vec<f64>,
        n: f64,
        domain: [f64; 2],
    },
    Stitch {
        fns: Vec<Function>,
        bounds: Vec<f64>,
        encode: Vec<f64>,
        domain: [f64; 2],
    },
    Calc {
        ops: Vec<Ps>,
        range: Vec<f64>,
        domain: Vec<f64>,
    },
    /// One function an output.
    Each(Vec<Function>),
}

pub fn function(doc: &Document, o: &Obj) -> Option<Function> {
    let o = doc.resolve(o);
    if let Obj::Array(a) = &o {
        let fs: Vec<Function> = a.iter().filter_map(|f| function(doc, f)).collect();
        return (!fs.is_empty()).then_some(Function::Each(fs));
    }
    let d = o.as_dict()?.clone();
    let nums = |k: &str| doc.numbers(&doc.get(&d, k));
    let domain = nums("Domain");
    match doc.get(&d, "FunctionType").as_i64()? {
        0 => {
            let Obj::Stream(s) = &o else { return None };
            let size: Vec<usize> = nums("Size")
                .into_iter()
                .map(|v| v.max(1.0) as usize)
                .collect();
            let range = nums("Range");
            let outs = range.len() / 2;
            let bps = doc
                .get(&d, "BitsPerSample")
                .as_i64()
                .unwrap_or(8)
                .clamp(1, 32) as u32;
            let data = doc.stream_bytes(s);
            let total: usize = size.iter().product::<usize>().min(1 << 22) * outs;
            let mut samples = Vec::with_capacity(total);
            let (mut bit, max) = (0usize, ((1u64 << bps) - 1) as f64);
            for _ in 0..total {
                let mut v = 0u64;
                for _ in 0..bps {
                    let byte = data.get(bit / 8).copied().unwrap_or(0);
                    v = v << 1 | ((byte >> (7 - bit % 8)) & 1) as u64;
                    bit += 1;
                }
                samples.push(v as f64 / max);
            }
            let mut encode = nums("Encode");
            if encode.len() < size.len() * 2 {
                encode = size.iter().flat_map(|&s| [0.0, (s - 1) as f64]).collect();
            }
            let mut decode = nums("Decode");
            if decode.len() < outs * 2 {
                decode = range.clone();
            }
            Some(Function::Sampled {
                size,
                domain,
                range,
                encode,
                decode,
                samples,
                outs,
            })
        }
        2 => {
            let c0 = Some(nums("C0"))
                .filter(|v| !v.is_empty())
                .unwrap_or(vec![0.0]);
            let c1 = Some(nums("C1"))
                .filter(|v| !v.is_empty())
                .unwrap_or(vec![1.0]);
            let n = doc.get(&d, "N").as_f64().unwrap_or(1.0);
            Some(Function::Exp {
                c0,
                c1,
                n,
                domain: [
                    domain.first().copied().unwrap_or(0.0),
                    domain.get(1).copied().unwrap_or(1.0),
                ],
            })
        }
        3 => {
            let fns: Vec<Function> = match doc.get(&d, "Functions") {
                Obj::Array(a) => a.iter().filter_map(|f| function(doc, f)).collect(),
                _ => return None,
            };
            Some(Function::Stitch {
                fns,
                bounds: nums("Bounds"),
                encode: nums("Encode"),
                domain: [
                    domain.first().copied().unwrap_or(0.0),
                    domain.get(1).copied().unwrap_or(1.0),
                ],
            })
        }
        4 => {
            let Obj::Stream(s) = &o else { return None };
            let code = doc.stream_bytes(s);
            let mut l = Lexer::new(&code, 0);
            // (the outer braces)
            while !matches!(l.next(), Tok::Word(b"{") | Tok::End) {}
            let ops = ps_block(&mut l, 0);
            Some(Function::Calc {
                ops,
                range: nums("Range"),
                domain,
            })
        }
        _ => None,
    }
}

fn lerp(x: f64, a: f64, b: f64, c: f64, d: f64) -> f64 {
    if (b - a).abs() < 1e-12 {
        c
    } else {
        c + (x - a) * (d - c) / (b - a)
    }
}

impl Function {
    pub fn eval(&self, input: &[f64]) -> Vec<f64> {
        match self {
            Function::Exp { c0, c1, n, domain } => {
                let x = input
                    .first()
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(domain[0], domain[1]);
                let xn = if *n == 1.0 { x } else { x.max(0.0).powf(*n) };
                (0..c0.len().max(c1.len()))
                    .map(|i| {
                        let (a, b) = (
                            c0.get(i).copied().unwrap_or(0.0),
                            c1.get(i).copied().unwrap_or(1.0),
                        );
                        a + xn * (b - a)
                    })
                    .collect()
            }
            Function::Stitch {
                fns,
                bounds,
                encode,
                domain,
            } => {
                let x = input
                    .first()
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(domain[0], domain[1]);
                let k = bounds
                    .iter()
                    .take_while(|&&b| x >= b)
                    .count()
                    .min(fns.len().saturating_sub(1));
                let lo = if k == 0 { domain[0] } else { bounds[k - 1] };
                let hi = if k < bounds.len() {
                    bounds[k]
                } else {
                    domain[1]
                };
                let (e0, e1) = (
                    encode.get(2 * k).copied().unwrap_or(0.0),
                    encode.get(2 * k + 1).copied().unwrap_or(1.0),
                );
                fns.get(k)
                    .map(|f| f.eval(&[lerp(x, lo, hi, e0, e1)]))
                    .unwrap_or_default()
            }
            Function::Sampled {
                size,
                domain,
                range,
                encode,
                decode,
                samples,
                outs,
            } => {
                let m = size.len();
                // each input's place in the samples
                let mut idx = Vec::with_capacity(m);
                for i in 0..m {
                    let x = input.get(i).copied().unwrap_or(0.0);
                    let (d0, d1) = (
                        domain.get(2 * i).copied().unwrap_or(0.0),
                        domain.get(2 * i + 1).copied().unwrap_or(1.0),
                    );
                    let e = lerp(
                        x.clamp(d0.min(d1), d0.max(d1)),
                        d0,
                        d1,
                        encode[2 * i],
                        encode[2 * i + 1],
                    );
                    idx.push(e.clamp(0.0, (size[i] - 1) as f64));
                }
                let at = |pos: &[usize], o: usize| {
                    let mut off = 0;
                    let mut stride = 1;
                    for i in 0..m {
                        off += pos[i] * stride;
                        stride *= size[i];
                    }
                    samples.get(off * outs + o).copied().unwrap_or(0.0)
                };
                (0..*outs)
                    .map(|o| {
                        let v = if m == 1 {
                            let (i0, t) = (idx[0].floor() as usize, idx[0].fract());
                            let i1 = (i0 + 1).min(size[0] - 1);
                            at(&[i0], o) * (1.0 - t) + at(&[i1], o) * t
                        } else {
                            let pos: Vec<usize> = idx.iter().map(|v| v.round() as usize).collect();
                            at(&pos, o)
                        };
                        let r = lerp(v, 0.0, 1.0, decode[2 * o], decode[2 * o + 1]);
                        r.clamp(
                            range[2 * o].min(range[2 * o + 1]),
                            range[2 * o].max(range[2 * o + 1]),
                        )
                    })
                    .collect()
            }
            Function::Calc { ops, range, domain } => {
                let mut st: Vec<f64> = input
                    .iter()
                    .enumerate()
                    .map(|(i, &x)| match (domain.get(2 * i), domain.get(2 * i + 1)) {
                        (Some(&a), Some(&b)) => x.clamp(a.min(b), a.max(b)),
                        _ => x,
                    })
                    .collect();
                run_ps(ops, &mut st, 0);
                let n = range.len() / 2;
                let start = st.len().saturating_sub(n);
                st[start..]
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| v.clamp(range[2 * i], range[2 * i + 1]))
                    .collect()
            }
            Function::Each(fs) => fs
                .iter()
                .flat_map(|f| f.eval(input).into_iter().take(1))
                .collect(),
        }
    }
}

/// A PostScript calculator's operator (Type 4 functions).
#[derive(Clone, Debug)]
pub enum Ps {
    Num(f64),
    Op(String),
    If(Vec<Ps>),
    IfElse(Vec<Ps>, Vec<Ps>),
}

fn ps_block(l: &mut Lexer, depth: u32) -> Vec<Ps> {
    let mut out = Vec::new();
    let mut pending: Vec<Vec<Ps>> = Vec::new();
    loop {
        match l.next() {
            Tok::End => break,
            Tok::Int(i) => out.push(Ps::Num(i as f64)),
            Tok::Real(r) => out.push(Ps::Num(r)),
            Tok::Word(b"{") if depth < 32 => pending.push(ps_block(l, depth + 1)),
            Tok::Word(b"}") => break,
            Tok::Word(b"if") => {
                if let Some(b) = pending.pop() {
                    out.push(Ps::If(b));
                }
            }
            Tok::Word(b"ifelse") => {
                let f = pending.pop().unwrap_or_default();
                let t = pending.pop().unwrap_or_default();
                out.push(Ps::IfElse(t, f));
            }
            Tok::Word(w) => out.push(Ps::Op(String::from_utf8_lossy(w).into_owned())),
            _ => {}
        }
    }
    out
}

fn run_ps(ops: &[Ps], st: &mut Vec<f64>, depth: u32) {
    if depth > 32 {
        return;
    }
    let b = |v: bool| if v { 1.0 } else { 0.0 };
    for op in ops {
        if st.len() > 1000 {
            return;
        }
        match op {
            Ps::Num(n) => st.push(*n),
            Ps::If(t) => {
                if st.pop().unwrap_or(0.0) != 0.0 {
                    run_ps(t, st, depth + 1);
                }
            }
            Ps::IfElse(t, f) => {
                if st.pop().unwrap_or(0.0) != 0.0 {
                    run_ps(t, st, depth + 1)
                } else {
                    run_ps(f, st, depth + 1)
                }
            }
            Ps::Op(o) => {
                let mut pop = || st.pop().unwrap_or(0.0);
                let r: Option<f64> = match o.as_str() {
                    "add" => Some(pop() + pop()),
                    "sub" => {
                        let (y, x) = (pop(), pop());
                        Some(x - y)
                    }
                    "mul" => Some(pop() * pop()),
                    "div" => {
                        let (y, x) = (pop(), pop());
                        Some(if y == 0.0 { 0.0 } else { x / y })
                    }
                    "idiv" => {
                        let (y, x) = (pop() as i64, pop() as i64);
                        Some(if y == 0 { 0.0 } else { (x / y) as f64 })
                    }
                    "mod" => {
                        let (y, x) = (pop() as i64, pop() as i64);
                        Some(if y == 0 { 0.0 } else { (x % y) as f64 })
                    }
                    "neg" => Some(-pop()),
                    "abs" => Some(pop().abs()),
                    "ceiling" => Some(pop().ceil()),
                    "floor" => Some(pop().floor()),
                    "round" => Some((pop() + 0.5).floor()),
                    "truncate" | "cvi" => Some(pop().trunc()),
                    "cvr" => Some(pop()),
                    "sqrt" => Some(pop().max(0.0).sqrt()),
                    "sin" => Some(pop().to_radians().sin()),
                    "cos" => Some(pop().to_radians().cos()),
                    "atan" => {
                        let (den, num) = (pop(), pop());
                        Some(num.atan2(den).to_degrees().rem_euclid(360.0))
                    }
                    "exp" => {
                        let (e, x) = (pop(), pop());
                        Some(x.powf(e))
                    }
                    "ln" => Some(pop().max(1e-300).ln()),
                    "log" => Some(pop().max(1e-300).log10()),
                    "eq" => Some(b(pop() == pop())),
                    "ne" => Some(b(pop() != pop())),
                    "gt" => {
                        let (y, x) = (pop(), pop());
                        Some(b(x > y))
                    }
                    "ge" => {
                        let (y, x) = (pop(), pop());
                        Some(b(x >= y))
                    }
                    "lt" => {
                        let (y, x) = (pop(), pop());
                        Some(b(x < y))
                    }
                    "le" => {
                        let (y, x) = (pop(), pop());
                        Some(b(x <= y))
                    }
                    "and" => Some((pop() as i64 & pop() as i64) as f64),
                    "or" => Some((pop() as i64 | pop() as i64) as f64),
                    "xor" => Some((pop() as i64 ^ pop() as i64) as f64),
                    "not" => {
                        let x = pop();
                        Some(if x == 0.0 {
                            1.0
                        } else if x == 1.0 {
                            0.0
                        } else {
                            !(x as i64) as f64
                        })
                    }
                    "bitshift" => {
                        let (s, x) = (pop() as i64, pop() as i64);
                        Some(if s >= 0 {
                            (x << s.min(62)) as f64
                        } else {
                            (x >> (-s).min(62)) as f64
                        })
                    }
                    "true" => Some(1.0),
                    "false" => Some(0.0),
                    "pop" => {
                        pop();
                        None
                    }
                    "dup" => {
                        let x = st.last().copied().unwrap_or(0.0);
                        Some(x)
                    }
                    "exch" => {
                        let (y, x) = (pop(), pop());
                        st.push(y);
                        Some(x)
                    }
                    "copy" => {
                        let n = (pop().max(0.0) as usize).min(st.len());
                        let from = st.len() - n;
                        st.extend_from_within(from..);
                        None
                    }
                    "index" => {
                        let n = pop().max(0.0) as usize;
                        Some(if n < st.len() {
                            st[st.len() - 1 - n]
                        } else {
                            0.0
                        })
                    }
                    "roll" => {
                        let (j, n) = (pop() as i64, pop().max(0.0) as usize);
                        let n = n.min(st.len());
                        if n > 0 {
                            let from = st.len() - n;
                            let s = &mut st[from..];
                            let k = j.rem_euclid(n as i64) as usize;
                            s.rotate_right(k);
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(v) = r {
                    st.push(v);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calculator_runs_its_program() {
        let code = b"{ 2 copy gt { exch } if pop 0.5 mul dup 0.25 lt { 1 } { 0 } ifelse }";
        let mut l = Lexer::new(code, 0);
        l.next();
        let ops = ps_block(&mut l, 0);
        let f = Function::Calc {
            ops,
            range: vec![0.0, 1.0, 0.0, 1.0],
            domain: vec![0.0, 1.0, 0.0, 1.0],
        };
        // min(0.2, 0.8) / 2 = 0.1 < 0.25
        assert_eq!(f.eval(&[0.2, 0.8]), vec![0.1, 1.0]);
    }

    #[test]
    fn a_stitched_function_picks_its_piece() {
        let lo = Function::Exp {
            c0: vec![0.0],
            c1: vec![1.0],
            n: 1.0,
            domain: [0.0, 1.0],
        };
        let hi = Function::Exp {
            c0: vec![1.0],
            c1: vec![0.0],
            n: 1.0,
            domain: [0.0, 1.0],
        };
        let f = Function::Stitch {
            fns: vec![lo, hi],
            bounds: vec![0.5],
            encode: vec![0.0, 1.0, 0.0, 1.0],
            domain: [0.0, 1.0],
        };
        assert!((f.eval(&[0.25])[0] - 0.5).abs() < 1e-9);
        assert!((f.eval(&[0.75])[0] - 0.5).abs() < 1e-9);
        assert!((f.eval(&[1.0])[0]).abs() < 1e-9);
    }
}
