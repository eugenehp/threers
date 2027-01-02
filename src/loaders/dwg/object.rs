//! The objects of a file: what is drawn, and the layers and blocks it is in.

use super::bits::{Bits, Handle};
use super::pages::Sections;
use super::{fail, indexed, Block, Color, Drawing, DwgError, Entity, HatchLine, Layer, Shape};
use std::collections::{BTreeMap, HashMap};

type Out<T> = Result<T, DwgError>;
type V3 = [f64; 3];

/// One object: its numbers, its texts where they are apart, its pointers.
struct Object<'a> {
    kind: u16,
    handle: u64,
    data: Bits<'a>,
    texts: Option<Bits<'a>>,
    handles: Bits<'a>,
    year: u16,
}

/// An entity before its layer and block are known.
struct Loose {
    layer: u64,
    color: Color,
    visible: bool,
    /// 0 for the block or entity `owner`, 1 for paper and 2 for the model.
    space: u8,
    owner: u64,
    what: What,
}

enum What {
    Shape(Shape),
    /// To the block by its handle.
    Insert {
        block: u64,
        axes: [V3; 3],
        at: V3,
        grid: (u16, u16, [f64; 2]),
    },
    Dimension {
        block: u64,
        text: String,
        size: f64,
    },
    /// Its points come after it, as entities of their own.
    Poly {
        up: V3,
        closed: bool,
    },
    /// As many points each way, and whether it closes.
    Grid {
        size: [usize; 2],
        closed: [bool; 2],
    },
    Faces,
    Vertex {
        at: V3,
        bulge: f64,
        skip: bool,
    },
    Corners([i16; 4]),
    /// Text of an insert, in the space that the insert is in.
    Attribute(Shape),
    /// A solid kept apart, and its kind.
    Apart(&'static str),
    Nothing,
}

/// The layer, block or entity of an object.
enum Made {
    Layer(Layer),
    Block(Block),
    Entity(Loose),
    Other,
}

pub(super) fn drawing(year: u16, s: &Sections) -> Out<Drawing> {
    let mut out = Drawing {
        version: year,
        ..Default::default()
    };
    let classes = classes(year, &s.classes);
    let mut loose: BTreeMap<u64, Loose> = BTreeMap::new();
    let (mut layers, mut blocks) = (HashMap::new(), HashMap::new());
    for &(handle, at) in &s.map {
        let (kind, made) = match object(year, &s.objects, at) {
            Ok(o) => (o.kind, read(o)),
            Err(e) => (0, Err(e)),
        };
        match made {
            Ok(Made::Layer(l)) => {
                layers.insert(handle, out.layers.len());
                out.layers.push(l);
            }
            Ok(Made::Block(b)) => {
                blocks.insert(handle, out.blocks.len());
                out.blocks.push(b);
            }
            Ok(Made::Entity(e)) => {
                if matches!(e.what, What::Nothing) {
                    let name = name(kind, &classes);
                    *out.skipped.entry(name).or_default() += 1;
                } else {
                    loose.insert(handle, e);
                }
            }
            Ok(Made::Other) => {
                if let Some(n) = classes.get(&kind).filter(|c| c.1) {
                    *out.skipped.entry(n.0.clone()).or_default() += 1;
                }
            }
            Err(e) => {
                let name = format!("{}: {e}", name(kind, &classes));
                *out.skipped.entry(name).or_default() += 1;
            }
        }
    }
    if out.layers.is_empty() {
        out.layers.push(Layer {
            name: "0".into(),
            color: [255; 3],
            visible: true,
        });
    }
    // Points after the entity that they are of.
    let mut parts: HashMap<u64, Vec<u64>> = HashMap::new();
    for (h, e) in &loose {
        if matches!(e.what, What::Vertex { .. } | What::Corners(_)) {
            parts.entry(e.owner).or_default().push(*h);
        }
    }
    let solids = apart(&s.solids);
    for (&handle, e) in &loose {
        let none = Vec::new();
        let own = || (parts.get(&handle).unwrap_or(&none).iter()).map(|h| &loose[h].what);
        let points = || {
            own().filter_map(|w| match w {
                What::Vertex { at, bulge, skip } if !skip => Some((*at, *bulge)),
                _ => None,
            })
        };
        let (mut space, mut owner) = (e.space, e.owner);
        let shape = match &e.what {
            What::Shape(s) => s.clone(),
            What::Insert {
                block,
                axes,
                at,
                grid,
            } => match blocks.get(block) {
                Some(&block) => Shape::Insert {
                    block,
                    axes: *axes,
                    at: *at,
                    grid: *grid,
                },
                None => continue,
            },
            What::Dimension { block, text, size } => Shape::Dimension {
                block: blocks.get(block).copied(),
                text: text.clone(),
                size: *size,
            },
            What::Poly { up, closed } => {
                let (points, mut bulges): (Vec<V3>, Vec<f64>) = points().unzip();
                if bulges.iter().all(|b| *b == 0.0) {
                    bulges.clear();
                }
                Shape::Polyline {
                    points,
                    bulges,
                    up: *up,
                    closed: *closed,
                }
            }
            What::Grid { size, closed } => grid(points().map(|p| p.0).collect(), *size, *closed),
            What::Faces => {
                let points: Vec<V3> = points().map(|p| p.0).collect();
                let faces = own().filter_map(|w| match w {
                    What::Corners(c) => Some(
                        (c.iter().filter(|i| **i != 0))
                            .map(|i| usize::from(i.unsigned_abs()) - 1)
                            .filter(|i| *i < points.len())
                            .collect::<Vec<_>>(),
                    ),
                    _ => None,
                });
                let faces = faces.filter(|f| f.len() > 2).collect();
                Shape::Mesh { points, faces }
            }
            What::Attribute(s) => {
                let Some(of) = loose.get(&e.owner) else {
                    continue;
                };
                (space, owner) = (of.space, of.owner);
                s.clone()
            }
            What::Apart(name) => match solids.get(&handle) {
                Some(s) => Shape::Acis(s.clone()),
                None => {
                    let name = format!("{name}: its data is not with the others");
                    *out.skipped.entry(name).or_default() += 1;
                    continue;
                }
            },
            What::Vertex { .. } | What::Corners(_) | What::Nothing => continue,
        };
        let made = Entity {
            handle,
            layer: layers.get(&e.layer).copied().unwrap_or(0),
            color: e.color,
            visible: e.visible,
            shape,
        };
        match space {
            2 => out.entities.push(made),
            1 => out.paper.push(made),
            _ => {
                if let Some(&b) = blocks.get(&owner) {
                    out.blocks[b].entities.push(made);
                }
            }
        }
    }
    Ok(out)
}

/// What a file says about each kind of object that is no standard one: its
/// name, and whether it is drawn.
fn classes(year: u16, data: &[u8]) -> HashMap<u16, (String, bool)> {
    let mut out = HashMap::new();
    let mut go = || -> Out<()> {
        let mut b = Bits::new(data);
        b.at = 128;
        let size = b.rl()? as usize;
        // Some of the later ones have the size in eight bytes.
        if year >= 2018 || (year >= 2010 && data.get(20..24) == Some(&[0; 4])) {
            b.rl()?;
        }
        let mut texts = None;
        let mut end = b.at + size * 8;
        if year >= 2007 {
            let from = b.at;
            end = from + b.rl()? as usize;
            texts = strings(data, end);
            end = texts.as_ref().map_or(end, |t| t.at);
        }
        if year >= 2004 {
            b.bs()?;
            b.rs()?;
            b.bit()?;
        }
        end = end.min(b.end);
        while b.at + 20 < end {
            let number = b.bs()?;
            b.bs()?;
            let mut text = || match &mut texts {
                Some(t) => t.text(true),
                None => b.text(false),
            };
            let (_, _, name) = (text()?, text()?, text()?);
            b.bit()?;
            let drawn = b.bs()? == 0x1f2;
            if year >= 2004 {
                for _ in 0..5 {
                    b.bl()?;
                }
            }
            if number >= 500 {
                out.insert(number, (name, drawn));
            }
        }
        Ok(())
    };
    // Only for the names of what is left out: what was read by then will do.
    let _ = go();
    out
}

fn name(kind: u16, classes: &HashMap<u16, (String, bool)>) -> String {
    let known = match kind {
        1 => "TEXT",
        2 => "ATTRIB",
        3 => "ATTDEF",
        7 | 8 => "INSERT",
        10..=14 => "VERTEX",
        15 | 16 | 29 | 30 => "POLYLINE",
        17 => "ARC",
        18 => "CIRCLE",
        19 => "LINE",
        20..=26 => "DIMENSION",
        27 => "POINT",
        28 => "3DFACE",
        31 => "SOLID",
        32 => "TRACE",
        33 => "SHAPE",
        34 => "VIEWPORT",
        35 => "ELLIPSE",
        36 => "SPLINE",
        37 => "REGION",
        38 => "3DSOLID",
        39 => "BODY",
        40 => "RAY",
        41 => "XLINE",
        43 | 74 => "OLEFRAME",
        44 => "MTEXT",
        45 => "LEADER",
        46 => "TOLERANCE",
        47 => "MLINE",
        49 => "BLOCK",
        51 => "LAYER",
        77 => "LWPOLYLINE",
        78 => "HATCH",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    match classes.get(&kind) {
        Some(c) => c.0.clone(),
        None => format!("object {kind}"),
    }
}

/// Where an object's texts are, in data that ends at a bit.
fn strings(data: &[u8], end: usize) -> Option<Bits<'_>> {
    let mut b = Bits::new(data);
    b.at = end.checked_sub(1)?;
    if !b.bit().ok()? {
        return None;
    }
    let mut at = end.checked_sub(17)?;
    b.at = at;
    let mut size = usize::from(b.rs().ok()?);
    if size & 0x8000 != 0 {
        at = at.checked_sub(16)?;
        b.at = at;
        size = size & 0x7fff | usize::from(b.rs().ok()?) << 15;
    }
    b.at = at.checked_sub(size)?;
    b.end = at;
    Some(b)
}

fn object(year: u16, data: &[u8], at: usize) -> Out<Object<'_>> {
    let Some(rest) = data.get(at..) else {
        return fail("it is past the end of the file");
    };
    let mut b = Bits::new(rest);
    let size = b.ms()?;
    let (mut apart, mut texts) = (0, None);
    if year >= 2010 {
        apart = b.mc(false)? as usize;
    }
    let from = b.at / 8;
    let Some(rest) = rest.get(from..from + size) else {
        return fail("it is past the end of the file");
    };
    let mut b = Bits::new(rest);
    let mut handles = b.clone();
    let kind = if year >= 2010 {
        handles.at = b
            .end
            .checked_sub(apart)
            .ok_or(DwgError("it is cut short".into()))?;
        texts = strings(rest, handles.at);
        match b.two()? {
            0 => u16::from(b.byte()?),
            1 => u16::from(b.byte()?) + 0x1f0,
            _ => b.rs()?,
        }
    } else {
        let kind = b.bs()?;
        handles.at = b.rl()? as usize;
        if year >= 2007 {
            texts = strings(rest, handles.at);
        }
        kind
    };
    b.end = handles.at.min(b.end);
    let handle = b.handle()?.value;
    // What programs have added.
    loop {
        let n = usize::from(b.bs()?);
        if n == 0 {
            break;
        }
        b.handle()?;
        b.at += b.fits(n, 8)? * 8;
    }
    Ok(Object {
        kind,
        handle,
        data: b,
        texts,
        handles,
        year,
    })
}

