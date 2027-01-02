//! A drawing as a file of the 2000 format: its settings, its tables and
//! dictionaries, and everything drawn, each an object with a number, and a map
//! of where each of them is.

use super::object::plane;
use super::{fail, indexed, Block, Color, Drawing, DwgError, Entity, HatchLine, Layer, Shape};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};

type V3 = [f64; 3];
type Out<T> = Result<T, DwgError>;

/// A file, and what there was no way to write.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Written {
    pub data: Vec<u8>,
    /// Why some things are not in it, and how many.
    pub left: BTreeMap<String, usize>,
}

const Z: V3 = [0.0, 0.0, 1.0];

// The objects that are in each file. The numbers are those that they have in
// most.
const BLOCKS: u64 = 1;
const LAYERS: u64 = 2;
const STYLES: u64 = 3;
const LINES: u64 = 5;
const VIEWS: u64 = 6;
const PLANES: u64 = 7;
const PORTS: u64 = 8;
const APPS: u64 = 9;
const SIZES: u64 = 10;
const NAMED: u64 = 12;
const GROUPS: u64 = 13;
const PLOTS: u64 = 14;
const NORMAL: u64 = 15;
const LAYER_0: u64 = 16;
const STYLE: u64 = 17;
const APP: u64 = 18;
const BY_BLOCK: u64 = 20;
const BY_LAYER: u64 = 21;
const WHOLE_LINE: u64 = 22;
const DOUBLES: u64 = 23;
const DOUBLE: u64 = 24;
const SETUPS: u64 = 25;
const LAYOUTS: u64 = 26;
const MODEL: u64 = 31;
const MODEL_LAYOUT: u64 = 34;
const SIZE: u64 = 39;
const PAPER: u64 = 80;
const PAPER_LAYOUT: u64 = 81;
const HEADERS: u64 = 126;
const PORT: u64 = 127;
/// The first number for what is drawn.
const FREE: u64 = 128;

/// Bits one after the other.
#[derive(Default, Clone)]
struct Pen {
    data: Vec<u8>,
    bits: usize,
    /// A number was none.
    bad: bool,
}

impl Pen {
    fn bit(&mut self, on: bool) -> &mut Self {
        if self.bits.is_multiple_of(8) {
            self.data.push(0);
        }
        if on {
            self.data[self.bits / 8] |= 128 >> (self.bits % 8);
        }
        self.bits += 1;
        self
    }

    fn two(&mut self, x: u8) -> &mut Self {
        self.bit(x & 2 != 0).bit(x & 1 != 0)
    }

    fn rc(&mut self, x: u8) -> &mut Self {
        if self.bits.is_multiple_of(8) {
            self.data.push(x);
            self.bits += 8;
            return self;
        }
        (0..8).rev().fold(self, |p, i| p.bit(x >> i & 1 != 0))
    }

    fn bytes(&mut self, all: &[u8]) -> &mut Self {
        all.iter().fold(self, |p, b| p.rc(*b))
    }

    fn rl(&mut self, x: u32) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }

    fn rd(&mut self, x: f64) -> &mut Self {
        self.bad |= !x.is_finite();
        self.bytes(&x.to_le_bytes())
    }

    fn rd2(&mut self, p: [f64; 2]) -> &mut Self {
        self.rd(p[0]).rd(p[1])
    }

    /// Only used where the number before it is not worth looking at.
    fn dd(&mut self, x: f64) -> &mut Self {
        self.two(3).rd(x)
    }

    fn bs(&mut self, x: u16) -> &mut Self {
        match x {
            0 => self.two(2),
            256 => self.two(3),
            1..=255 => self.two(1).rc(x as u8),
            _ => self.two(0).bytes(&x.to_le_bytes()),
        }
    }

    fn bl(&mut self, x: u32) -> &mut Self {
        match x {
            0 => self.two(2),
            1..=255 => self.two(1).rc(x as u8),
            _ => self.two(0).rl(x),
        }
    }

    fn bd(&mut self, x: f64) -> &mut Self {
        if x == 0.0 {
            self.two(2)
        } else if x == 1.0 {
            self.two(1)
        } else {
            self.two(0).rd(x)
        }
    }

    fn bd2(&mut self, p: [f64; 2]) -> &mut Self {
        self.bd(p[0]).bd(p[1])
    }

    fn bd3(&mut self, p: V3) -> &mut Self {
        self.bd(p[0]).bd(p[1]).bd(p[2])
    }

    fn up(&mut self, z: V3) -> &mut Self {
        if z == Z {
            self.bit(true)
        } else {
            self.bit(false).bd3(z)
        }
    }

    fn handle(&mut self, code: u8, of: u64) -> &mut Self {
        let all = of.to_be_bytes();
        let skip = of.leading_zeros() as usize / 8;
        self.rc(code << 4 | (8 - skip) as u8).bytes(&all[skip..])
    }

    fn text(&mut self, all: &[u8]) -> &mut Self {
        self.bs(all.len().min(u16::MAX.into()) as u16).bytes(all)
    }

    fn join(&mut self, other: &Pen) -> &mut Self {
        self.bad |= other.bad;
        (0..other.bits).fold(self, |p, i| {
            p.bit(other.data[i / 8] >> (7 - i % 8) & 1 != 0)
        })
    }
}

/// The check that is after each part.
fn check(start: u16, data: &[u8]) -> u16 {
    data.iter().fold(start, |x, b| {
        (0..8).fold(x ^ u16::from(*b), |x, _| {
            x >> 1 ^ if x & 1 == 1 { 0xa001 } else { 0 }
        })
    })
}

