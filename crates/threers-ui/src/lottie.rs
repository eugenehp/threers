//! Lottie animations (Bodymovin JSON, as After Effects exports them),
//! played in a [`Ui`] as vector paths. **With the `json` feature.**
//!
//! What it plays: shape layers, null layers (for parenting) and solid
//! layers; groups inside groups; rectangles (rounded), ellipses and paths;
//! fills and strokes; every transform (anchor, position — together or by
//! axis — scale, rotation, opacity) of layers and groups, and layers
//! parented to others; keyframes eased by their bezier handles, linear, or
//! held; layers' in and out points; trim paths. What it does not, it says in
//! [`Lottie::warnings`] and leaves out: precomps, masks and mattes,
//! gradients (drawn in their first colour), text, images, effects,
//! expressions. Trim paths are drawn (see [`trim`](crate::trim)), each
//! shape on its own or the shapes as one line, as the file says.
//!
//! Where the system asks for reduced motion, an animation holds its first
//! frame.
//!
//! ```
//! use threers_ui::lottie::Lottie;
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! // A 10 × 10 square sliding across a 100-wide canvas in a second.
//! let json = r#"{"v":"5.7","fr":30,"ip":0,"op":30,"w":100,"h":100,"layers":[
//!   {"ty":4,"ind":1,"ip":0,"op":30,"st":0,
//!    "ks":{"p":{"a":1,"k":[{"t":0,"s":[10,50],"i":{"x":[1],"y":[1]},"o":{"x":[0],"y":[0]}},{"t":30,"s":[90,50]}]}},
//!    "shapes":[{"ty":"rc","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[10,10]},"r":{"a":0,"k":0}},
//!              {"ty":"fl","c":{"a":0,"k":[1,0,0,1]},"o":{"a":0,"k":100}}]}]}"#;
//! let anim = Lottie::parse(json).unwrap();
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let n = ui.add_lottie(root, style! { width: 100px; height: 100px; }, anim);
//! // (it plays while it shows)
//! ui.layout(200.0, 200.0, &mut FixedWidthText(7.0));
//! ui.step(0.5);
//! ui.layout(200.0, 200.0, &mut FixedWidthText(7.0));
//! assert_eq!(ui.lottie_frame(n), Some(15.0));
//! ```

use std::rc::Rc;

use serde_json::Value as J;

use crate::tree::{NodeId, Ui};
use crate::Rgba;

/// A keyframe: when, its value, where it goes (if it says), its easing.
#[derive(Debug, Clone)]
struct Kf {
    t: f32,
    s: Vec<f32>,
    e: Option<Vec<f32>>,
    /// Out handle of this keyframe, in handle of the next: (x, y) each.
    o: (f32, f32),
    i: (f32, f32),
    hold: bool,
}

/// A property: fixed, or by keyframes.
#[derive(Debug, Clone)]
enum Prop {
    Fixed(Vec<f32>),
    Keys(Vec<Kf>),
}

impl Prop {
    fn constant(v: &[f32]) -> Prop {
        Prop::Fixed(v.to_vec())
    }

    fn at(&self, t: f32) -> Vec<f32> {
        match self {
            Prop::Fixed(v) => v.clone(),
            Prop::Keys(k) => {
                if k.is_empty() {
                    return vec![];
                }
                if t <= k[0].t {
                    return k[0].s.clone();
                }
                for w in k.windows(2) {
                    let (a, b) = (&w[0], &w[1]);
                    if t < b.t {
                        if a.hold {
                            return a.s.clone();
                        }
                        let end = a.e.clone().unwrap_or_else(|| b.s.clone());
                        let u = (t - a.t) / (b.t - a.t).max(1e-6);
                        let e = ease(a.o, a.i, u);
                        return a
                            .s
                            .iter()
                            .zip(end.iter().chain(std::iter::repeat(&0.0)))
                            .map(|(x, y)| x + (y - x) * e)
                            .collect();
                    }
                }
                let last = &k[k.len() - 1];
                // Old files keep the end in the one before the last.
                match (&last.s.is_empty(), k.len() >= 2) {
                    (true, true) => k[k.len() - 2].e.clone().unwrap_or_default(),
                    _ => last.s.clone(),
                }
            }
        }
    }

    fn one(&self, t: f32, default: f32) -> f32 {
        self.at(t).first().copied().unwrap_or(default)
    }
}