/// What an entity says before what it is.
struct Common {
    mode: u8,
    reactors: usize,
    no_extra: bool,
    no_links: bool,
    color: Color,
    book: bool,
    line_type: bool,
    plot: bool,
    material: bool,
    styles: usize,
    visible: bool,
}

impl Object<'_> {
    fn text(&mut self) -> Out<String> {
        if self.year >= 2007 {
            return match &mut self.texts {
                Some(t) => t.text(true),
                None => Ok(String::new()),
            };
        }
        self.data.text(false)
    }

    fn pointer(&mut self) -> Out<u64> {
        let own = self.handle;
        self.handles.handle().map(|h: Handle| h.from(own))
    }

    fn common(&mut self) -> Out<Common> {
        let year = self.year;
        let b = &mut self.data;
        if b.bit()? {
            // A picture of it, for programs that do not know it.
            let n = if year >= 2010 {
                b.bll()? as usize
            } else {
                b.rl()? as usize
            };
            b.at += b.fits(n, 8)? * 8;
        }
        let mode = b.two()?;
        let reactors = b.bl()? as usize;
        let no_extra = year >= 2004 && b.bit()?;
        if year >= 2013 {
            b.bit()?;
        }
        let no_links = year >= 2004 || b.bit()?;
        let raw = b.bs()?;
        let mut color = match raw & 0x1ff {
            0 => Color::ByBlock,
            i @ 1..=255 => Color::Rgb(indexed(i as u8)),
            _ => Color::ByLayer,
        };
        let book = year >= 2004 && raw & 0x4000 != 0;
        if year >= 2004 {
            if raw & 0x8000 != 0 {
                let [b, g, r, _] = b.bytes()?;
                color = Color::Rgb([r, g, b]);
            }
            if raw & 0x2000 != 0 {
                b.bl()?;
            }
        }
        b.bd()?;
        let line_type = b.two()? == 3;
        let plot = b.two()? == 3;
        let (mut material, mut styles) = (false, 0);
        if year >= 2007 {
            material = b.two()? == 3;
            b.byte()?;
        }
        if year >= 2010 {
            for _ in 0..3 {
                styles += usize::from(b.bit()?);
            }
        }
        let visible = b.bs()? & 1 == 0;
        b.byte()?;
        Ok(Common {
            mode,
            reactors,
            no_extra,
            no_links,
            color,
            book,
            line_type,
            plot,
            material,
            styles,
            visible,
        })
    }

    /// Who an entity is of, and its layer. Its own pointers come next.
    fn links(&mut self, c: &Common) -> Out<(u64, u64)> {
        let owner = if c.mode == 0 { self.pointer()? } else { 0 };
        self.handles.fits(c.reactors, 8)?;
        let others = c.reactors + usize::from(!c.no_extra);
        let others = others + if c.no_links { 0 } else { 2 } + usize::from(c.book);
        for _ in 0..others {
            self.pointer()?;
        }
        let layer = self.pointer()?;
        let more = [c.line_type, c.material, c.plot].map(usize::from);
        for _ in 0..more.iter().sum::<usize>() + c.styles {
            self.pointer()?;
        }
        Ok((owner, layer))
    }

    /// The name of a layer or block.
    fn named(&mut self) -> Out<String> {
        self.data.bl()?;
        if self.year >= 2004 {
            self.data.bit()?;
        }
        if self.year >= 2013 {
            self.data.bit()?;
        }
        let name = self.text()?;
        if self.year < 2007 {
            self.data.bit()?;
            self.data.bs()?;
            self.data.bit()?;
        } else {
            self.data.bs()?;
        }
        Ok(name)
    }
}