/// A part between marks, with its size before and its check after it.
fn framed(mark: [u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = mark.to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    out.extend(check(0xc0c1, &out[16..]).to_le_bytes());
    out.extend(mark.map(|b| !b));
    out
}

/// Text in the letters of Western Europe, others by their number.
fn western(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for c in s.chars() {
        match c {
            '\0' => return None,
            ' '..='~' | '\n' | '\t' | '\u{a0}'..='ÿ' => out.push(c as u8),
            _ if (c as u32) < 0x10000 => out.extend(format!("\\U+{:04X}", c as u32).bytes()),
            _ => return None,
        }
    }
    (out.len() < 0x7fff).then_some(out)
}

/// The number of the colour that is nearest.
fn numbered(c: [u8; 3]) -> u16 {
    let off = |i: &u16| {
        let d = indexed(*i as u8);
        (0..3)
            .map(|k| (i32::from(d[k]) - i32::from(c[k])).pow(2))
            .sum::<i32>()
    };
    (1..=255).min_by_key(off).unwrap_or(7)
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn size(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> Option<V3> {
    let l = size(a);
    // So that up stays exactly up.
    (l > 0.0 && l.is_finite()).then(|| a.map(|x| x / l + 0.0))
}

/// A place by the axes of a plane.
fn within(axes: &[V3; 3], p: V3) -> V3 {
    axes.map(|a| dot(a, p))
}

/// The two halves across of an ellipse, the longer first, square to each
/// other, and by how much its angles are less.
fn halves(major: V3, minor: V3) -> (V3, V3, f64) {
    let (a, b, c) = (dot(major, major), dot(minor, minor), dot(major, minor));
    let small = 1e-12 * (a + b);
    if c.abs() <= small && a + small >= b {
        return (major, minor, 0.0);
    }
    let t = 0.5 * (2.0 * c).atan2(a - b);
    let (s, c) = t.sin_cos();
    let mix = |p: f64, q: f64| [0, 1, 2].map(|k| major[k] * p + minor[k] * q);
    (mix(c, s), mix(-s, c), t)
}

/// An object of the file.
struct Object {
    handle: u64,
    data: Vec<u8>,
}

/// An object as it is in the file, and whether its numbers are some.
fn object(kind: u16, handle: u64, what: &Pen, links: &Pen) -> Option<Object> {
    let mut head = Pen::default();
    head.bs(kind);
    let mut rest = Pen::default();
    rest.handle(0, handle).bs(0).join(what);
    let bits = head.bits + 32 + rest.bits;
    head.rl(bits as u32).join(&rest).join(links);
    if head.bad {
        return None;
    }
    let n = head.data.len();
    let mut data = Vec::with_capacity(n + 6);
    if n < 0x8000 {
        data.extend((n as u16).to_le_bytes());
    } else {
        data.extend((n as u16 & 0x7fff | 0x8000).to_le_bytes());
        data.extend(((n >> 15) as u16).to_le_bytes());
    }
    data.extend(head.data);
    data.extend(check(0xc0c1, &data).to_le_bytes());
    Some(Object { handle, data })
}

/// An entity without its neighbours: its kind, what is its own, what it
/// points to, and what is of it: its points, and their end.
#[derive(Default)]
struct Raw {
    kind: u16,
    what: Pen,
    links: Pen,
    parts: Vec<(u16, Pen)>,
}

struct Writer<'a> {
    drawing: &'a Drawing,
    objects: Vec<Object>,
    next: u64,
    layers: Vec<u64>,
    blocks: Vec<u64>,
    left: BTreeMap<String, usize>,
}

/// Where an entity is: in which space, and of whom.
#[derive(Clone, Copy)]
struct Space {
    mode: u8,
    owner: u64,
}

impl Writer<'_> {
    fn new_handle(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    /// Something that is not drawn.
    fn put(&mut self, kind: u16, handle: u64, owner: u64, follows: bool, what: &Pen, links: &Pen) {
        let mut all = Pen::default();
        all.bl(follows.into()).join(what);
        let mut to = Pen::default();
        to.handle(4, owner);
        if follows {
            to.handle(4, owner);
        }
        to.handle(3, 0).join(links);
        self.objects.extend(object(kind, handle, &all, &to));
    }

    /// A line of a table: its name, and the three marks of one that is not
    /// from another file.
    fn row(name: &[u8]) -> Pen {
        let mut p = Pen::default();
        p.text(name).bit(true).bs(0).bit(false);
        p
    }

    fn table(&mut self, kind: u16, handle: u64, rows: &[u64], ends: &[u64]) {
        let (mut what, mut links) = (Pen::default(), Pen::default());
        what.bl(rows.len() as u32);
        if handle == SIZES {
            // It counts more of them, which nobody has.
            what.rc(0);
        }
        rows.iter().for_each(|h| {
            links.handle(2, *h);
        });
        ends.iter().for_each(|h| {
            links.handle(3, *h);
        });
        self.put(kind, handle, 0, false, &what, &links);
    }

    fn names(&mut self, kind: u16, handle: u64, owner: u64, all: &[(&str, u64)], last: &[u64]) {
        let (mut what, mut links) = (Pen::default(), Pen::default());
        what.bl(all.len() as u32).bs(1).rc(0);
        for (name, h) in all {
            what.text(name.as_bytes());
            links.handle(2, *h);
        }
        for h in last {
            links.handle(5, *h);
        }
        self.put(kind, handle, owner, owner != 0, &what, &links);
    }

    /// Puts something drawn in the file.
    #[allow(clippy::too_many_arguments)]
    fn drawn(
        &mut self,
        kind: u16,
        handle: u64,
        space: Space,
        beside: [u64; 2],
        look: (u64, u16, bool),
        what: &Pen,
        own: &Pen,
    ) -> Option<()> {
        let mut all = Pen::default();
        all.bit(false).two(space.mode).bl(0).bit(false).bs(look.1);
        all.bd(1.0).two(0).two(0).bs((!look.2).into()).rc(29);
        all.join(what);
        let mut links = Pen::default();
        if space.mode == 0 {
            links.handle(4, space.owner);
        }
        links.handle(3, 0);
        for h in beside {
            links.handle(4, h);
        }
        links.handle(5, look.0).join(own);
        self.objects.push(object(kind, handle, &all, &links)?);
        Some(())
    }

    /// Everything in a block or space, and the first and last of it.
    fn all(&mut self, all: &[&Entity], space: Space) -> [u64; 2] {
        let mut made = Vec::new();
        for e in all {
            match self.raw(&e.shape) {
                Ok(r) if r.what.bad || r.parts.iter().any(|p| p.1.bad) => {
                    *self
                        .left
                        .entry("a number of it is none".into())
                        .or_default() += 1;
                }
                Ok(r) => made.push((*e, r, self.new_handle())),
                Err(why) => *self.left.entry(why.0).or_default() += 1,
            }
        }
        let at = |i: usize| made.get(i).map_or(0, |m| m.2);
        let ends = [at(0), made.last().map_or(0, |m| m.2)];
        for (i, (e, r, handle)) in made.iter().enumerate() {
            let layer = self.layers.get(e.layer).copied().unwrap_or(LAYER_0);
            let color = match e.color {
                Color::ByBlock => 0,
                Color::ByLayer => 256,
                Color::Rgb(c) => numbered(c),
            };
            let look = (layer, color, e.visible);
            let mut links = r.links.clone();
            if !r.parts.is_empty() {
                let all: Vec<u64> = r.parts.iter().map(|_| self.new_handle()).collect();
                let n = all.len() - 1;
                let of = Space {
                    mode: 0,
                    owner: *handle,
                };
                for (k, (kind, what)) in r.parts.iter().enumerate() {
                    let last = k == n;
                    let beside = [
                        if k > 0 && !last { all[k - 1] } else { 0 },
                        if k + 1 < n { all[k + 1] } else { 0 },
                    ];
                    self.drawn(*kind, all[k], of, beside, look, what, &Pen::default());
                }
                links.handle(4, all[0]).handle(4, all[n - 1]);
                links.handle(3, all[n]);
            }
            let beside = [if i > 0 { at(i - 1) } else { 0 }, at(i + 1)];
            self.drawn(r.kind, *handle, space, beside, look, &r.what, &links);
        }
        ends
    }

    fn block(&mut self, handle: u64, name: &[u8], base: V3, all: &[&Entity], mode: u8) {
        let space = Space {
            mode,
            owner: handle,
        };
        let (start, end) = (self.new_handle(), self.new_handle());
        let look = (LAYER_0, 256, true);
        let mut p = Pen::default();
        p.text(name);
        let none = Pen::default();
        self.drawn(4, start, space, [0; 2], look, &p, &none);
        self.drawn(5, end, space, [0; 2], look, &none, &none);
        let ends = self.all(all, space);
        let mut p = Self::row(name);
        p.bit(name.starts_with(b"*") && mode == 0);
        (0..4).for_each(|_| {
            p.bit(false);
        });
        p.bd3(base).text(b"").rc(0).text(b"").bl(0);
        let mut links = Pen::default();
        links.handle(5, 0).handle(3, start);
        links.handle(4, ends[0]).handle(4, ends[1]).handle(3, end);
        links.handle(
            5,
            match mode {
                2 => MODEL_LAYOUT,
                1 => PAPER_LAYOUT,
                _ => 0,
            },
        );
        self.put(49, handle, BLOCKS, false, &p, &links);
    }

    fn raw(&self, s: &Shape) -> Out<Raw> {
        let flat = || DwgError("its plane faces nowhere".into());
        let mut r = Raw::default();
        let p = &mut r.what;
        match s {
            Shape::Point(at) => {
                r.kind = 27;
                p.bd3(*at).bit(true).bit(true).bd(0.0);
            }
            Shape::Line(a, b) => {
                r.kind = 19;
                let level = a[2] == 0.0 && b[2] == 0.0;
                p.bit(level);
                for k in 0..if level { 2 } else { 3 } {
                    p.rd(a[k]).dd(b[k]);
                }
                p.bit(true).bit(true);
            }
            Shape::Ray { from, way, both } => {
                r.kind = if *both { 41 } else { 40 };
                p.bd3(*from).bd3(unit(*way).ok_or_else(flat)?);
            }
            Shape::Ellipse {
                center,
                major,
                minor,
                start,
                end,
            } => {
                let (x, y, less) = halves(*major, *minor);
                let (start, end) = (start - less, end - less);
                let up = unit(cross(x, y)).ok_or_else(flat)?;
                let whole = (end - start).abs() >= TAU - 1e-12;
                let (a, b) = (size(x), size(y));
                if (a - b).abs() <= 1e-12 * a {
                    let axes = plane(up)?;
                    let q = within(&axes, x);
                    let turn = q[1].atan2(q[0]);
                    r.kind = if whole { 18 } else { 17 };
                    p.bd3(within(&axes, *center)).bd(a).bit(true).up(up);
                    if !whole {
                        p.bd((start + turn).rem_euclid(TAU));
                        p.bd((end + turn).rem_euclid(TAU));
                    }
                } else {
                    r.kind = 35;
                    let start = if whole { 0.0 } else { start.rem_euclid(TAU) };
                    let end = if whole { TAU } else { end.rem_euclid(TAU) };
                    p.bd3(*center).bd3(x).bd3(up).bd(b / a).bd(start).bd(end);
                }
            }
            Shape::Polyline {
                points,
                bulges,
                up,
                closed,
            } => self.polyline(&mut r, points, bulges, *up, *closed)?,
            Shape::Spline {
                degree,
                knots,
                control,
                weights,
            } => {
                if knots.len() != control.len() + degree + 1
                    || !(weights.is_empty() || weights.len() == control.len())
                {
                    return fail("its knots are not as many as they have to be");
                }
                r.kind = 36;
                let weighted = !weights.is_empty();
                p.bl(1).bl(*degree as u32);
                p.bit(weighted).bit(false).bit(false).bd(1e-7).bd(1e-7);
                p.bl(knots.len() as u32).bl(control.len() as u32);
                p.bit(weighted);
                knots.iter().for_each(|k| {
                    p.bd(*k);
                });
                for (i, c) in control.iter().enumerate() {
                    p.bd3(*c);
                    if weighted {
                        p.bd(weights[i]);
                    }
                }
            }
            Shape::Face(all) => {
                if !matches!(all.len(), 3 | 4) {
                    return fail("a face has neither three corners nor four");
                }
                r.kind = 28;
                p.bit(true).bit(false);
                let c = all[0];
                p.rd(c[0]).rd(c[1]).rd(c[2]);
                for i in 1..4 {
                    let c = all[i.min(all.len() - 1)];
                    p.dd(c[0]).dd(c[1]).dd(c[2]);
                }
            }
            Shape::Mesh { points, faces } => mesh(&mut r, points, faces)?,
            Shape::Hatch {
                pattern,
                solid,
                outlines,
                lines,
            } => hatch(&mut r, pattern, *solid, outlines, lines)?,
            Shape::Text {
                text,
                at,
                height,
                along,
                up,
                align,
            } => {
                let none = || DwgError("a letter of a text is not in the format".into());
                let axes = plane(*up)?;
                r.links.handle(5, STYLE);
                if text.contains('\n') {
                    if align.1 == 0 {
                        return fail("text of several lines is placed by its base");
                    }
                    let mut all = String::new();
                    for c in text.chars() {
                        match c {
                            '\\' | '{' | '}' => all.extend(['\\', c]),
                            '\n' => all.push_str("\\P"),
                            c => all.push(c),
                        }
                    }
                    r.kind = 44;
                    p.bd3(*at).bd3(axes[2]).bd3(unit(*along).ok_or_else(flat)?);
                    let place = (3 - u16::from(align.1.min(3))) * 3 + u16::from(align.0.min(2));
                    p.bd(0.0).bd(*height).bs(place + 1).bs(1);
                    p.bd(0.0).bd(0.0).text(&western(&all).ok_or_else(none)?);
                    p.bs(1).bd(1.0).bit(false);
                } else {
                    r.kind = 1;
                    let (q, way) = (within(&axes, *at), within(&axes, *along));
                    let moved = *align != (0, 0);
                    // Its width, its slope and how it is made are the usual.
                    let same = 4 | 16 | 32;
                    let same = same | if moved { 0 } else { 2 | 64 | 128 };
                    p.rc(same).rd(q[2]).rd(q[0]).rd(q[1]);
                    if moved {
                        p.dd(q[0]).dd(q[1]);
                    }
                    p.up(axes[2]).bit(true).rd(way[1].atan2(way[0])).rd(*height);
                    p.text(&western(text).ok_or_else(none)?);
                    if moved {
                        p.bs(align.0.min(2).into()).bs(align.1.min(3).into());
                    }
                }
            }
            Shape::Insert {
                block,
                axes: [x, y, z],
                at,
                grid,
            } => self.insert(&mut r, *block, [*x, *y, *z], *at, *grid)?,
            Shape::Dimension { block, .. } => {
                // It is looked at as the block that it is drawn by: the file
                // would want the places that it measures between.
                let Some(b) = *block else {
                    return fail("a dimension without what it is drawn by");
                };
                let base = self.drawing.blocks.get(b).map_or([0.0; 3], |b| b.base);
                let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], Z];
                self.insert(&mut r, b, axes, base, (1, 1, [0.0; 2]))?;
            }
            Shape::Acis(data) => {
                let text = old_solid(data)?;
                r.kind = match text.windows(6).any(|w| w == b"double") {
                    true => 39,
                    false => 38,
                };
                p.bit(false).bit(true).bs(1);
                for part in text.chunks(4096) {
                    p.bl(part.len() as u32);
                    for c in part {
                        p.rc(if *c > 32 { 159u8.wrapping_sub(*c) } else { *c });
                    }
                }
                // No lines to draw it by, and no more of it.
                p.bl(0).bit(false).bit(true);
            }
        }
        Ok(r)
    }

    fn insert(
        &self,
        r: &mut Raw,
        block: usize,
        [x, y, z]: [V3; 3],
        at: V3,
        grid: (u16, u16, [f64; 2]),
    ) -> Out<()> {
        let Some(&to) = self.blocks.get(block) else {
            return fail("there is no such block");
        };
        let [a, b] = [x, y].map(size);
        let up = unit(cross(x, y));
        let Some(up) = up.filter(|up| {
            let off = dot(x, y).abs().max(size(cross(z, *up)) * a.max(b));
            off <= 1e-9 * (a * a + b * b).max(size(z) * a.max(b))
        }) else {
            return fail("a block is put in slanting or flat");
        };
        let axes = plane(up)?;
        let way = within(&axes, x);
        let several = (grid.0, grid.1) != (1, 1);
        r.kind = if several { 8 } else { 7 };
        let p = &mut r.what;
        p.bd3(within(&axes, at));
        p.two(0).rd(a).dd(b).dd(dot(z, up));
        p.bd(way[1].atan2(way[0]).rem_euclid(TAU))
            .bd3(up)
            .bit(false);
        if several {
            p.bs(grid.0).bs(grid.1).bd2(grid.2);
        }
        r.links.handle(5, to);
        Ok(())
    }

    fn polyline(
        &self,
        r: &mut Raw,
        points: &[V3],
        bulges: &[f64],
        up: V3,
        closed: bool,
    ) -> Out<()> {
        if points.len() < 2 {
            return fail("a line of less than two points");
        }
        let bent = bulges.iter().any(|b| *b != 0.0);
        let axes = plane(up)?;
        let all: Vec<V3> = points.iter().map(|p| within(&axes, *p)).collect();
        let far = points.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
        let level = all.iter().all(|p| (p[2] - all[0][2]).abs() <= 1e-12 * far);
        let p = &mut r.what;
        if level {
            r.kind = 77;
            let high = all[0][2] != 0.0;
            let tilted = axes[2] != Z;
            let flags = [(high, 8), (tilted, 1), (bent, 16), (closed, 512)];
            p.bs(flags.iter().filter(|f| f.0).map(|f| f.1).sum());
            if high {
                p.bd(all[0][2]);
            }
            if tilted {
                p.bd3(axes[2]);
            }
            p.bl(all.len() as u32);
            if bent {
                p.bl(all.len() as u32);
            }
            p.rd(all[0][0]).rd(all[0][1]);
            for q in &all[1..] {
                p.dd(q[0]).dd(q[1]);
            }
            if bent {
                for i in 0..all.len() {
                    p.bd(bulges.get(i).copied().unwrap_or(0.0));
                }
            }
            return Ok(());
        }
        if bent {
            return fail("a line with arcs in it is in no plane");
        }
        r.kind = 16;
        p.rc(0).rc(closed.into());
        for q in points {
            let mut p = Pen::default();
            p.rc(32).bd3(*q);
            r.parts.push((11, p));
        }
        r.parts.push((6, Pen::default()));
        Ok(())
    }
}