/// A cubic bezier easing through (0,0), `o`, `i`, (1,1): its y where its
/// x is `u`.
fn ease(o: (f32, f32), i: (f32, f32), u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    let bez = |p1: f32, p2: f32, t: f32| {
        let mt = 1.0 - t;
        3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t
    };
    // x(t) = u, by bisection (monotone for handles in [0, 1]).
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if bez(o.0, i.0, mid) < u {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(o.1, i.1, (lo + hi) / 2.0)
}

/// A path's points: vertices, and their in and out tangents (relative).
#[derive(Debug, Clone, PartialEq)]
struct Bez {
    v: Vec<[f32; 2]>,
    i: Vec<[f32; 2]>,
    o: Vec<[f32; 2]>,
    closed: bool,
}

/// A path keyframe: when, the path, its out and in handles, held.
type PathKey = (f32, Bez, (f32, f32), (f32, f32), bool);

#[derive(Debug, Clone)]
enum PathProp {
    Fixed(Bez),
    Keys(Vec<PathKey>),
}

impl PathProp {
    fn at(&self, t: f32) -> Bez {
        match self {
            PathProp::Fixed(b) => b.clone(),
            PathProp::Keys(k) => {
                if t <= k[0].0 || k.len() == 1 {
                    return k[0].1.clone();
                }
                for w in k.windows(2) {
                    let (a, b) = (&w[0], &w[1]);
                    if t < b.0 {
                        if a.4 {
                            return a.1.clone();
                        }
                        let e = ease(a.2, a.3, (t - a.0) / (b.0 - a.0).max(1e-6));
                        let lerp = |p: &[[f32; 2]], q: &[[f32; 2]]| -> Vec<[f32; 2]> {
                            p.iter()
                                .zip(q)
                                .map(|(x, y)| [x[0] + (y[0] - x[0]) * e, x[1] + (y[1] - x[1]) * e])
                                .collect()
                        };
                        return Bez {
                            v: lerp(&a.1.v, &b.1.v),
                            i: lerp(&a.1.i, &b.1.i),
                            o: lerp(&a.1.o, &b.1.o),
                            closed: a.1.closed,
                        };
                    }
                }
                k[k.len() - 1].1.clone()
            }
        }
    }
}

/// A transform: anchor, position (or by axis), scale (%), rotation (°),
/// opacity (%).
#[derive(Debug, Clone)]
struct Xf {
    a: Prop,
    p: Prop,
    px: Option<(Prop, Prop)>,
    s: Prop,
    r: Prop,
    o: Prop,
}

type M = [f32; 6];

fn mul(a: &M, b: &M) -> M {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

impl Xf {
    fn identity() -> Xf {
        Xf {
            a: Prop::constant(&[0.0, 0.0]),
            p: Prop::constant(&[0.0, 0.0]),
            px: None,
            s: Prop::constant(&[100.0, 100.0]),
            r: Prop::constant(&[0.0]),
            o: Prop::constant(&[100.0]),
        }
    }

    fn matrix(&self, t: f32) -> M {
        let a = self.a.at(t);
        let p = match &self.px {
            Some((x, y)) => vec![x.one(t, 0.0), y.one(t, 0.0)],
            None => self.p.at(t),
        };
        let s = self.s.at(t);
        let r = self.r.one(t, 0.0).to_radians();
        let g = |v: &[f32], i: usize, d: f32| v.get(i).copied().unwrap_or(d);
        let (sx, sy) = (g(&s, 0, 100.0) / 100.0, g(&s, 1, 100.0) / 100.0);
        let (sn, cs) = r.sin_cos();
        // T(p) · R(r) · S(s) · T(−a)
        let rs = [cs * sx, sn * sx, -sn * sy, cs * sy, 0.0, 0.0];
        let ta = [1.0, 0.0, 0.0, 1.0, -g(&a, 0, 0.0), -g(&a, 1, 0.0)];
        let mut m = mul(&rs, &ta);
        m[4] += g(&p, 0, 0.0);
        m[5] += g(&p, 1, 0.0);
        m
    }

    fn opacity(&self, t: f32) -> f32 {
        (self.o.one(t, 100.0) / 100.0).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
enum Geo {
    Rect { p: Prop, s: Prop, r: Prop },
    Ellipse { p: Prop, s: Prop },
    Path(PathProp),
}

/// A trim paths item: the stretch drawn of the shapes before it, in
/// percent of their length, moved by an offset in degrees (a turn is 360).
#[derive(Debug)]
struct TrimProp {
    start: Prop,
    end: Prop,
    offset: Prop,
    /// The shapes as one line in order ("individually"), not each on its
    /// own ("simultaneously").
    together: bool,
}

impl TrimProp {
    fn at(&self, t: f32) -> crate::trim::Trim {
        crate::trim::Trim {
            start: self.start.one(t, 0.0) / 100.0,
            end: self.end.one(t, 100.0) / 100.0,
            offset: self.offset.one(t, 0.0) / 360.0,
            together: self.together,
        }
    }
}

/// A shape, under the transforms of the groups it is in inside those round
/// its paint, and the trims over it (innermost first).
type Shape = (Geo, Vec<Rc<Xf>>, Vec<Rc<TrimProp>>);

#[derive(Debug, Clone)]
struct Paint {
    stroke: Option<Prop>,
    color: Prop,
    opacity: Prop,
}

/// Something drawn: shapes under the transforms of the groups they are in,
/// painted.
#[derive(Debug, Clone)]
struct Draw {
    layer: usize,
    /// The groups' transforms round the paint, outermost first.
    groups: Vec<Rc<Xf>>,
    /// Each shape, with the transforms of groups inside those round the
    /// paint that it is in, and its trims.
    shapes: Vec<Shape>,
    paint: Paint,
}

#[derive(Debug, Clone)]
struct Layer {
    ind: i64,
    parent: Option<i64>,
    ip: f32,
    op: f32,
    st: f32,
    ks: Xf,
}

/// A Lottie animation, read (see the [module docs](self)).
#[derive(Debug, Clone)]
pub struct Lottie {
    pub width: f32,
    pub height: f32,
    /// Frames a second.
    pub frame_rate: f32,
    pub in_point: f32,
    pub out_point: f32,
    layers: Vec<Layer>,
    draws: Vec<Draw>,
    /// What it holds that is not played.
    pub warnings: Vec<String>,
}

fn num(j: &J) -> Option<f32> {
    j.as_f64().map(|v| v as f32)
}

fn nums(j: &J) -> Vec<f32> {
    match j {
        J::Array(a) => a.iter().filter_map(num).collect(),
        j => num(j).into_iter().collect(),
    }
}

fn handle(j: Option<&J>) -> (f32, f32) {
    let Some(j) = j else { return (0.0, 0.0) };
    let first = |k: &str| {
        j.get(k)
            .map(|v| nums(v).first().copied().unwrap_or(0.0))
            .unwrap_or(0.0)
    };
    (first("x"), first("y"))
}

fn prop(j: Option<&J>, default: &[f32]) -> Prop {
    let Some(j) = j else {
        return Prop::constant(default);
    };
    let animated = j.get("a").and_then(J::as_i64) == Some(1);
    let k = j.get("k").unwrap_or(j);
    if animated && let J::Array(kfs) = k {
        let mut out = vec![];
        for kf in kfs {
            out.push(Kf {
                t: kf.get("t").and_then(num).unwrap_or(0.0),
                s: kf.get("s").map(nums).unwrap_or_default(),
                e: kf.get("e").map(nums),
                o: handle(kf.get("o")),
                i: handle(kf.get("i")),
                hold: kf.get("h").and_then(J::as_i64) == Some(1),
            });
        }
        return Prop::Keys(out);
    }
    let v = nums(k);
    Prop::Fixed(if v.is_empty() { default.to_vec() } else { v })
}

fn bez(j: &J) -> Option<Bez> {
    let pts = |k: &str| -> Vec<[f32; 2]> {
        j.get(k)
            .and_then(J::as_array)
            .map(|a| {
                a.iter()
                    .map(|p| {
                        let v = nums(p);
                        [
                            v.first().copied().unwrap_or(0.0),
                            v.get(1).copied().unwrap_or(0.0),
                        ]
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let v = pts("v");
    if v.is_empty() {
        return None;
    }
    let n = v.len();
    let fill = |mut p: Vec<[f32; 2]>| {
        p.resize(n, [0.0, 0.0]);
        p
    };
    Some(Bez {
        i: fill(pts("i")),
        o: fill(pts("o")),
        v,
        closed: j.get("c").and_then(J::as_bool).unwrap_or(false),
    })
}

fn path_prop(j: &J) -> Option<PathProp> {
    let animated = j.get("a").and_then(J::as_i64) == Some(1);
    let k = j.get("k")?;
    if animated {
        let mut out = vec![];
        for kf in k.as_array()? {
            let s = kf.get("s").and_then(|s| s.get(0)).and_then(bez);
            if let Some(b) = s {
                out.push((
                    kf.get("t").and_then(num).unwrap_or(0.0),
                    b,
                    handle(kf.get("o")),
                    handle(kf.get("i")),
                    kf.get("h").and_then(J::as_i64) == Some(1),
                ));
            }
        }
        (!out.is_empty()).then_some(PathProp::Keys(out))
    } else {
        bez(k).map(PathProp::Fixed)
    }
}

fn xf(j: Option<&J>) -> Xf {
    let Some(j) = j else { return Xf::identity() };
    let p = j.get("p");
    let split = p.and_then(|p| p.get("s")).and_then(J::as_bool) == Some(true);
    Xf {
        a: prop(j.get("a"), &[0.0, 0.0]),
        p: prop(p, &[0.0, 0.0]),
        px: split.then(|| {
            let p = p.expect("split");
            (prop(p.get("x"), &[0.0]), prop(p.get("y"), &[0.0]))
        }),
        s: prop(j.get("s"), &[100.0, 100.0]),
        r: prop(j.get("r").or_else(|| j.get("rz")), &[0.0]),
        o: prop(j.get("o"), &[100.0]),
    }
}

impl Lottie {
    /// Reads Lottie JSON.
    pub fn parse(json: &str) -> Result<Lottie, String> {
        let root: J = serde_json::from_str(json).map_err(|e| format!("not Lottie JSON: {e}"))?;
        let get = |k: &str, d: f32| root.get(k).and_then(num).unwrap_or(d);
        let mut l = Lottie {
            width: get("w", 0.0),
            height: get("h", 0.0),
            frame_rate: get("fr", 30.0).max(1.0),
            in_point: get("ip", 0.0),
            out_point: get("op", 0.0),
            layers: vec![],
            draws: vec![],
            warnings: vec![],
        };
        if l.width <= 0.0 || l.height <= 0.0 {
            return Err("a Lottie animation needs `w` and `h`".into());
        }
        let layers = root
            .get("layers")
            .and_then(J::as_array)
            .cloned()
            .unwrap_or_default();
        // Drawn bottom first: the file lists the top layer first.
        for (k, layer) in layers.iter().enumerate().rev() {
            let ty = layer.get("ty").and_then(J::as_i64).unwrap_or(-1);
            let idx = l.layers.len();
            l.layers.push(Layer {
                ind: layer.get("ind").and_then(J::as_i64).unwrap_or(k as i64),
                parent: layer.get("parent").and_then(J::as_i64),
                ip: layer.get("ip").and_then(num).unwrap_or(l.in_point),
                op: layer.get("op").and_then(num).unwrap_or(l.out_point),
                st: layer.get("st").and_then(num).unwrap_or(0.0),
                ks: xf(layer.get("ks")),
            });
            if layer
                .get("masksProperties")
                .is_some_and(|m| m.as_array().is_some_and(|a| !a.is_empty()))
            {
                l.warnings.push(format!("layer {k}: masks are not drawn"));
            }
            if layer.get("tt").is_some() {
                l.warnings.push(format!("layer {k}: mattes are not drawn"));
            }
            match ty {
                4 => {
                    let shapes = layer
                        .get("shapes")
                        .and_then(J::as_array)
                        .cloned()
                        .unwrap_or_default();
                    l.group(&shapes, idx, &[]);
                }
                3 => {}
                1 => {
                    let w = layer.get("sw").and_then(num).unwrap_or(0.0);
                    let h = layer.get("sh").and_then(num).unwrap_or(0.0);
                    let c = layer
                        .get("sc")
                        .and_then(J::as_str)
                        .and_then(crate::css::color)
                        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                    l.draws.push(Draw {
                        layer: idx,
                        groups: vec![],
                        shapes: vec![(
                            Geo::Rect {
                                p: Prop::constant(&[w / 2.0, h / 2.0]),
                                s: Prop::constant(&[w, h]),
                                r: Prop::constant(&[0.0]),
                            },
                            vec![],
                            vec![],
                        )],
                        paint: Paint {
                            stroke: None,
                            color: Prop::constant(&c),
                            opacity: Prop::constant(&[100.0]),
                        },
                    });
                }
                0 => l
                    .warnings
                    .push(format!("layer {k}: precomps are not played")),
                2 => l.warnings.push(format!("layer {k}: images are not drawn")),
                5 => l.warnings.push(format!("layer {k}: text is not drawn")),
                other => l
                    .warnings
                    .push(format!("layer {k}: type {other} is not drawn")),
            }
        }
        Ok(l)
    }

    /// The items of a group (or a shape layer's shapes), inside `groups`:
    /// a paint takes every shape before it here and in the groups here.
    fn group(&mut self, items: &[J], layer: usize, groups: &[Rc<Xf>]) -> Vec<Shape> {
        // The group's own transform: its last item, `tr`.
        let own = items
            .iter()
            .find(|i| i.get("ty").and_then(J::as_str) == Some("tr"))
            .map(|t| Rc::new(xf(Some(t))));
        let mut chain = groups.to_vec();
        if let Some(t) = &own {
            chain.push(t.clone());
        }
        let mut shapes: Vec<Shape> = vec![];
        let mut paints = vec![];
        // A paint takes the shapes listed before it in the file.
        for item in items.iter() {
            let ty = item.get("ty").and_then(J::as_str).unwrap_or("");
            if item.get("hd").and_then(J::as_bool) == Some(true) {
                continue;
            }
            match ty {
                "rc" => shapes.push((
                    Geo::Rect {
                        p: prop(item.get("p"), &[0.0, 0.0]),
                        s: prop(item.get("s"), &[0.0, 0.0]),
                        r: prop(item.get("r"), &[0.0]),
                    },
                    vec![],
                    vec![],
                )),
                "el" => shapes.push((
                    Geo::Ellipse {
                        p: prop(item.get("p"), &[0.0, 0.0]),
                        s: prop(item.get("s"), &[0.0, 0.0]),
                    },
                    vec![],
                    vec![],
                )),
                "sh" => {
                    if let Some(p) = item.get("ks").and_then(path_prop) {
                        shapes.push((Geo::Path(p), vec![], vec![]));
                    }
                }
                "gr" => {
                    let inner = item
                        .get("it")
                        .and_then(J::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let t = inner
                        .iter()
                        .find(|i| i.get("ty").and_then(J::as_str) == Some("tr"))
                        .map(|t| Rc::new(xf(Some(t))));
                    // Its shapes come up to paints here, under its transform.
                    for (g, mut c, trims) in self.group(&inner, layer, &chain) {
                        if let Some(t) = &t {
                            c.insert(0, t.clone());
                        }
                        shapes.push((g, c, trims));
                    }
                }
                "fl" | "st" | "gf" | "gs" => {
                    if ty.starts_with('g') {
                        self.warnings
                            .push("gradients are drawn in their first colour".into());
                    }
                    let color = if ty.starts_with('g') {
                        let g = prop(
                            item.get("g").and_then(|g| g.get("k")),
                            &[0.0, 0.0, 0.0, 0.0],
                        );
                        Prop::Fixed(
                            g.at(0.0)
                                .iter()
                                .skip(1)
                                .take(3)
                                .copied()
                                .chain([1.0])
                                .collect(),
                        )
                    } else {
                        prop(item.get("c"), &[0.0, 0.0, 0.0, 1.0])
                    };
                    paints.push((
                        shapes.len(),
                        Paint {
                            stroke: matches!(ty, "st" | "gs").then(|| prop(item.get("w"), &[1.0])),
                            color,
                            opacity: prop(item.get("o"), &[100.0]),
                        },
                    ));
                }
                "tr" => {}
                "tm" => {
                    // It trims the shapes listed before it, those in the
                    // groups before it too.
                    let trim = Rc::new(TrimProp {
                        start: prop(item.get("s"), &[0.0]),
                        end: prop(item.get("e"), &[100.0]),
                        offset: prop(item.get("o"), &[0.0]),
                        together: item.get("m").and_then(num) == Some(2.0),
                    });
                    for shape in &mut shapes {
                        shape.2.push(trim.clone());
                    }
                }
                "rp" => self.warnings.push("repeaters are not drawn".into()),
                other => self
                    .warnings
                    .push(format!("the shape `{other}` is not drawn")),
            }
        }
        // A paint above the shapes listed before it: the file's first paint
        // is on top, so drawn last.
        for (upto, paint) in paints.into_iter().rev() {
            let s: Vec<Shape> = shapes[..upto].to_vec();
            if !s.is_empty() {
                self.draws.push(Draw {
                    layer,
                    groups: chain.clone(),
                    shapes: s,
                    paint,
                });
            }
        }
        shapes
    }

    /// One time through, in seconds.
    pub fn duration(&self) -> f32 {
        (self.out_point - self.in_point).max(0.0) / self.frame_rate
    }

    /// The frame `seconds` in, looping.
    pub fn frame_at(&self, seconds: f32) -> f32 {
        let len = (self.out_point - self.in_point).max(1e-6);
        self.in_point + (seconds * self.frame_rate) % len
    }

    /// A layer's transform at frame `t`, its parents' on the outside.
    fn layer_matrix(&self, i: usize, t: f32, depth: usize) -> M {
        let l = &self.layers[i];
        let own = l.ks.matrix(t - l.st);
        match l
            .parent
            .and_then(|p| self.layers.iter().position(|x| x.ind == p))
        {
            Some(p) if depth < 32 && p != i => mul(&self.layer_matrix(p, t, depth + 1), &own),
            _ => own,
        }
    }

    /// What is drawn at frame `t`: each drawable's path data in the
    /// composition's coordinates, colour (opacity in its alpha), and stroke
    /// width (`None`: filled); `None` for one not shown now.
    #[allow(clippy::type_complexity)]
    pub(crate) fn render(&self, t: f32) -> Vec<Option<(String, Rgba, Option<f32>)>> {
        self.draws
            .iter()
            .map(|d| {
                let l = &self.layers[d.layer];
                if t < l.ip || t >= l.op {
                    return None;
                }
                let lt = t - l.st;
                let mut m = self.layer_matrix(d.layer, t, 0);
                let mut opacity = l.ks.opacity(lt);
                for g in &d.groups {
                    m = mul(&m, &g.matrix(lt));
                    opacity *= g.opacity(lt);
                }
                let mut paths: Vec<String> = d
                    .shapes
                    .iter()
                    .map(|(geo, inner, _)| {
                        let mut gm = m;
                        for g in inner {
                            gm = mul(&gm, &g.matrix(lt));
                        }
                        let mut path = String::new();
                        path_of(geo, lt, &gm, &mut path);
                        path
                    })
                    .collect();
                trim_shapes(&d.shapes, &mut paths, lt);
                let path = paths.join(" ");
                let c = d.paint.color.at(lt);
                let g = |i: usize, dflt: f32| c.get(i).copied().unwrap_or(dflt);
                let alpha =
                    g(3, 1.0) * opacity * (d.paint.opacity.one(lt, 100.0) / 100.0).clamp(0.0, 1.0);
                let color = [g(0, 0.0), g(1, 0.0), g(2, 0.0), alpha.clamp(0.0, 1.0)];
                let stroke = d.paint.stroke.as_ref().map(|w| {
                    // Scaled with what it is drawn under, roughly.
                    w.one(lt, 1.0) * (m[0] * m[3] - m[1] * m[2]).abs().sqrt()
                });
                Some((path, color, stroke))
            })
            .collect()
    }
}

/// `paths` (one per shape of `shapes`) trimmed by the trims over them,
/// innermost first, each at time `t`. A trim of shapes as one line takes
/// all those it is over together.
fn trim_shapes(shapes: &[Shape], paths: &mut [String], t: f32) {
    let mut done: Vec<*const TrimProp> = vec![];
    for (i, (_, _, trims)) in shapes.iter().enumerate() {
        for trim in trims {
            let key = Rc::as_ptr(trim);
            if done.contains(&key) {
                continue;
            }
            let at = trim.at(t);
            if at.together {
                done.push(key);
                let over: Vec<usize> = (i..shapes.len())
                    .filter(|&k| shapes[k].2.iter().any(|x| Rc::ptr_eq(x, trim)))
                    .collect();
                let d: Vec<String> = over.iter().map(|&k| paths[k].clone()).collect();
                // Shapes left with nothing drawn come back empty.
                let cut = crate::trim::trim_paths_keeping(&d, &at);
                for (k, p) in over.into_iter().zip(cut) {
                    paths[k] = p;
                }
            } else {
                let cut = crate::trim::trim_paths_keeping(std::slice::from_ref(&paths[i]), &at);
                paths[i] = cut.into_iter().next().unwrap_or_default();
            }
        }
    }
}

/// `geo` at time `t` under `m`, as SVG path data, added to `out`.
fn path_of(geo: &Geo, t: f32, m: &M, out: &mut String) {
    let pt = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
    let mut b = match geo {
        Geo::Path(p) => p.at(t),
        Geo::Rect { p, s, r } => {
            let (p, s) = (p.at(t), s.at(t));
            let (cx, cy) = (
                p.first().copied().unwrap_or(0.0),
                p.get(1).copied().unwrap_or(0.0),
            );
            let (w, h) = (
                s.first().copied().unwrap_or(0.0),
                s.get(1).copied().unwrap_or(0.0),
            );
            let r = r.one(t, 0.0).min(w / 2.0).min(h / 2.0).max(0.0);
            let (l, tp, rt, bt) = (cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0);
            let k = r * 0.5523;
            if r <= 0.0 {
                Bez {
                    v: vec![[rt, tp], [rt, bt], [l, bt], [l, tp]],
                    i: vec![[0.0; 2]; 4],
                    o: vec![[0.0; 2]; 4],
                    closed: true,
                }
            } else {
                Bez {
                    v: vec![
                        [rt - r, tp],
                        [rt, tp + r],
                        [rt, bt - r],
                        [rt - r, bt],
                        [l + r, bt],
                        [l, bt - r],
                        [l, tp + r],
                        [l + r, tp],
                    ],
                    i: vec![
                        [-k, 0.0],
                        [0.0, -k],
                        [0.0, 0.0],
                        [k, 0.0],
                        [0.0, 0.0],
                        [0.0, k],
                        [0.0, 0.0],
                        [-k, 0.0],
                    ],
                    o: vec![
                        [k, 0.0],
                        [0.0, 0.0],
                        [0.0, k],
                        [0.0, 0.0],
                        [-k, 0.0],
                        [0.0, 0.0],
                        [0.0, -k],
                        [0.0, 0.0],
                    ],
                    closed: true,
                }
            }
        }
        Geo::Ellipse { p, s } => {
            let (p, s) = (p.at(t), s.at(t));
            let (cx, cy) = (
                p.first().copied().unwrap_or(0.0),
                p.get(1).copied().unwrap_or(0.0),
            );
            let (rx, ry) = (
                s.first().copied().unwrap_or(0.0) / 2.0,
                s.get(1).copied().unwrap_or(0.0) / 2.0,
            );
            let (kx, ky) = (rx * 0.5523, ry * 0.5523);
            Bez {
                v: vec![[cx, cy - ry], [cx + rx, cy], [cx, cy + ry], [cx - rx, cy]],
                i: vec![[-kx, 0.0], [0.0, -ky], [kx, 0.0], [0.0, ky]],
                o: vec![[kx, 0.0], [0.0, ky], [-kx, 0.0], [0.0, -ky]],
                closed: true,
            }
        }
    };
    let n = b.v.len();
    if n == 0 {
        return;
    }
    b.i.resize(n, [0.0; 2]);
    b.o.resize(n, [0.0; 2]);
    let (x0, y0) = pt(b.v[0][0], b.v[0][1]);
    out.push_str(&format!("M{x0:.3} {y0:.3}"));
    let segs = if b.closed { n } else { n - 1 };
    for k in 0..segs {
        let (a, c) = (k, (k + 1) % n);
        let (c1x, c1y) = pt(b.v[a][0] + b.o[a][0], b.v[a][1] + b.o[a][1]);
        let (c2x, c2y) = pt(b.v[c][0] + b.i[c][0], b.v[c][1] + b.i[c][1]);
        let (x, y) = pt(b.v[c][0], b.v[c][1]);
        out.push_str(&format!(
            "C{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {x:.3} {y:.3}"
        ));
    }
    if b.closed {
        out.push('Z');
    }
}

/// A Lottie animation playing in a node.
#[derive(Debug, Clone)]
pub(crate) struct Playing {
    lottie: Rc<Lottie>,
    elapsed: f32,
    pub playing: bool,
    nodes: Vec<NodeId>,
    frame: f32,
}

impl Ui {
    /// A box under `parent` playing `anim` (fitted to the box as an image
    /// is: give it a width or a height; see the [module docs](self)).
    pub fn add_lottie(&mut self, parent: NodeId, style: crate::Style, anim: Lottie) -> NodeId {
        let root = self.add_box(parent, style);
        let (w, h) = (anim.width, anim.height);
        self.update_style(root, |s| {
            if s.position == crate::Position::Static {
                s.position = crate::Position::Relative;
            }
            s.aspect_ratio = w / h;
            s.clip = true;
        });
        self.set_semantics(root, crate::Semantics::new(crate::Role::Image));
        let frame = anim.render(anim.in_point);
        let mut nodes = vec![];
        for d in &frame {
            let stroke = d.as_ref().and_then(|d| d.2);
            let n = self.add_path(
                root,
                crate::style! { position: absolute; left: 0; top: 0; width: 100%; height: 100%; },
                vec![],
                [0.0, 0.0, w, h],
                stroke,
                stroke.is_none(),
            );
            nodes.push(n);
        }
        let p = Playing {
            lottie: Rc::new(anim),
            elapsed: 0.0,
            playing: true,
            nodes,
            frame: f32::NAN,
        };
        self.env.lotties.insert(root, p);
        self.step_lotties(0.0);
        root
    }

    /// Plays or pauses the animation in `node`.
    pub fn set_lottie_playing(&mut self, node: NodeId, playing: bool) {
        if let Some(p) = self.env.lotties.get_mut(&node) {
            p.playing = playing;
        }
    }

    /// The frame `node`'s animation shows.
    pub fn lottie_frame(&self, node: NodeId) -> Option<f32> {
        self.env.lotties.get(&node).map(|p| p.frame)
    }

    pub(crate) fn step_lotties(&mut self, dt: f32) {
        if self.env.lotties.is_empty() {
            return;
        }
        let still = self.env.reduce_motion;
        let ids: Vec<NodeId> = self.env.lotties.keys().copied().collect();
        for id in ids {
            if !self.contains(id) {
                self.env.lotties.remove(&id);
                continue;
            }
            // Out of sight, it waits where it is (as a spinner does).
            let seen = self.is_on_screen(id);
            let p = self.env.lotties.get_mut(&id).expect("listed");
            if p.playing && !still && seen {
                p.elapsed += dt.max(0.0);
            }
            let frame = if still {
                p.lottie.in_point
            } else {
                p.lottie.frame_at(p.elapsed)
            };
            if frame == p.frame {
                continue;
            }
            p.frame = frame;
            let (lottie, nodes) = (p.lottie.clone(), p.nodes.clone());
            for (n, d) in nodes.into_iter().zip(lottie.render(frame)) {
                match d {
                    Some((path, color, _)) => {
                        self.set_path_data(n, vec![path]);
                        self.update_style(n, |s| {
                            s.display = crate::Display::Block;
                            s.color = color;
                            s.color_set = true;
                        });
                    }
                    None => self.update_style(n, |s| s.display = crate::Display::None),
                }
            }
        }
    }

    pub(crate) fn lotties_playing(&self) -> bool {
        !self.env.reduce_motion
            && self
                .env
                .lotties
                .iter()
                .any(|(n, p)| self.contains(*n) && self.is_on_screen(*n) && p.playing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_follows_its_handles() {
        assert!(
            (ease((0.0, 0.0), (1.0, 1.0), 0.25) - 0.25).abs() < 1e-3,
            "linear"
        );
        // Ease-in: slow at first.
        assert!(ease((0.42, 0.0), (1.0, 1.0), 0.25) < 0.1);
        let held = Prop::Keys(vec![
            Kf {
                t: 0.0,
                s: vec![1.0],
                e: None,
                o: (0.0, 0.0),
                i: (1.0, 1.0),
                hold: true,
            },
            Kf {
                t: 10.0,
                s: vec![5.0],
                e: None,
                o: (0.0, 0.0),
                i: (1.0, 1.0),
                hold: false,
            },
        ]);
        assert_eq!(held.at(9.9), [1.0]);
        assert_eq!(held.at(10.0), [5.0]);
    }

    #[test]
    fn parents_groups_and_paints_compose() {
        let json = r#"{"fr":10,"ip":0,"op":20,"w":200,"h":100,"layers":[
          {"ty":4,"ind":2,"parent":1,"ip":0,"op":20,"st":0,
           "ks":{"p":{"a":0,"k":[10,0]},"s":{"a":0,"k":[200,200]}},
           "shapes":[{"ty":"gr","it":[
              {"ty":"el","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[10,10]}},
              {"ty":"st","c":{"a":0,"k":[0,0,1,1]},"o":{"a":0,"k":50},"w":{"a":0,"k":2}},
              {"ty":"fl","c":{"a":0,"k":[0,1,0,1]},"o":{"a":0,"k":100}},
              {"ty":"tr","p":{"a":0,"k":[5,0]},"o":{"a":0,"k":50}}]}]},
          {"ty":3,"ind":1,"ip":0,"op":20,"ks":{"p":{"a":1,"k":[{"t":0,"s":[0,50]},{"t":20,"s":[100,50]}]}}},
          {"ty":0,"ind":3,"refId":"x"}]}"#;
        let l = Lottie::parse(json).unwrap();
        assert_eq!(l.warnings, ["layer 2: precomps are not played"]);
        let f = l.render(10.0);
        // stroke over fill: the stroke drawn last
        assert_eq!(f.len(), 2);
        let (fill, stroke) = (f[0].as_ref().unwrap(), f[1].as_ref().unwrap());
        assert_eq!((fill.2, fill.1), (None, [0.0, 1.0, 0.0, 0.5]));
        assert_eq!(stroke.1, [0.0, 0.0, 1.0, 0.25]);
        assert!(
            (stroke.2.unwrap() - 4.0).abs() < 1e-4,
            "scaled with its layer"
        );
        // The null at x 50; the layer 10 on; the group 5 on, ×2: the
        // ellipse's middle at 50 + 10 + 10 = 70, its top at 50 − 10.
        assert!(fill.0.starts_with("M70.000 40.000"), "{}", fill.0);
    }

    /// Where a drawn path ends: its last two numbers.
    fn last_point(d: &str) -> (f32, f32) {
        let n: Vec<f32> = d
            .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .filter_map(|w| w.parse().ok())
            .collect();
        (n[n.len() - 2], n[n.len() - 1])
    }

    #[test]
    fn trim_paths_draw_a_line_out() {
        // A stroke from (0, 50) to (100, 50), its end trimmed from 0% to 100%
        // over 10 frames; then two lines trimmed as one.
        let line = |y: u32| {
            format!(
                r#"{{"ty":"sh","ks":{{"a":0,"k":{{"c":false,"v":[[0,{y}],[100,{y}]],"i":[[0,0],[0,0]],"o":[[0,0],[0,0]]}}}}}}"#
            )
        };
        let json = format!(
            r#"{{"fr":10,"ip":0,"op":20,"w":100,"h":100,"layers":[
              {{"ty":4,"ind":1,"ip":0,"op":20,"st":0,"ks":{{}},"shapes":[
                {},
                {{"ty":"tm","s":{{"a":0,"k":0}},"e":{{"a":1,"k":[{{"t":0,"s":[0],"i":{{"x":[1],"y":[1]}},"o":{{"x":[0],"y":[0]}}}},{{"t":10,"s":[100]}}]}},"o":{{"a":0,"k":0}},"m":1}},
                {{"ty":"st","c":{{"a":0,"k":[1,1,1,1]}},"o":{{"a":0,"k":100}},"w":{{"a":0,"k":2}}}}]}},
              {{"ty":4,"ind":2,"ip":0,"op":20,"st":0,"ks":{{}},"shapes":[
                {},{},
                {{"ty":"tm","s":{{"a":0,"k":0}},"e":{{"a":0,"k":50}},"o":{{"a":0,"k":0}},"m":2}},
                {{"ty":"st","c":{{"a":0,"k":[1,1,1,1]}},"o":{{"a":0,"k":100}},"w":{{"a":0,"k":2}}}}]}}]}}"#,
            line(50),
            line(10),
            line(20)
        );
        let l = Lottie::parse(&json).unwrap();
        assert!(
            l.warnings.iter().all(|w| !w.contains("trim")),
            "{:?}",
            l.warnings
        );
        // (drawn bottom layer first: the file lists the top one first)
        let drawn = |t: f32, k: usize| l.render(t)[k].clone().unwrap().0;
        let (x, y) = last_point(&drawn(5.0, 1));
        assert!((x - 50.0).abs() < 0.1 && y == 50.0, "half way: {x} {y}");
        assert!(
            (last_point(&drawn(10.0, 1)).0 - 100.0).abs() < 0.1,
            "all of it"
        );
        // As one line, half of the two is all of the first and none of the
        // second.
        let both = drawn(0.0, 0);
        assert_eq!(both.matches('M').count(), 1, "{both}");
        assert_eq!(last_point(&both), (100.0, 10.0));
    }
}