fn read(mut o: Object) -> Out<Made> {
    match o.kind {
        49 => {
            let name = o.named()?;
            let b = &mut o.data;
            for _ in 0..5 {
                b.bit()?;
            }
            if o.year >= 2004 {
                b.bl()?;
            }
            Ok(Made::Block(Block {
                name,
                base: b.bd3()?,
                entities: Vec::new(),
            }))
        }
        51 => {
            let name = o.named()?;
            let flags = o.data.bs()?;
            let index = o.data.bs()?;
            let mut color = indexed(index.min(255) as u8);
            if o.year >= 2004 {
                let [b, g, r, how] = o.data.bytes()?;
                color = match how {
                    0xc2 => [r, g, b],
                    0xc3 => indexed(b),
                    _ => color,
                };
            }
            Ok(Made::Layer(Layer {
                name,
                color,
                visible: flags & 3 == 0,
            }))
        }
        // The start and end of a block, and of the parts of an entity.
        4..=6 => Ok(Made::Other),
        1..=41 | 43..=47 | 74 | 77 | 78 => {
            let c = o.common()?;
            let what = entity(&mut o)?;
            let (owner, layer) = o.links(&c)?;
            // A template for texts, which is not itself drawn.
            if o.kind == 3 {
                return Ok(Made::Other);
            }
            let what = match what {
                What::Insert { axes, at, grid, .. } => What::Insert {
                    block: o.pointer()?,
                    axes,
                    at,
                    grid,
                },
                What::Dimension { text, size, .. } => {
                    o.pointer()?;
                    let block = o.pointer()?;
                    What::Dimension { block, text, size }
                }
                w => w,
            };
            Ok(Made::Entity(Loose {
                layer,
                color: c.color,
                visible: c.visible,
                space: c.mode,
                owner,
                what,
            }))
        }
        _ => Ok(Made::Other),
    }
}