/// A solid as text of a kernel that the year 2000 knew.
fn old_solid(data: &[u8]) -> Out<Vec<u8>> {
    let first = data
        .split(|b| b.is_ascii_whitespace())
        .find(|w| !w.is_empty());
    let version = first
        .and_then(|w| std::str::from_utf8(w).ok())
        .and_then(|w| w.parse::<u32>().ok());
    if version.is_some_and(|v| (100..=400).contains(&v)) && data.is_ascii() {
        return Ok(data.to_vec());
    }
    #[cfg(feature = "sat")]
    {
        // Of a later one: read, and said again in the old way.
        const NEAR: f64 = 1e-3;
        let said = |e: crate::sat::SatError| DwgError(format!("a solid: {e}"));
        let m = crate::sat::read(data, NEAR).map_err(said)?;
        if let Some(s) = m.skipped.first() {
            return fail(format!("a solid: {} of it: {}", s.kind, s.why));
        }
        crate::sat::write(&m.bodies, NEAR)
            .map(String::into_bytes)
            .map_err(said)
    }
    #[cfg(not(feature = "sat"))]
    fail("a solid is of a kernel after the year 2000")
}

fn mesh(r: &mut Raw, points: &[V3], faces: &[Vec<usize>]) -> Out<()> {
    const MOST: usize = 32767;
    let mut all: Vec<[i16; 4]> = Vec::new();
    for f in faces {
        if f.len() < 3 || f.iter().any(|i| *i >= points.len().min(MOST)) {
            return fail("a mesh has a face of no points, or more than the format has room for");
        }
        // Cut into fours where it has more corners; the cuts are not seen.
        let mut i = 1;
        while i + 1 < f.len() {
            let n = (f.len() - i).min(3);
            let mut c = [0; 4];
            c[0] = (f[0] + 1) as i16;
            for k in 0..n {
                c[k + 1] = (f[i + k] + 1) as i16;
            }
            if i > 1 {
                c[0] = -c[0];
            }
            if i + n < f.len() {
                c[n] = -c[n];
            }
            all.push(c);
            i += n - 1;
        }
    }
    if points.is_empty() || all.is_empty() || all.len() > MOST {
        return fail("a mesh has no faces, or more than the format has room for");
    }
    r.kind = 29;
    r.what.bs(points.len() as u16).bs(all.len() as u16);
    for q in points {
        let mut p = Pen::default();
        p.rc(192).bd3(*q);
        r.parts.push((13, p));
    }
    for c in all {
        let mut p = Pen::default();
        c.iter().for_each(|i| {
            p.bs(*i as u16);
        });
        r.parts.push((14, p));
    }
    r.parts.push((6, Pen::default()));
    Ok(())
}

/// What is up from the plane that outlines are in.
fn up_of(outlines: &[Vec<Shape>]) -> Option<V3> {
    let all = || outlines.iter().flatten();
    let said = all().find_map(|s| match s {
        Shape::Polyline { up, .. } => unit(*up),
        _ => None,
    });
    let round = || {
        all().find_map(|s| match s {
            Shape::Ellipse { major, minor, .. } => unit(cross(*major, *minor)),
            _ => None,
        })
    };
    let straight = || {
        let p: Vec<V3> = (all().flat_map(|s| match s {
            Shape::Line(a, b) => vec![*a, *b],
            Shape::Spline { control, .. } => control.clone(),
            _ => Vec::new(),
        }))
        .collect();
        let sub = |a: V3, b: V3| [0, 1, 2].map(|k| a[k] - b[k]);
        let o = *p.first()?;
        let a = p.iter().map(|q| sub(*q, o));
        let a = a.max_by(|a, b| size(*a).total_cmp(&size(*b)))?;
        let n = p.iter().map(|q| cross(a, sub(*q, o)));
        unit(n.max_by(|a, b| size(*a).total_cmp(&size(*b)))?)
    };
    let up = said.or_else(round).or_else(straight)?;
    // Lines do not say which side is up.
    Some(if up[2] < 0.0 && said.is_none() {
        up.map(|x| 0.0 - x)
    } else {
        up
    })
}