/// The ways of x and y in a plane by what is up from it.
pub(super) fn plane(up: V3) -> Out<[V3; 3]> {
    let unit = |v: V3| {
        let l = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        (l > 0.0).then(|| v.map(|x| x / l))
    };
    let cross = |a: V3, b: V3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let z = unit(up).ok_or(DwgError("its plane faces nowhere".into()))?;
    let side = if z[0].abs() < 1.0 / 64.0 && z[1].abs() < 1.0 / 64.0 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let x = unit(cross(side, z)).ok_or(DwgError("its plane faces nowhere".into()))?;
    Ok([x, cross(z, x), z])
}

pub(super) fn onto(axes: &[V3; 3], p: V3) -> V3 {
    [0, 1, 2].map(|k| (0..3).map(|i| axes[i][k] * p[i]).sum())
}

fn entity(o: &mut Object) -> Out<What> {
    let (kind, year) = (o.kind, o.year);
    let b = &mut o.data;
    let shape = match kind {
        1..=3 => {
            let flags = b.byte()?;
            let has = |k: u8| flags & k == 0;
            let z = if has(1) { b.rd()? } else { 0.0 };
            let at = b.rd2()?;
            let other = if has(2) {
                [b.dd(at[0])?, b.dd(at[1])?]
            } else {
                at
            };
            let axes = plane(b.up()?)?;
            b.thickness()?;
            if has(4) {
                b.rd()?;
            }
            let angle = if has(8) { b.rd()? } else { 0.0 };
            let height = b.rd()?;
            if has(16) {
                b.rd()?;
            }
            let text = o.text()?;
            let b = &mut o.data;
            if has(32) {
                b.bs()?;
            }
            let across = if has(64) { b.bs()? } else { 0 };
            let up = if has(128) { b.bs()? } else { 0 };
            // By its other place where it is not to the left of the first;
            // fitted between both it starts at the first.
            let moved = (across != 0 || up != 0) && !matches!(across, 3 | 5);
            let p = if moved { other } else { at };
            let s = Shape::Text {
                text,
                at: onto(&axes, [p[0], p[1], z]),
                height,
                along: onto(&axes, [angle.cos(), angle.sin(), 0.0]),
                up: axes[2],
                align: match across {
                    4 => (1, 2),
                    1 | 2 => (across as u8, up.min(3) as u8),
                    _ => (0, up.min(3) as u8),
                },
            };
            return Ok(if kind == 2 {
                What::Attribute(s)
            } else {
                What::Shape(s)
            });
        }
        7 | 8 => {
            let at = b.bd3()?;
            let size = match b.two()? {
                0 => {
                    let x = b.rd()?;
                    [x, b.dd(x)?, b.dd(x)?]
                }
                1 => [1.0, b.dd(1.0)?, b.dd(1.0)?],
                2 => [b.rd()?; 3],
                _ => [1.0; 3],
            };
            let angle = b.bd()?;
            let axes = plane(b.bd3()?)?;
            if b.bit()? && year >= 2004 {
                b.bl()?;
            }
            let mut grid = (1, 1, [0.0; 2]);
            if kind == 8 {
                grid = (b.bs()?.max(1), b.bs()?.max(1), [b.bd()?, b.bd()?]);
            }
            let (s, c) = angle.sin_cos();
            return Ok(What::Insert {
                block: 0,
                axes: [
                    onto(&axes, [c * size[0], s * size[0], 0.0]),
                    onto(&axes, [-s * size[1], c * size[1], 0.0]),
                    onto(&axes, [0.0, 0.0, size[2]]),
                ],
                at: onto(&axes, at),
                grid,
            });
        }
        10 => {
            let flags = b.byte()?;
            let at = b.bd3()?;
            if b.bd()? >= 0.0 {
                b.bd()?;
            }
            if year >= 2010 {
                b.bl()?;
            }
            return Ok(What::Vertex {
                at,
                bulge: b.bd()?,
                // One of the frame of a spline, not on it.
                skip: flags & 16 != 0,
            });
        }
        11..=13 => {
            let flags = b.byte()?;
            return Ok(What::Vertex {
                at: b.bd3()?,
                bulge: 0.0,
                skip: flags & 16 != 0,
            });
        }
        14 => {
            let c = [b.bs()?, b.bs()?, b.bs()?, b.bs()?];
            return Ok(What::Corners(c.map(|i| i as i16)));
        }
        15 => {
            let flags = b.bs()?;
            b.bs()?;
            b.bd()?;
            b.bd()?;
            b.thickness()?;
            b.bd()?;
            return Ok(What::Poly {
                up: b.up()?,
                closed: flags & 1 != 0,
            });
        }
        16 => {
            b.byte()?;
            return Ok(What::Poly {
                up: [0.0, 0.0, 1.0],
                closed: b.byte()? & 1 != 0,
            });
        }
        17 | 18 => {
            let (c, r) = (b.bd3()?, b.bd()?);
            b.thickness()?;
            let axes = plane(b.up()?)?;
            let (start, mut end) = if kind == 17 {
                (b.bd()?, b.bd()?)
            } else {
                (0.0, std::f64::consts::TAU)
            };
            if end <= start {
                end += std::f64::consts::TAU;
            }
            Shape::Ellipse {
                center: onto(&axes, c),
                major: axes[0].map(|x| x * r),
                minor: axes[1].map(|x| x * r),
                start,
                end,
            }
        }
        19 => {
            let flat = b.bit()?;
            let x = b.rd()?;
            let x = [x, b.dd(x)?];
            let y = b.rd()?;
            let y = [y, b.dd(y)?];
            let mut z = [0.0; 2];
            if !flat {
                z[0] = b.rd()?;
                z[1] = b.dd(z[0])?;
            }
            Shape::Line([x[0], y[0], z[0]], [x[1], y[1], z[1]])
        }
        20..=26 => {
            if year >= 2010 {
                b.byte()?;
            }
            b.bd3()?;
            b.rd2()?;
            b.bd()?;
            b.byte()?;
            let text = o.text()?;
            let b = &mut o.data;
            for _ in 0..6 {
                b.bd()?;
            }
            b.bs()?;
            b.bs()?;
            b.bd()?;
            return Ok(What::Dimension {
                block: 0,
                text,
                size: b.bd()?,
            });
        }
        27 => Shape::Point(b.bd3()?),
        28 => {
            let plain = b.bit()?;
            let flat = b.bit()?;
            let [x, y] = b.rd2()?;
            let mut all = vec![[x, y, if flat { 0.0 } else { b.rd()? }]];
            for i in 0..3 {
                let l = all[i];
                all.push([b.dd(l[0])?, b.dd(l[1])?, b.dd(l[2])?]);
            }
            let _ = plain;
            all.dedup();
            Shape::Face(all)
        }
        29 => return Ok(What::Faces),
        30 => {
            let flags = b.bs()?;
            b.bs()?;
            let size = [b.bs()?, b.bs()?].map(usize::from);
            return Ok(What::Grid {
                size,
                closed: [flags & 1 != 0, flags & 32 != 0],
            });
        }
        31 | 32 => {
            b.thickness()?;
            let z = b.bd()?;
            let p = [b.rd2()?, b.rd2()?, b.rd2()?, b.rd2()?];
            let axes = plane(b.up()?)?;
            // Its last two corners are the other way round.
            let mut all: Vec<V3> = ([0, 1, 3, 2].iter())
                .map(|&i| onto(&axes, [p[i][0], p[i][1], z]))
                .collect();
            all.dedup();
            Shape::Face(all)
        }
        35 => {
            let (c, major, up) = (b.bd3()?, b.bd3()?, b.bd3()?);
            let ratio = b.bd()?;
            let (start, mut end) = (b.bd()?, b.bd()?);
            if end <= start {
                end += std::f64::consts::TAU;
            }
            let z = plane(up)?[2];
            let m = major;
            Shape::Ellipse {
                center: c,
                major,
                minor: [
                    (z[1] * m[2] - z[2] * m[1]) * ratio,
                    (z[2] * m[0] - z[0] * m[2]) * ratio,
                    (z[0] * m[1] - z[1] * m[0]) * ratio,
                ],
                start,
                end,
            }
        }
        36 => spline(b, year)?,
        37..=39 => {
            let name = ["REGION", "3DSOLID", "BODY"][usize::from(kind) - 37];
            if b.bit()? {
                // Apart, or nowhere.
                return Ok(if year >= 2013 {
                    What::Apart(name)
                } else {
                    What::Shape(Shape::Acis(Vec::new()))
                });
            }
            b.bit()?;
            let how = b.bs()?;
            let mut all = Vec::new();
            if how == 1 {
                loop {
                    let n = b.count(8)?;
                    if n == 0 {
                        break;
                    }
                    for _ in 0..n {
                        let c = b.byte()?;
                        all.push(if c > 32 { 159u8.wrapping_sub(c) } else { c });
                    }
                }
            } else if year >= 2013 {
                return Ok(What::Apart(name));
            } else {
                // Up to where it says that it ends.
                while b.at + 8 <= b.end {
                    all.push(b.byte()?);
                }
            }
            Shape::Acis(all)
        }
        40 | 41 => Shape::Ray {
            from: b.bd3()?,
            way: b.bd3()?,
            both: kind == 41,
        },
        44 => {
            let (at, up, along) = (b.bd3()?, b.bd3()?, b.bd3()?);
            if year >= 2007 {
                b.bd()?;
            }
            b.bd()?;
            let height = b.bd()?;
            let place = b.bs()?.clamp(1, 9) - 1;
            b.bs()?;
            b.bd()?;
            b.bd()?;
            Shape::Text {
                text: plain_text(&o.text()?),
                at,
                height,
                along,
                up,
                align: ((place % 3) as u8, 3 - (place / 3) as u8),
            }
        }
        45 => {
            b.bit()?;
            b.bs()?;
            let curved = b.bs()? == 1;
            if curved {
                return Ok(What::Nothing);
            }
            let n = b.count(6)?;
            Shape::Polyline {
                points: (0..n).map(|_| b.bd3()).collect::<Out<_>>()?,
                bulges: Vec::new(),
                up: [0.0, 0.0, 1.0],
                closed: false,
            }
        }
        77 => {
            let flags = b.bs()?;
            let has = |k: u16| flags & k != 0;
            if has(4) {
                b.bd()?;
            }
            let z = if has(8) { b.bd()? } else { 0.0 };
            if has(2) {
                b.bd()?;
            }
            let axes = plane(if has(1) { b.bd3()? } else { [0.0, 0.0, 1.0] })?;
            let n = b.count(4)?;
            let bends = if has(16) { b.count(2)? } else { 0 };
            if year >= 2010 && has(1024) {
                b.bl()?;
            }
            if has(32) {
                b.bl()?;
            }
            let mut points = Vec::new();
            let mut last = [0.0; 2];
            for i in 0..n {
                last = if i == 0 {
                    b.rd2()?
                } else {
                    [b.dd(last[0])?, b.dd(last[1])?]
                };
                points.push(onto(&axes, [last[0], last[1], z]));
            }
            let mut bulges = (0..bends).map(|_| b.bd()).collect::<Out<Vec<_>>>()?;
            if bulges.iter().all(|b| *b == 0.0) {
                bulges.clear();
            }
            Shape::Polyline {
                points,
                bulges,
                up: axes[2],
                closed: has(512),
            }
        }
        78 => hatch(o)?,
        _ => return Ok(What::Nothing),
    };
    Ok(What::Shape(shape))
}