fn hatch(
    r: &mut Raw,
    pattern: &str,
    solid: bool,
    outlines: &[Vec<Shape>],
    lines: &[HatchLine],
) -> Out<()> {
    let none = || DwgError("a hatch has no outline in a plane".into());
    if !solid && lines.is_empty() {
        return fail("a hatch does not say what its pattern is");
    }
    let axes = plane(up_of(outlines).ok_or_else(none)?)?;
    let mut high: Option<f64> = None;
    let mut far = false;
    let mut flat = |p: V3| {
        let q = within(&axes, p);
        let h = *high.get_or_insert(q[2]);
        far |= (q[2] - h).abs() > 1e-9 * (1.0 + size(p));
        [q[0], q[1]]
    };
    let way = |v: V3| {
        let q = within(&axes, v);
        [q[0], q[1]]
    };
    let mut body = Pen::default();
    for o in outlines {
        if let [Shape::Polyline {
            points,
            bulges,
            closed,
            ..
        }] = &o[..]
        {
            let bent = bulges.iter().any(|b| *b != 0.0);
            body.bl(1 | 2 | 16).bit(bent).bit(*closed);
            body.bl(points.len() as u32);
            for (i, q) in points.iter().enumerate() {
                body.rd2(flat(*q));
                if bent {
                    body.bd(bulges.get(i).copied().unwrap_or(0.0));
                }
            }
            body.bl(0);
            continue;
        }
        let mut n = 0;
        let mut p = Pen::default();
        for s in o {
            match s {
                Shape::Line(a, b) => {
                    p.rc(1).rd2(flat(*a)).rd2(flat(*b));
                    n += 1;
                }
                Shape::Polyline {
                    points,
                    bulges,
                    closed,
                    ..
                } => {
                    let sides = points.len().saturating_sub((!closed).into());
                    for i in 0..sides {
                        let (a, b) = (flat(points[i]), flat(points[(i + 1) % points.len()]));
                        let bulge = bulges.get(i).copied().unwrap_or(0.0);
                        n += 1;
                        if bulge == 0.0 {
                            p.rc(1).rd2(a).rd2(b);
                            continue;
                        }
                        // The middle is beside the chord.
                        let off = (1.0 - bulge * bulge) / (4.0 * bulge);
                        let d = [b[0] - a[0], b[1] - a[1]];
                        let c = [
                            (a[0] + b[0]) / 2.0 - d[1] * off,
                            (a[1] + b[1]) / 2.0 + d[0] * off,
                        ];
                        let turn = if bulge > 0.0 { 1.0 } else { -1.0 };
                        let angle =
                            |q: [f64; 2]| (turn * (q[1] - c[1]).atan2(q[0] - c[0])).rem_euclid(TAU);
                        p.rc(2).rd2(c).bd((a[0] - c[0]).hypot(a[1] - c[1]));
                        p.bd(angle(a)).bd(angle(b)).bit(turn > 0.0);
                    }
                }
                Shape::Ellipse {
                    center,
                    major,
                    minor,
                    start,
                    end,
                } => {
                    let (x, y, less) = halves(*major, *minor);
                    let (x, y, c) = (way(x), way(y), flat(*center));
                    let (a, b) = (x[0].hypot(x[1]), y[0].hypot(y[1]));
                    let left = x[0] * y[1] - x[1] * y[0] > 0.0;
                    let (mut start, mut end) = (start - less, end - less);
                    if (a - b).abs() <= 1e-12 * a {
                        let turn = x[1].atan2(x[0]) * if left { 1.0 } else { -1.0 };
                        (start, end) = (start + turn, end + turn);
                        p.rc(2).rd2(c).bd(a);
                    } else {
                        p.rc(3).rd2(c).rd2(x).bd(b / a);
                    }
                    p.bd(start).bd(end).bit(left);
                    n += 1;
                }
                Shape::Spline {
                    degree,
                    knots,
                    control,
                    weights,
                } => {
                    if !weights.is_empty() && weights.len() != control.len() {
                        return fail("its knots are not as many as they have to be");
                    }
                    p.rc(4).bl(*degree as u32);
                    p.bit(!weights.is_empty()).bit(false);
                    p.bl(knots.len() as u32).bl(control.len() as u32);
                    knots.iter().for_each(|k| {
                        p.bd(*k);
                    });
                    for (i, c) in control.iter().enumerate() {
                        p.rd2(flat(*c));
                        if let Some(w) = weights.get(i) {
                            p.bd(*w);
                        }
                    }
                    n += 1;
                }
                _ => return fail("an outline of a hatch is of nothing that bounds"),
            }
        }
        body.bl(1 | 16).bl(n).join(&p).bl(0);
    }
    if far {
        return Err(none());
    }
    let name = match pattern {
        "" if solid => "SOLID",
        "" => "USER",
        p => p,
    };
    let name = western(name).ok_or(DwgError("a letter of a text is not in the format".into()))?;
    r.kind = 78;
    let p = &mut r.what;
    p.bd(high.unwrap_or(0.0)).bd3(axes[2]).text(&name);
    p.bit(solid)
        .bit(false)
        .bl(outlines.len() as u32)
        .join(&body);
    p.bs(0).bs(if solid { 1 } else { 2 });
    if !solid {
        p.bd(0.0).bd(1.0).bit(false).bs(lines.len() as u16);
        for l in lines {
            p.bd(l.angle)
                .bd2(l.at)
                .bd2(l.step)
                .bs(l.dashes.len() as u16);
            l.dashes.iter().for_each(|d| {
                p.bd(*d);
            });
        }
    }
    p.bl(0);
    Ok(())
}

/// The sizes that dimensions are drawn by, from what goes before and after
/// them on: what a metric drawing has.
fn sizes(p: &mut Pen) {
    p.bd(1.0).bd(2.5).bd(0.625).bd(3.75).bd(1.25);
    (0..4).for_each(|_| {
        p.bd(0.0);
    });
    (0..6).for_each(|_| {
        p.bit(false);
    });
    p.bs(1).bs(8).bs(0);
    p.bd(2.5).bd(2.5).bd(0.0).bd(1.0 / 25.4).bd(1.0);
    p.bd(0.0).bd(1.0).bd(0.625).bd(0.0);
    p.bit(false)
        .bs(3)
        .bit(true)
        .bit(false)
        .bit(false)
        .bit(false);
    // Their colours, then how exact they are and how they are put.
    p.bs(0).bs(0).bs(0);
    for x in [0, 2, 2, 2, 3, 0, 0, 2, 44, 0, 0] {
        p.bs(x);
    }
    p.bit(false).bit(false).bs(0).bs(8).bs(0).bs(0).bit(false);
    p.bs(3);
}

/// A sheet, or what stands for the model as one.
fn layout(name: &str, order: u32, flags: u16, limits: [f64; 2]) -> Pen {
    let mut p = Pen::default();
    p.text(b"").text(b"").bs(flags);
    (0..6).for_each(|_| {
        p.bd(0.0);
    });
    p.text(b"").bd2([0.0; 2]).bs(0).bs(0).bs(5);
    p.bd2([0.0; 2]).bd2([0.0; 2]).text(b"");
    p.bd(1.0).bd(1.0).text(b"").bs(16).bd(1.0).bd2([0.0; 2]);
    p.text(name.as_bytes()).bl(order).bs(1).bd3([0.0; 3]);
    p.rd2([0.0; 2]).rd2(limits).bd3([0.0; 3]);
    p.bd3([1.0, 0.0, 0.0]).bd3([0.0, 1.0, 0.0]);
    p.bd(0.0).bs(0).bd3([0.0; 3]).bd3([0.0; 3]);
    p
}