fn spline(b: &mut Bits, year: u16) -> Out<Shape> {
    let mut how = b.bl()?;
    if year >= 2013 {
        let flags = b.bl()?;
        let knots = b.bl()?;
        if flags & 1 != 0 {
            how = 2;
        }
        if knots == 15 {
            how = 1;
        }
    }
    let degree = b.bl()? as usize;
    if how == 2 {
        b.bd()?;
        let (from, to) = (b.bd3()?, b.bd3()?);
        let n = b.count(6)?;
        let points = (0..n).map(|_| b.bd3()).collect::<Out<Vec<_>>>()?;
        return through(&points, from, to).ok_or(DwgError("it goes through too little".into()));
    }
    for _ in 0..3 {
        b.bit()?;
    }
    b.bd()?;
    b.bd()?;
    let (nk, nc) = (b.count(2)?, b.count(6)?);
    let weighted = b.bit()?;
    let knots = (0..nk).map(|_| b.bd()).collect::<Out<Vec<_>>>()?;
    let (mut control, mut weights) = (Vec::new(), Vec::new());
    for _ in 0..nc {
        control.push(b.bd3()?);
        if weighted {
            weights.push(b.bd()?);
        }
    }
    if degree == 0 || nk != nc + degree + 1 || nc <= degree {
        return fail("its knots are not as many as they have to be");
    }
    if weights.iter().any(|w| *w <= 0.0) {
        return fail("a weight of it is none");
    }
    Ok(Shape::Spline {
        degree,
        knots,
        control,
        weights,
    })
}