impl Drawing {
    /// The drawing as a file of the 2000 format.
    ///
    /// That format has 255 colours, so each other one becomes the nearest of
    /// them. Dimensions become the blocks that they are drawn by, and all
    /// sheets one. What cannot be written is counted in [`Written::left`]: a
    /// solid of a later kernel without the `sat` feature, text of several
    /// lines that is placed by its base, and what has numbers that are none.
    ///
    /// It is an error where the file itself would not do: names that are empty
    /// or there twice, and blocks that hold themselves.
    ///
    /// ```
    /// use threers::loaders::dwg::{Color, Drawing, Entity, Layer, Shape};
    ///
    /// let wall = Shape::Line([0.0, 0.0, 0.0], [4000.0, 0.0, 0.0]);
    /// let drawing = Drawing {
    ///     layers: vec![Layer {
    ///         name: "Walls".into(),
    ///         color: [255, 0, 0],
    ///         visible: true,
    ///     }],
    ///     entities: vec![Entity {
    ///         handle: 0,
    ///         layer: 0,
    ///         color: Color::ByLayer,
    ///         visible: true,
    ///         shape: wall.clone(),
    ///     }],
    ///     ..Default::default()
    /// };
    /// let file = drawing.write()?;
    /// assert!(file.left.is_empty());
    /// let again = Drawing::parse(&file.data)?;
    /// assert_eq!(again.entities[0].shape, wall);
    /// # Ok::<(), threers::loaders::dwg::DwgError>(())
    /// ```
    pub fn write(&self) -> Result<Written, DwgError> {
        self.no_rings()?;
        let mut w = Writer {
            drawing: self,
            objects: Vec::new(),
            next: FREE,
            layers: Vec::new(),
            blocks: Vec::new(),
            left: BTreeMap::new(),
        };
        let name = |s: &str, seen: &mut HashSet<String>| -> Out<Vec<u8>> {
            let bytes = western(s).filter(|b| !b.is_empty());
            let bytes = bytes.ok_or(DwgError(format!("{s:?} is no name")))?;
            match seen.insert(s.to_lowercase()) {
                true => Ok(bytes),
                false => fail(format!("there are two of the name {s:?}")),
            }
        };
        let mut seen = HashSet::new();
        let mut rows = vec![LAYER_0];
        let usual = Layer {
            name: "0".into(),
            color: [255; 3],
            visible: true,
        };
        let has = self.layers.iter().any(|l| l.name == "0");
        let own = self.layers.iter().map(|l| (l, true));
        for (l, counts) in own.chain((!has).then_some((&usual, false))) {
            let handle = if l.name == "0" {
                LAYER_0
            } else {
                rows.push(w.next);
                w.new_handle()
            };
            if counts {
                w.layers.push(handle);
            }
            let mut p = Writer::row(&name(&l.name, &mut seen)?);
            // As wide as usual, and plotted.
            p.bs(0x3f0 | u16::from(!l.visible) << 1);
            p.bs(numbered(l.color));
            let mut links = Pen::default();
            links.handle(5, 0).handle(5, NORMAL).handle(5, WHOLE_LINE);
            w.put(51, handle, LAYERS, false, &p, &links);
        }
        w.table(50, LAYERS, &rows, &[]);
        let space = |b: &Block| {
            let s = b.name.to_lowercase();
            match () {
                _ if s == "*model_space" => MODEL,
                _ if s.starts_with("*paper_space") => PAPER,
                _ => 0,
            }
        };
        let mut rows = Vec::new();
        for b in &self.blocks {
            let handle = match space(b) {
                0 => {
                    rows.push(w.next);
                    w.new_handle()
                }
                h => h,
            };
            w.blocks.push(handle);
        }
        let mut seen = HashSet::new();
        for (b, handle) in self.blocks.iter().zip(w.blocks.clone()) {
            if space(b) != 0 {
                continue;
            }
            let mut called = b.name.clone();
            // Those without a name of their own may be called the same.
            let mut n = 0;
            while called.starts_with('*') && seen.contains(&called.to_lowercase()) {
                n += 1;
                called = format!("{}{n}", b.name);
            }
            let all: Vec<&Entity> = b.entities.iter().collect();
            w.block(handle, &name(&called, &mut seen)?, b.base, &all, 0);
        }
        w.table(48, BLOCKS, &rows, &[MODEL, PAPER]);
        for (handle, called, own, mode) in [
            (MODEL, "*Model_Space", &self.entities, 2),
            (PAPER, "*Paper_Space", &self.paper, 1),
        ] {
            let more = self.blocks.iter().filter(|b| space(b) == handle);
            let all: Vec<&Entity> = own.iter().chain(more.flat_map(|b| &b.entities)).collect();
            w.block(handle, called.as_bytes(), [0.0; 3], &all, mode);
        }
        w.fixed(self.ends());
        let Writer {
            mut objects,
            next,
            left,
            ..
        } = w;
        objects.sort_by_key(|o| o.handle);
        Ok(Written {
            data: file(&objects, next, self.ends())?,
            left,
        })
    }

    /// The corners of what is drawn in the model.
    fn ends(&self) -> Option<[V3; 2]> {
        let strokes = self.strokes(1.0);
        let mut all = strokes.iter().flat_map(|s| &s.points);
        let first = *all.next()?;
        let grown = all.fold([first; 2], |[a, b], p| {
            [
                [0, 1, 2].map(|k| a[k].min(p[k])),
                [0, 1, 2].map(|k| b[k].max(p[k])),
            ]
        });
        grown
            .iter()
            .flatten()
            .all(|x| x.is_finite())
            .then_some(grown)
    }

    fn no_rings(&self) -> Out<()> {
        // 1 while what is in it is looked at, 2 after.
        fn look(d: &Drawing, b: usize, state: &mut HashMap<usize, u8>) -> bool {
            match state.get(&b) {
                Some(1) => return false,
                Some(_) => return true,
                None => state.insert(b, 1),
            };
            let all = d.blocks.get(b).map_or(&[][..], |b| &b.entities);
            let fine = all.iter().all(|e| match e.shape {
                Shape::Insert { block, .. } => look(d, block, state),
                Shape::Dimension { block, .. } => block.is_none_or(|b| look(d, b, state)),
                _ => true,
            });
            state.insert(b, 2);
            fine
        }
        let mut state = HashMap::new();
        for (i, b) in self.blocks.iter().enumerate() {
            if !look(self, i, &mut state) {
                return fail(format!("the block {:?} holds itself", b.name));
            }
        }
        Ok(())
    }
}