/// The cubic through points, by how far apart they are, with its way at either
/// end where that is given.
fn through(p: &[V3], from: V3, to: V3) -> Option<Shape> {
    let n = p.len();
    if n < 2 {
        return None;
    }
    let less = |a: V3, b: V3| [0, 1, 2].map(|k| a[k] - b[k]);
    let size = |a: V3| a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let mut t = vec![0.0];
    for w in p.windows(2) {
        let d = size(less(w[1], w[0]));
        if d <= 0.0 {
            return None;
        }
        t.push(t[t.len() - 1] + d);
    }
    // How it goes at each point: its bend is the same from either side.
    let h: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    let step: Vec<V3> = (0..n - 1)
        .map(|i| less(p[i + 1], p[i]).map(|x| x / h[i]))
        .collect();
    let given = |v: V3| (size(v) > 0.0).then(|| v.map(|x| x / size(v)));
    let mut rows: Vec<(f64, f64, f64, V3)> = Vec::new();
    for i in 0..n {
        rows.push(if i == 0 {
            match given(from) {
                Some(v) => (0.0, 1.0, 0.0, v),
                None => (0.0, 2.0, 1.0, step[0].map(|x| 3.0 * x)),
            }
        } else if i == n - 1 {
            match given(to) {
                Some(v) => (0.0, 1.0, 0.0, v),
                None => (1.0, 2.0, 0.0, step[n - 2].map(|x| 3.0 * x)),
            }
        } else {
            let (a, b) = (h[i], h[i - 1]);
            let r = [0, 1, 2].map(|k| 3.0 * (a * step[i - 1][k] + b * step[i][k]));
            (a, 2.0 * (a + b), b, r)
        });
    }
    for i in 1..n {
        let (_, d, up, r) = rows[i - 1];
        let k = rows[i].0 / d;
        rows[i].1 -= k * up;
        rows[i].3 = [0, 1, 2].map(|j| rows[i].3[j] - k * r[j]);
    }
    let mut way = vec![[0.0; 3]; n];
    for i in (0..n).rev() {
        let (_, d, up, r) = rows[i];
        let next = if i + 1 < n { way[i + 1] } else { [0.0; 3] };
        way[i] = [0, 1, 2].map(|k| (r[k] - up * next[k]) / d);
    }
    let (mut knots, mut control) = (vec![0.0; 4], vec![p[0]]);
    for i in 0..n - 1 {
        control.push([0, 1, 2].map(|k| p[i][k] + way[i][k] * h[i] / 3.0));
        control.push([0, 1, 2].map(|k| p[i + 1][k] - way[i + 1][k] * h[i] / 3.0));
        control.push(p[i + 1]);
        knots.extend([t[i + 1]; 3]);
    }
    knots.push(t[n - 1]);
    Some(Shape::Spline {
        degree: 3,
        knots,
        control,
        weights: Vec::new(),
    })
}