impl Writer<'_> {
    /// What is in every file.
    fn fixed(&mut self, ends: Option<[V3; 2]>) {
        let none = Pen::default();
        self.table(52, STYLES, &[STYLE], &[]);
        self.table(56, LINES, &[WHOLE_LINE], &[BY_BLOCK, BY_LAYER]);
        self.table(60, VIEWS, &[], &[]);
        self.table(62, PLANES, &[], &[]);
        self.table(64, PORTS, &[PORT], &[]);
        self.table(66, APPS, &[APP], &[]);
        self.table(68, SIZES, &[SIZE], &[]);
        self.table(70, HEADERS, &[], &[]);
        let sub = [
            ("ACAD_GROUP", GROUPS),
            ("ACAD_LAYOUT", LAYOUTS),
            ("ACAD_MLINESTYLE", DOUBLES),
            ("ACAD_PLOTSETTINGS", SETUPS),
            ("ACAD_PLOTSTYLENAME", PLOTS),
        ];
        self.names(42, NAMED, 0, &sub, &[]);
        self.names(42, GROUPS, NAMED, &[], &[]);
        self.names(42, SETUPS, NAMED, &[], &[]);
        self.names(42, DOUBLES, NAMED, &[("Standard", DOUBLE)], &[]);
        let sheets = [("Layout1", PAPER_LAYOUT), ("Model", MODEL_LAYOUT)];
        self.names(42, LAYOUTS, NAMED, &sheets, &[]);
        self.names(500, PLOTS, NAMED, &[("Normal", NORMAL)], &[NORMAL]);
        self.put(501, NORMAL, PLOTS, true, &none, &none);
        let mut free = Pen::default();
        free.handle(5, 0);

        let mut p = Self::row(b"Standard");
        p.bit(false)
            .bit(false)
            .bd(0.0)
            .bd(1.0)
            .bd(0.0)
            .rc(0)
            .bd(2.5);
        p.text(b"txt").text(b"");
        self.put(53, STYLE, STYLES, false, &p, &free);

        let mut p = Self::row(b"ACAD");
        p.rc(0);
        self.put(67, APP, APPS, false, &p, &free);

        for (h, name, about) in [
            (BY_BLOCK, "ByBlock", ""),
            (BY_LAYER, "ByLayer", ""),
            (WHOLE_LINE, "Continuous", "Solid line"),
        ] {
            let mut p = Self::row(name.as_bytes());
            p.text(about.as_bytes()).bd(0.0).rc(b'A').rc(0);
            p.bytes(&[0; 256]);
            self.put(57, h, LINES, false, &p, &free);
        }

        let mut p = Pen::default();
        p.text(b"STANDARD").text(b"").bs(0).bs(256);
        p.bd(FRAC_PI_2).bd(FRAC_PI_2).rc(2);
        for off in [0.5, -0.5] {
            p.bd(off).bs(256).bs(0x7fff);
        }
        self.put(73, DOUBLE, DOUBLES, true, &p, &none);

        let mut p = Self::row(b"ISO-25");
        p.text(b"").text(b"");
        sizes(&mut p);
        p.bs(-2i16 as u16).bs(-2i16 as u16).bit(false);
        let mut links = Pen::default();
        links.handle(5, 0).handle(5, STYLE);
        (0..4).for_each(|_| {
            links.handle(5, 0);
        });
        self.put(69, SIZE, SIZES, false, &p, &links);

        for (h, name, order, flags, of) in [
            (MODEL_LAYOUT, "Model", 0, 1712, MODEL),
            (PAPER_LAYOUT, "Layout1", 1, 688, PAPER),
        ] {
            let p = layout(name, order, flags, [420.0, 297.0]);
            let mut links = Pen::default();
            links.handle(4, of).handle(4, 0).handle(5, 0).handle(5, 0);
            self.put(502, h, LAYOUTS, true, &p, &links);
        }

        // A look at all of it.
        let [a, b] = ends.unwrap_or([[0.0; 3], [420.0, 297.0, 0.0]]);
        let wide = (b[0] - a[0]).max(1e-6) * 1.05;
        let high = ((b[1] - a[1]) * 1.05).max(wide / 2.0);
        let mut p = Self::row(b"*Active");
        p.bd(high).bd(high * 2.0);
        p.rd2([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
        p.bd3([0.0; 3]).bd3(Z).bd(0.0).bd(50.0).bd(0.0).bd(0.0);
        p.bit(false).bit(false).bit(false).bit(true).rc(0);
        p.rd2([0.0; 2]).rd2([1.0; 2]).bit(false).bs(1000).bit(true);
        p.bit(true).bit(true).bit(false).rd2([10.0; 2]);
        p.bit(false).bit(false).bs(0).bd(0.0);
        p.rd2([0.0; 2]).rd2([10.0; 2]).bit(false).bit(true);
        p.bd3([0.0; 3]).bd3([1.0, 0.0, 0.0]).bd3([0.0, 1.0, 0.0]);
        p.bd(0.0).bs(0);
        let mut links = Pen::default();
        links.handle(5, 0).handle(5, 0).handle(5, 0);
        self.put(65, PORT, PORTS, false, &p, &links);
    }
}

/// The settings of the drawing.
fn settings(next: u64, ends: Option<[V3; 2]>) -> Pen {
    // At no time: a file made twice is the same twice.
    const DAY: u32 = 2_451_545;
    let mut p = Pen::default();
    p.bd(412_148_564_080.0).bd(1.0).bd(1.0).bd(1.0);
    for _ in 0..4 {
        p.text(b"");
    }
    p.bl(24).bl(0).handle(5, 0);
    // DIMASO to PELLIPSE.
    for on in [1, 1, 0, 0, 1, 1, 0, 1, 0, 1, 0, 0, 0, 0, 1, 1, 0, 1, 0, 0u8] {
        p.bit(on == 1);
    }
    // PROXYGRAPHICS to PDMODE, USERI1 to 5, SPLINESEGS to TEXTQLTY.
    for x in [1, 3020, 2, 4, 0, 0, 1, 0] {
        p.bs(x);
    }
    for x in [0, 0, 0, 0, 0, 8, 6, 6, 6, 6, 6, 6, 3, 70, 0, 64, 4, 0, 50] {
        p.bs(x);
    }
    // LTSCALE to CELTSCALE.
    for x in [
        1.0, 2.5, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.5, 20.0, 1.0,
    ] {
        p.bd(x);
    }
    p.text(b".").bl(DAY).bl(0).bl(DAY).bl(0);
    p.bl(0).bl(0).bl(0).bl(0).bs(256).handle(0, next);
    for h in [LAYER_0, STYLE, BY_LAYER, SIZE, DOUBLE] {
        p.handle(5, h);
    }
    p.bd(0.0);
    let limits = [420.0, 297.0];
    let [a, b] = ends.unwrap_or([[1e20; 3], [-1e20; 3]]);
    for [a, b] in [[[0.0; 3]; 2], [a, b]] {
        p.bd3([0.0; 3]).bd3(a).bd3(b).rd2([0.0; 2]).rd2(limits);
        p.bd(0.0).bd3([0.0; 3]);
        p.bd3([1.0, 0.0, 0.0]).bd3([0.0, 1.0, 0.0]);
        p.handle(5, 0).handle(5, 0).bs(0).handle(5, 0);
        for _ in 0..6 {
            p.bd3([0.0; 3]);
        }
    }
    p.text(b"").text(b"");
    sizes(&mut p);
    p.handle(5, STYLE);
    for _ in 0..4 {
        p.handle(5, 0);
    }
    p.bs(-2i16 as u16).bs(-2i16 as u16);
    for h in [
        BLOCKS, LAYERS, STYLES, LINES, VIEWS, PLANES, PORTS, APPS, SIZES, HEADERS,
    ] {
        p.handle(3, h);
    }
    p.handle(5, GROUPS).handle(5, DOUBLES).handle(3, NAMED);
    p.bs(1).bs(70).text(b"").text(b"");
    p.handle(5, LAYOUTS).handle(5, SETUPS).handle(5, PLOTS);
    // In no unit: a drawing does not say its own.
    p.bl(10781).bs(0).bs(0);
    p.text(b"{00000000-0000-0000-0000-000000000000}");
    p.text(b"{00000000-0000-0000-0000-000000000000}");
    for h in [PAPER, MODEL, BY_LAYER, BY_BLOCK, WHOLE_LINE] {
        p.handle(5, h);
    }
    p.bs(0).bs(0).bs(0).bs(0);
    p
}

/// All of it, one after the other.
fn file(objects: &[Object], next: u64, ends: Option<[V3; 2]>) -> Out<Vec<u8>> {
    const FIRST: [u8; 16] = [
        0x95, 0xa0, 0x4e, 0x28, 0x99, 0x82, 0x1a, 0xe5, 0x5e, 0x41, 0xe0, 0x5f, 0x9d, 0x3a, 0x4d,
        0x00,
    ];
    const SETTINGS: [u8; 16] = [
        0xcf, 0x7b, 0x1f, 0x23, 0xfd, 0xde, 0x38, 0xa9, 0x5f, 0x7c, 0x68, 0xb8, 0x4e, 0x6d, 0x33,
        0x5f,
    ];
    const CLASSES: [u8; 16] = [
        0x8d, 0xa1, 0xc4, 0xb8, 0xc4, 0xa9, 0xf8, 0xc5, 0xc0, 0xdc, 0xf4, 0x5f, 0xe7, 0xcf, 0xb6,
        0x8a,
    ];
    const PICTURE: [u8; 16] = [
        0x1f, 0x25, 0x6d, 0x07, 0xd4, 0x36, 0x28, 0x28, 0x9d, 0x57, 0xca, 0x3f, 0x9d, 0x44, 0x10,
        0x2b,
    ];
    const AGAIN: [u8; 16] = [
        0xd4, 0x7b, 0x21, 0xce, 0x28, 0x93, 0x9f, 0xbf, 0x53, 0x24, 0x40, 0x09, 0x12, 0x3c, 0xaa,
        0x01,
    ];
    const PARTS: usize = 5;
    let mut out = b"AC1015\0\0\0\0\0\x0f\x01".to_vec();
    let picture = 0x19 + 9 * PARTS + 2 + 16;
    out.extend((picture as u32).to_le_bytes());
    out.extend([25, 0, 30, 0]);
    out.extend((PARTS as u32).to_le_bytes());
    out.resize(picture, 0);
    // No picture of it.
    out.extend(PICTURE);
    out.extend([1, 0, 0, 0, 0]);
    out.extend(PICTURE.map(|b| !b));
    let measure = (out.len(), 4);
    // Metric.
    out.extend([0, 0, 1, 0]);

    let s = framed(SETTINGS, &settings(next, ends).data);
    let head = (out.len(), s.len());
    out.extend(s);
    let mut p = Pen::default();
    for (i, (dxf, own)) in [
        ("ACDBDICTIONARYWDFLT", "AcDbDictionaryWithDefault"),
        ("ACDBPLACEHOLDER", "AcDbPlaceHolder"),
        ("LAYOUT", "AcDbLayout"),
    ]
    .into_iter()
    .enumerate()
    {
        p.bs(500 + i as u16).bs(0).text(b"ObjectDBX Classes");
        p.text(own.as_bytes()).text(dxf.as_bytes());
        p.bit(false).bs(0x1f3);
    }
    let s = framed(CLASSES, &p.data);
    let classes = (out.len(), s.len());
    out.extend(s);

    let mut map = Vec::new();
    let mut part: Vec<u8> = vec![0, 0];
    let (mut last, mut place) = (0u64, 0i64);
    let end = |part: &mut Vec<u8>, map: &mut Vec<u8>| {
        let n = part.len() as u16;
        part[..2].copy_from_slice(&n.to_be_bytes());
        map.extend(&*part);
        map.extend(check(0xc0c1, part).to_be_bytes());
        part.truncate(2);
    };
    for o in objects {
        if part.len() > 2000 {
            end(&mut part, &mut map);
            (last, place) = (0, 0);
        }
        let at = out.len() as i64;
        let (mut by, mut off) = (o.handle - last, at - place);
        while by > 0x7f {
            part.push(by as u8 | 0x80);
            by >>= 7;
        }
        part.push(by as u8);
        while off > 0x3f {
            part.push(off as u8 | 0x80);
            off >>= 7;
        }
        part.push(off as u8);
        (last, place) = (o.handle, at);
        out.extend(&o.data);
    }
    end(&mut part, &mut map);
    end(&mut part, &mut map);
    let map_at = (out.len(), map.len());
    out.extend(map);

    let parts = [head, classes, map_at, (0, 0), measure];
    let again = out.len();
    if again > 1 << 30 {
        return fail("it is more than the format has room for");
    }
    // The same at the end, should the start be lost.
    let mut p = Pen::default();
    p.bl(again as u32).bytes(&out[..12]);
    p.rc(1).bs(25).bytes(&[30, 0]).bs(PARTS as u16);
    for (i, (at, n)) in parts.iter().enumerate() {
        p.rc(i as u8).bl(*at as u32).bl(*n as u32);
    }
    let roots = [
        next, BLOCKS, LAYERS, STYLES, LINES, VIEWS, PLANES, PORTS, APPS, SIZES, HEADERS, NAMED,
        DOUBLES, GROUPS,
    ];
    p.bs(roots.len() as u16);
    for (i, h) in roots.iter().enumerate() {
        let skip = h.leading_zeros() as usize / 8;
        p.rc((8 - skip) as u8).rc(i as u8);
        p.bytes(&h.to_be_bytes()[skip..]);
    }
    let size = (4 + p.data.len() + 2 + 8) as u32;
    let mut s = size.to_le_bytes().to_vec();
    s.extend(p.data);
    s.extend(check(0xc0c1, &s).to_le_bytes());
    s.extend([0; 8]);
    out.extend(AGAIN);
    out.extend(s);
    out.extend(AGAIN.map(|b| !b));

    for (i, (at, n)) in parts.iter().enumerate() {
        let r = 0x19 + 9 * i;
        out[r] = i as u8;
        out[r + 1..r + 5].copy_from_slice(&(*at as u32).to_le_bytes());
        out[r + 5..r + 9].copy_from_slice(&(*n as u32).to_le_bytes());
    }
    let r = 0x19 + 9 * PARTS;
    let sum = check(0, &out[..r]) ^ 0x3cc4;
    out[r..r + 2].copy_from_slice(&sum.to_le_bytes());
    out[r + 2..r + 18].copy_from_slice(&FIRST);
    Ok(out)
}