fn hatch(o: &mut Object) -> Out<Shape> {
    let year = o.year;
    let b = &mut o.data;
    if year >= 2004 {
        b.bl()?;
        b.bl()?;
        b.bd()?;
        b.bd()?;
        b.bl()?;
        b.bd()?;
        for _ in 0..b.count(12)? {
            b.bd()?;
            b.bs()?;
            b.bl()?;
            b.byte()?;
        }
        o.text()?;
    }
    let b = &mut o.data;
    let z = b.bd()?;
    let axes = plane(b.bd3()?)?;
    let pattern = o.text()?;
    let b = &mut o.data;
    let solid = b.bit()?;
    b.bit()?;
    let on = |p: [f64; 2]| onto(&axes, [p[0], p[1], z]);
    let way = |p: [f64; 2]| onto(&axes, [p[0], p[1], 0.0]);
    let mut outlines = Vec::new();
    for _ in 0..b.count(8)? {
        let flags = b.bl()?;
        let mut parts = Vec::new();
        if flags & 2 != 0 {
            let bent = b.bit()?;
            let closed = b.bit()?;
            let (mut points, mut bulges) = (Vec::new(), Vec::new());
            for _ in 0..b.count(128)? {
                points.push(on(b.rd2()?));
                if bent {
                    bulges.push(b.bd()?);
                }
            }
            parts.push(Shape::Polyline {
                points,
                bulges,
                up: axes[2],
                closed,
            });
        } else {
            for _ in 0..b.count(8)? {
                parts.push(match b.byte()? {
                    1 => Shape::Line(on(b.rd2()?), on(b.rd2()?)),
                    k @ (2 | 3) => {
                        let c = b.rd2()?;
                        let (x, y) = if k == 2 {
                            let r = b.bd()?;
                            ([r, 0.0], [0.0, r])
                        } else {
                            let m = b.rd2()?;
                            let ratio = b.bd()?;
                            (m, [-m[1] * ratio, m[0] * ratio])
                        };
                        let (start, mut end) = (b.bd()?, b.bd()?);
                        // With the clock, angles are the other way.
                        let s = if b.bit()? { 1.0 } else { -1.0 };
                        if end <= start {
                            end += std::f64::consts::TAU;
                        }
                        Shape::Ellipse {
                            center: on(c),
                            major: way(x),
                            minor: way(y.map(|v| v * s)),
                            start,
                            end,
                        }
                    }
                    4 => {
                        let degree = b.bl()? as usize;
                        let weighted = b.bit()?;
                        b.bit()?;
                        let (nk, nc) = (b.count(2)?, b.count(128)?);
                        let knots = (0..nk).map(|_| b.bd()).collect::<Out<Vec<_>>>()?;
                        let (mut control, mut weights) = (Vec::new(), Vec::new());
                        for _ in 0..nc {
                            control.push(on(b.rd2()?));
                            if weighted {
                                weights.push(b.bd()?);
                            }
                        }
                        if year >= 2010 {
                            let n = b.count(128)?;
                            if n > 0 {
                                for _ in 0..n + 2 {
                                    b.rd2()?;
                                }
                            }
                        }
                        if degree == 0 || nk != nc + degree + 1 || nc <= degree {
                            return fail(
                                "the knots of an outline are not as many as they have to be",
                            );
                        }
                        Shape::Spline {
                            degree,
                            knots,
                            control,
                            weights,
                        }
                    }
                    _ => return fail("a part of its outline is of no kind known"),
                });
            }
        }
        b.bl()?;
        outlines.push(parts);
    }
    b.bs()?;
    b.bs()?;
    let mut lines = Vec::new();
    if !solid {
        b.bd()?;
        b.bd()?;
        b.bit()?;
        for _ in 0..b.bs()? {
            lines.push(HatchLine {
                angle: b.bd()?,
                at: [b.bd()?, b.bd()?],
                step: [b.bd()?, b.bd()?],
                dashes: (0..b.bs()?).map(|_| b.bd()).collect::<Out<_>>()?,
            });
        }
    }
    Ok(Shape::Hatch {
        pattern,
        solid,
        outlines,
        lines,
    })
}

fn grid(points: Vec<V3>, size: [usize; 2], closed: [bool; 2]) -> Shape {
    let [m, n] = size;
    let mut faces = Vec::new();
    if points.len() >= m * n {
        for i in 0..if closed[0] { m } else { m.saturating_sub(1) } {
            for j in 0..if closed[1] { n } else { n.saturating_sub(1) } {
                let (a, b) = ((i + 1) % m, (j + 1) % n);
                faces.push(vec![i * n + j, a * n + j, a * n + b, i * n + b]);
            }
        }
    }
    Shape::Mesh { points, faces }
}

/// Text without its marks for how it looks.
fn plain_text(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' | '}' => {}
            '\\' => match it.next() {
                Some('P' | 'N' | 'X') => out.push('\n'),
                Some('~') => out.push(' '),
                Some(c @ ('\\' | '{' | '}')) => out.push(c),
                // On and off.
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k') => {}
                // One over another.
                Some('S') => {
                    for c in it.by_ref().take_while(|c| *c != ';') {
                        out.push(if matches!(c, '^' | '#') { '/' } else { c });
                    }
                }
                Some(_) => {
                    let _ = it.by_ref().find(|c| *c == ';');
                }
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

/// The solids that a file keeps apart, by handle. One so big that it is in
/// pieces elsewhere is not among them.
fn apart(data: &[u8]) -> HashMap<u64, Vec<u8>> {
    let long = |at: usize| {
        let b = data.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let mut out = HashMap::new();
    for at in (0..data.len()).step_by(64) {
        if !data[at..].starts_with(b"\xac\xd5_data_") {
            continue;
        }
        // Whose each is and where, each in twenty bytes, and then what it is.
        let mut all = Vec::new();
        let mut i = at + 48;
        while (long(i), long(i + 4)) == (Some(20), Some(1)) {
            let (Some(low), Some(high), Some(from)) = (long(i + 8), long(i + 12), long(i + 16))
            else {
                break;
            };
            all.push((low as u64 | (high as u64) << 32, from));
            i += 20;
        }
        for (handle, from) in all {
            let Some(size) = long(i + from) else { continue };
            let Some(what) = data.get(i + from + 4..).and_then(|d| d.get(..size)) else {
                continue;
            };
            if what.starts_with(b"ACIS Bin") || what.starts_with(b"ASM Bin") {
                out.insert(handle, what.to_vec());
            }
        }
    }
    out
}
