//! A page's content run (§8–9): the graphics state, paths painted and
//! clipped, text in its fonts, images, forms, shadings and patterns, and
//! the annotations' appearances; into a [`Pixmap`].

use std::sync::Arc;

use crate::color::{space, Space};
use crate::document::{Document, PageInfo};
use crate::font::{Font, Program};
use crate::image::{self, Image};
use crate::object::{Dict, Obj, Parser, Ref, Tok};
use crate::raster::{self, Bounds, Clip, Mask, Matrix, Paint, Path, Pixmap, Seg, StrokeStyle};
use crate::shading::{self, Shading};

/// What's filled or stroked with: a colour, or a pattern.
#[derive(Clone)]
enum Ink {
    Color(Arc<Space>, Vec<f64>),
    /// A pattern (its object), and an uncoloured one's colour.
    Pattern(Obj, Option<[u8; 3]>),
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    clip: Clip,
    fill: Ink,
    stroke: Ink,
    style: StrokeStyle,
    fill_alpha: f32,
    stroke_alpha: f32,
    font: Option<Arc<Font>>,
    size: f64,
    char_spacing: f64,
    word_spacing: f64,
    hscale: f64,
    leading: f64,
    rise: f64,
    mode: i64,
    blend: raster::Blend,
    /// The clip before a soft mask narrowed it (what `/SMask /None` restores).
    before_mask: Option<Clip>,
}

pub struct Renderer<'a> {
    doc: &'a Document,
    pix: &'a mut Pixmap,
    st: State,
    saved: Vec<State>,
    path: Path,
    /// The path's current point and its subpath's start (user space).
    at: (f64, f64),
    start: (f64, f64),
    pending_clip: Option<bool>,
    tm: Matrix,
    tlm: Matrix,
    text_clip: Vec<Vec<(f64, f64)>>,
    /// Pattern space: the default space of the stream being run.
    base: Matrix,
    depth: u32,
    ops: usize,
    /// Marked content: how deep, and from which depth it's hidden.
    marked: u32,
    hidden: Option<u32>,
    off: Vec<Ref>,
    /// A Type 3 glyph's or an uncoloured pattern's colour, which its
    /// content's colour operators don't change.
    forced: Option<[u8; 3]>,
    /// The text read, where that's all that's wanted (nothing painted).
    text: Option<Vec<TextChar>>,
}

/// A character of a page's text, and its box (page points, as the page
/// is shown: y down from its top left).
#[derive(Clone, Debug, PartialEq)]
pub struct TextChar {
    pub text: String,
    pub rect: [f32; 4],
}

const MAX_OPS: usize = 20_000_000;

/// The optional content groups off by default: those the default
/// configuration names off, or (its base state off) all but those it names on.
fn off_groups(doc: &Document) -> Vec<Ref> {
    let refs = |o: Obj| -> Vec<Ref> {
        match o {
            Obj::Array(a) => a
                .iter()
                .filter_map(|o| if let Obj::Ref(r) = o { Some(*r) } else { None })
                .collect(),
            _ => Vec::new(),
        }
    };
    let Some(oc) = doc.get_dict(
        &doc.get_dict(&doc.trailer, "Root").unwrap_or_default(),
        "OCProperties",
    ) else {
        return Vec::new();
    };
    let Some(d) = doc.get_dict(&oc, "D") else {
        return Vec::new();
    };
    if doc.get(&d, "BaseState").as_name() == Some("OFF") {
        let on = refs(doc.get(&d, "ON"));
        return refs(doc.get(&oc, "OCGs"))
            .into_iter()
            .filter(|g| !on.contains(g))
            .collect();
    }
    refs(doc.get(&d, "OFF"))
}

/// A resource of a category (`ColorSpace`, `Pattern`…) by name.
fn named<'r>(doc: &'r Document, res: &'r Dict, cat: &'r str) -> impl Fn(&str) -> Option<Obj> + 'r {
    move |n: &str| doc.get_dict(res, cat)?.get(n).cloned()
}

fn obj_matrix(v: &[f64]) -> Option<Matrix> {
    (v.len() >= 6).then(|| [v[0], v[1], v[2], v[3], v[4], v[5]])
}

/// `ctm` for a pixmap that is the page's pixels from `b`'s corner.
fn shifted(ctm: &Matrix, b: Bounds) -> Matrix {
    raster::mul(ctm, &[1.0, 0.0, 0.0, 1.0, -b.x0 as f64, -b.y0 as f64])
}

impl<'a> Renderer<'a> {
    fn new(doc: &'a Document, pix: &'a mut Pixmap, ctm: Matrix) -> Renderer<'a> {
        let clip = Clip {
            bounds: pix.bounds(),
            mask: None,
        };
        let gray = Arc::new(Space::Gray);
        let off = off_groups(doc);
        Renderer {
            doc,
            pix,
            st: State {
                ctm,
                clip,
                fill: Ink::Color(gray.clone(), vec![0.0]),
                stroke: Ink::Color(gray, vec![0.0]),
                style: StrokeStyle::default(),
                fill_alpha: 1.0,
                stroke_alpha: 1.0,
                font: None,
                size: 0.0,
                char_spacing: 0.0,
                word_spacing: 0.0,
                hscale: 1.0,
                leading: 0.0,
                rise: 0.0,
                mode: 0,
                blend: raster::Blend::Normal,
                before_mask: None,
            },
            saved: Vec::new(),
            path: Path::default(),
            at: (0.0, 0.0),
            start: (0.0, 0.0),
            pending_clip: None,
            tm: raster::IDENTITY,
            tlm: raster::IDENTITY,
            text_clip: Vec::new(),
            base: ctm,
            depth: 0,
            ops: 0,
            marked: 0,
            hidden: None,
            off,
            forced: None,
            text: None,
        }
    }

    /// The paint an ink makes, for the pixels; `None` where it paints nothing.
    fn with_paint<R>(
        &mut self,
        ink: &Ink,
        res: &Dict,
        f: impl FnOnce(&mut Pixmap, &Paint) -> R,
    ) -> Option<R> {
        if let Some(c) = self.forced {
            return Some(f(self.pix, &Paint::Solid(c)));
        }
        match ink {
            Ink::Color(sp, c) => {
                let rgb = sp.rgb(c);
                Some(f(self.pix, &Paint::Solid(rgb)))
            }
            Ink::Pattern(o, under) => {
                let p = self.doc.resolve(o);
                let d = p.as_dict()?.clone();
                let m = obj_matrix(&self.doc.numbers(&self.doc.get(&d, "Matrix")))
                    .unwrap_or(raster::IDENTITY);
                let to_dev = raster::mul(&m, &self.base);
                let inv = raster::invert(&to_dev)?;
                match self.doc.get(&d, "PatternType").as_i64() {
                    Some(2) => {
                        let named = named(self.doc, res, "ColorSpace");
                        let sh = Shading::load(self.doc, &self.doc.get(&d, "Shading"), &named)?;
                        if let Some(tris) = sh.triangles() {
                            let tris = tris.to_vec();
                            let each = move |x: i32, y: i32| {
                                let (u, v) = raster::apply(&inv, x as f64 + 0.5, y as f64 + 0.5);
                                tris.iter()
                                    .find_map(|t| shading::in_triangle(t, u, v))
                                    .map(|c| [c[0], c[1], c[2], 255])
                            };
                            return Some(f(self.pix, &Paint::Each(&each)));
                        }
                        let each = |x: i32, y: i32| {
                            let (u, v) = raster::apply(&inv, x as f64 + 0.5, y as f64 + 0.5);
                            sh.at(u, v)
                                .or(sh.background)
                                .map(|c| [c[0], c[1], c[2], 255])
                        };
                        Some(f(self.pix, &Paint::Each(&each)))
                    }
                    Some(1) => {
                        let tile = self.tile(&p, &d, &to_dev, *under)?;
                        let each = |x: i32, y: i32| {
                            let (u, v) = raster::apply(&inv, x as f64 + 0.5, y as f64 + 0.5);
                            tile.at(u, v)
                        };
                        Some(f(self.pix, &Paint::Each(&each)))
                    }
                    _ => None,
                }
            }
        }
    }

    /// A tiling pattern's cell drawn at the scale it's shown.
    fn tile(&mut self, p: &Obj, d: &Dict, to_dev: &Matrix, under: Option<[u8; 3]>) -> Option<Tile> {
        let Obj::Stream(s) = p else { return None };
        let bbox = self.doc.numbers(&self.doc.get(d, "BBox"));
        if bbox.len() < 4 || self.depth > 8 {
            return None;
        }
        let (x0, y0) = (bbox[0].min(bbox[2]), bbox[1].min(bbox[3]));
        let xstep = self
            .doc
            .get(d, "XStep")
            .as_f64()
            .unwrap_or(bbox[2] - bbox[0])
            .abs();
        let ystep = self
            .doc
            .get(d, "YStep")
            .as_f64()
            .unwrap_or(bbox[3] - bbox[1])
            .abs();
        if xstep < 1e-6 || ystep < 1e-6 {
            return None;
        }
        let k = raster::scale_of(to_dev).clamp(0.01, 64.0);
        let (tw, th) = (
            (xstep * k).ceil().clamp(1.0, 2048.0) as u32,
            (ystep * k).ceil().clamp(1.0, 2048.0) as u32,
        );
        let (sx, sy) = (tw as f64 / xstep, th as f64 / ystep);
        let mut cell = Pixmap::clear(tw, th);
        let ctm = [sx, 0.0, 0.0, -sy, -x0 * sx, (y0 + ystep) * sy];
        let res = self.doc.get_dict(d, "Resources").unwrap_or_default();
        let content = self.doc.stream_bytes(s);
        {
            let mut r = Renderer::new(self.doc, &mut cell, ctm);
            r.depth = self.depth + 1;
            r.off = self.off.clone();
            let paint_type = self.doc.get(d, "PaintType").as_i64().unwrap_or(1);
            if paint_type == 2 {
                r.forced = Some(under.unwrap_or([0; 3]));
            }
            // within the cell's box
            let b = [
                (bbox[0], bbox[1]),
                (bbox[2], bbox[1]),
                (bbox[2], bbox[3]),
                (bbox[0], bbox[3]),
            ]
            .map(|(x, y)| raster::apply(&ctm, x, y));
            r.st.clip = raster::clip_with(&r.st.clip, &[b.to_vec()], false);
            r.run(&content, &res);
        }
        Some(Tile {
            pix: cell,
            x0,
            y0,
            xstep,
            ystep,
            sx,
            sy,
        })
    }

    fn fill_path(&mut self, even_odd: bool, res: &Dict) {
        if self.text.is_some() {
            return;
        }
        let dev = self.path.transformed(&self.st.ctm);
        let polys: Vec<Vec<(f64, f64)>> = dev.flatten(0.15).into_iter().map(|p| p.0).collect();
        if self.hidden.is_some() || polys.is_empty() {
            return;
        }
        let area = self.st.clip.bounds.intersect(&self.pix.bounds());
        let mask = raster::coverage(&polys, even_odd, area);
        let (clip, alpha, ink) = (
            self.st.clip.clone(),
            self.st.fill_alpha,
            self.st.fill.clone(),
        );
        self.with_paint(&ink, res, |pix, paint| {
            pix.paint(&mask, &clip, paint, alpha)
        });
    }

    /// A path (user space) stroked as the state has it.
    fn stroke_path(&mut self, path: &Path, ctm: &Matrix, res: &Dict) {
        if self.text.is_some() {
            return;
        }
        if self.hidden.is_some() {
            return;
        }
        let k = raster::scale_of(ctm).max(1e-9);
        let mut style = self.st.style.clone();
        // (thinner than a pixel: a pixel, as viewers draw hairlines)
        if style.width * k < 1.0 {
            style.width = 1.0 / k;
        }
        let lines = path.flatten(0.15 / k);
        let polys = raster::stroke_polys(lines, &style, 0.15 / k);
        let dev: Vec<Vec<(f64, f64)>> = polys
            .into_iter()
            .map(|p| {
                p.into_iter()
                    .map(|(x, y)| raster::apply(ctm, x, y))
                    .collect()
            })
            .collect();
        // (a matrix that mirrors turns every polygon the other way: still one way)
        let area = self.st.clip.bounds.intersect(&self.pix.bounds());
        let mask = raster::coverage(&dev, false, area);
        let (clip, alpha, ink) = (
            self.st.clip.clone(),
            self.st.stroke_alpha,
            self.st.stroke.clone(),
        );
        self.with_paint(&ink, res, |pix, paint| {
            pix.paint(&mask, &clip, paint, alpha)
        });
    }

    fn end_path(&mut self) {
        if let Some(eo) = self.pending_clip.take() {
            let dev = self.path.transformed(&self.st.ctm);
            let polys: Vec<Vec<(f64, f64)>> = dev.flatten(0.15).into_iter().map(|p| p.0).collect();
            self.st.clip = raster::clip_with(&self.st.clip, &polys, eo);
        }
        self.path = Path::default();
    }

    fn set_color(&mut self, stroke: bool, args: &[Obj], res: &Dict) {
        let cur = if stroke {
            &self.st.stroke
        } else {
            &self.st.fill
        };
        let sp = match cur {
            Ink::Color(sp, _) => sp.clone(),
            Ink::Pattern(..) => Arc::new(Space::Pattern(None)),
        };
        let nums: Vec<f64> = args.iter().filter_map(Obj::as_f64).collect();
        let ink = match (&*sp, args.last()) {
            (Space::Pattern(base), Some(Obj::Name(n))) => {
                let pat = named(self.doc, res, "Pattern")(n).unwrap_or(Obj::Null);
                let under = base.as_ref().map(|b| b.rgb(&nums));
                Ink::Pattern(pat, under)
            }
            (Space::Pattern(_), _) => return,
            _ => Ink::Color(sp, nums),
        };
        if stroke {
            self.st.stroke = ink;
        } else {
            self.st.fill = ink;
        }
    }

    fn set_space(&mut self, stroke: bool, name: &Obj, res: &Dict) {
        let sp = Arc::new(space(
            self.doc,
            name,
            &named(self.doc, res, "ColorSpace"),
            0,
        ));
        let ink = match &*sp {
            Space::Pattern(_) => Ink::Pattern(Obj::Null, None),
            s => Ink::Color(sp.clone(), s.initial()),
        };
        let ink = match ink {
            Ink::Pattern(..) => {
                // (the space kept for the colour that names the pattern)
                if stroke {
                    self.st.stroke = Ink::Color(sp, Vec::new());
                } else {
                    self.st.fill = Ink::Color(sp, Vec::new());
                }
                return;
            }
            i => i,
        };
        if stroke {
            self.st.stroke = ink;
        } else {
            self.st.fill = ink;
        }
    }

    fn ext_gstate(&mut self, name: &str, res: &Dict) {
        let Some(gs) = named(self.doc, res, "ExtGState")(name).map(|o| self.doc.resolve(&o)) else {
            return;
        };
        let Some(d) = gs.as_dict() else { return };
        for (k, v) in &d.0 {
            let v = self.doc.resolve(v);
            match k.as_str() {
                "LW" => self.st.style.width = v.as_f64().unwrap_or(1.0),
                "LC" => self.st.style.cap = v.as_i64().unwrap_or(0) as u8,
                "LJ" => self.st.style.join = v.as_i64().unwrap_or(0) as u8,
                "ML" => self.st.style.miter = v.as_f64().unwrap_or(10.0),
                "D" => {
                    if let Obj::Array(a) = &v {
                        self.st.style.dash =
                            Arc::new(a.first().map(|x| self.doc.numbers(x)).unwrap_or_default());
                        self.st.style.phase = a.get(1).and_then(Obj::as_f64).unwrap_or(0.0);
                    }
                }
                "BM" => {
                    let first = match &v {
                        Obj::Array(a) => a.first().and_then(Obj::as_name).map(str::to_owned),
                        o => o.as_name().map(str::to_owned),
                    };
                    self.st.blend = raster::Blend::named(first.as_deref().unwrap_or("Normal"));
                }
                "SMask" if self.text.is_some() => {}
                "SMask" => match &v {
                    Obj::Dict(m) => {
                        let bounds = self.st.before_mask.as_ref().unwrap_or(&self.st.clip).bounds;
                        if let Some(mask) = self.soft_mask(m, bounds) {
                            let before = self
                                .st
                                .before_mask
                                .take()
                                .unwrap_or_else(|| self.st.clip.clone());
                            self.st.clip = raster::clip_by_mask(&before, &mask);
                            self.st.before_mask = Some(before);
                        }
                    }
                    _ => {
                        if let Some(before) = self.st.before_mask.take() {
                            self.st.clip = before;
                        }
                    }
                },
                "CA" => self.st.stroke_alpha = v.as_f64().unwrap_or(1.0) as f32,
                "ca" => self.st.fill_alpha = v.as_f64().unwrap_or(1.0) as f32,
                "Font" => {
                    if let Obj::Array(a) = &v {
                        if let Some(Obj::Ref(r)) = a.first() {
                            self.st.font = Some(self.font(*r, None));
                        }
                        self.st.size = a.get(1).and_then(Obj::as_f64).unwrap_or(self.st.size);
                    }
                }
                _ => {}
            }
        }
    }

    /// Where a form's box falls on the page, within `within` (all of that
    /// where it has none). A group drawn by itself needs no more pixels.
    fn form_bounds(&self, d: &Dict, within: Bounds) -> Bounds {
        let within = within.intersect(&self.pix.bounds());
        let bbox = self.doc.numbers(&self.doc.get(d, "BBox"));
        if bbox.len() < 4 {
            return within;
        }
        let m =
            obj_matrix(&self.doc.numbers(&self.doc.get(d, "Matrix"))).unwrap_or(raster::IDENTITY);
        let ctm = raster::mul(&m, &self.st.ctm);
        let corners = [
            (bbox[0], bbox[1]),
            (bbox[2], bbox[1]),
            (bbox[2], bbox[3]),
            (bbox[0], bbox[3]),
        ];
        Bounds::of(corners.into_iter().map(|(x, y)| raster::apply(&ctm, x, y))).intersect(&within)
    }

    /// A soft mask's group drawn (§11.6.5.2), as coverage over `within`:
    /// its luminosity over the backdrop colour, or its alpha.
    fn soft_mask(&mut self, m: &Dict, within: Bounds) -> Option<Mask> {
        if self.depth > 8 {
            return None;
        }
        let Obj::Stream(g) = self.doc.get(m, "G") else {
            return None;
        };
        let luminosity = self.doc.get(m, "S").as_name() != Some("Alpha");
        // the backdrop: the colour given (in the group's space), else black
        let backdrop = luminosity.then(|| {
            let group = self.doc.get_dict(&g.dict, "Group").unwrap_or_default();
            let sp = space(self.doc, &self.doc.get(&group, "CS"), &|_| None, 0);
            let bc = self.doc.numbers(&self.doc.get(m, "BC"));
            if bc.len() == sp.n() && !bc.is_empty() {
                sp.rgb(&bc)
            } else {
                [0; 3]
            }
        });
        // drawn over the group's box only, where outside it masks all (a
        // backdrop not black lets some through everywhere)
        let b = match backdrop {
            Some(c) if c != [0; 3] => within.intersect(&self.pix.bounds()),
            _ => self.form_bounds(&g.dict, within),
        };
        if b.is_empty() {
            return Some(Mask {
                bounds: b,
                alpha: Vec::new(),
            });
        }
        let (w, h) = ((b.x1 - b.x0) as u32, (b.y1 - b.y0) as u32);
        let mut off = match backdrop {
            Some(c) => {
                let mut p = Pixmap::new(w, h);
                for px in p.data.as_chunks_mut::<4>().0 {
                    px[..3].copy_from_slice(&c);
                }
                p
            }
            None => Pixmap::clear(w, h),
        };
        let content = self.doc.stream_bytes(&g);
        let res = self.doc.get_dict(&g.dict, "Resources").unwrap_or_default();
        {
            let mut r = Renderer::new(self.doc, &mut off, shifted(&self.st.ctm, b));
            r.depth = self.depth + 1;
            r.off = self.off.clone();
            r.form(&content, &g.dict, &res, None);
        }
        let alpha = off
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                if luminosity {
                    ((p[0] as u32 * 77 + p[1] as u32 * 151 + p[2] as u32 * 28) >> 8) as u8
                } else {
                    p[3]
                }
            })
            .collect();
        Some(Mask { bounds: b, alpha })
    }

    /// A transparency group (§11.4.7): drawn by itself (over its box, as
    /// far as the clip leaves it), then put down whole, at the state's
    /// opacity and blend.
    fn group(&mut self, content: &[u8], d: &Dict, res: &Dict) {
        let b = self.form_bounds(d, self.st.clip.bounds);
        if b.is_empty() {
            return;
        }
        let (w, h) = ((b.x1 - b.x0) as u32, (b.y1 - b.y0) as u32);
        let mut off = Pixmap::clear(w, h);
        {
            let mut r = Renderer::new(self.doc, &mut off, shifted(&self.st.ctm, b));
            r.depth = self.depth + 1;
            r.off = self.off.clone();
            r.st.fill = self.st.fill.clone();
            r.st.stroke = self.st.stroke.clone();
            r.form(content, d, res, None);
        }
        let mask = Mask {
            bounds: b,
            alpha: vec![255; (w * h) as usize],
        };
        let each = |x: i32, y: i32| {
            let p = &off.data[(((y - b.y0) as u32 * w + (x - b.x0) as u32) * 4) as usize..][..4];
            if p[3] == 0 {
                return None;
            }
            let un = |c: u8| ((c as u32 * 255 + p[3] as u32 / 2) / p[3] as u32).min(255) as u8;
            Some([un(p[0]), un(p[1]), un(p[2]), p[3]])
        };
        self.pix.blend = self.st.blend;
        let clip = self.st.clip.clone();
        self.pix
            .paint(&mask, &clip, &Paint::Each(&each), self.st.fill_alpha);
    }

    fn font(&self, r: Ref, dict: Option<&Dict>) -> Arc<Font> {
        if let Some(f) = self.doc.fonts.lock().unwrap().get(&r) {
            return f.clone();
        }
        let d = dict
            .cloned()
            .or_else(|| self.doc.object(r.0).as_dict().cloned())
            .unwrap_or_default();
        let f = Arc::new(Font::load(self.doc, &d));
        self.doc.fonts.lock().unwrap().insert(r, f.clone());
        f
    }

    fn set_font(&mut self, name: &str, size: f64, res: &Dict) {
        self.st.size = size;
        let Some(fonts) = self.doc.get_dict(res, "Font") else {
            return;
        };
        match fonts.get(name) {
            Some(Obj::Ref(r)) => self.st.font = Some(self.font(*r, None)),
            Some(Obj::Dict(d)) => self.st.font = Some(Arc::new(Font::load(self.doc, d))),
            _ => {}
        }
    }

    fn show(&mut self, s: &[u8], res: &Dict) {
        let Some(font) = self.st.font.clone() else {
            return;
        };
        let (size, th, rise) = (self.st.size, self.st.hscale, self.st.rise);
        let vertical = font.vertical();
        for (code, space, raw) in font.codes(s) {
            let w0 = font.width(code);
            let trm = raster::mul(&[size * th, 0.0, 0.0, size, 0.0, rise], &self.tm);
            // (vertical: the glyph hung from its middle)
            let trm = if vertical {
                raster::mul(
                    &[
                        1.0,
                        0.0,
                        0.0,
                        1.0,
                        -w0 / 2.0 * size * th / (size * th).max(1e-9),
                        -0.88,
                    ],
                    &trm,
                )
            } else {
                trm
            };
            if self.text.is_some() {
                if self.hidden.is_none()
                    && let Some(t) = font.unicode(raw, code)
                {
                    // its box: its advance across, the font's ascent to descent
                    let m = raster::mul(&trm, &self.st.ctm);
                    let w = if w0 > 0.0 { w0 } else { 0.5 };
                    let pts = [
                        (0.0, font.descent),
                        (w, font.descent),
                        (w, font.ascent),
                        (0.0, font.ascent),
                    ]
                    .map(|(x, y)| raster::apply(&m, x, y));
                    let b = |f: fn(f64, f64) -> f64, k: usize| {
                        pts.iter().map(|p| if k == 0 { p.0 } else { p.1 }).fold(
                            if f(0.0, 1.0) == 0.0 {
                                f64::MAX
                            } else {
                                f64::MIN
                            },
                            f,
                        ) as f32
                    };
                    let rect = [
                        b(f64::min, 0),
                        b(f64::min, 1),
                        b(f64::max, 0),
                        b(f64::max, 1),
                    ];
                    if let Some(out) = self.text.as_mut() {
                        out.push(TextChar { text: t, rect });
                    }
                }
            } else if self.st.mode != 3 && self.st.mode != 7 && self.hidden.is_none() {
                self.glyph(&font, code, &trm, res);
            } else if self.st.mode == 7 {
                self.glyph_clip(&font, code, &trm);
            }
            let extra = self.st.char_spacing + if space { self.st.word_spacing } else { 0.0 };
            if vertical {
                let ty = -size + extra;
                self.tm = raster::mul(&[1.0, 0.0, 0.0, 1.0, 0.0, ty], &self.tm);
            } else {
                let tx = (w0 * size + extra) * th;
                self.tm = raster::mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], &self.tm);
            }
        }
    }

    fn glyph_clip(&mut self, font: &Font, code: u32, trm: &Matrix) {
        if let Some(p) = font.glyph(code) {
            let m = raster::mul(&raster::mul(&font.matrix, trm), &self.st.ctm);
            self.text_clip
                .extend(p.transformed(&m).flatten(0.15).into_iter().map(|p| p.0));
        }
    }

    fn glyph(&mut self, font: &Font, code: u32, trm: &Matrix, res: &Dict) {
        if let Program::Type3 { resources, .. } = &font.program {
            let Some(proc_) = font.proc(self.doc, code) else {
                return;
            };
            if self.depth > 8 {
                return;
            }
            let res = resources.clone().unwrap_or_else(|| res.clone());
            let content = self.doc.stream_bytes(&proc_);
            let saved = (
                self.st.clone(),
                self.tm,
                self.tlm,
                self.path.clone(),
                self.base,
            );
            self.st.ctm = raster::mul(&raster::mul(&font.matrix, trm), &self.st.ctm);
            let forced = self.forced;
            // (its colour the text's: a glyph that sets one keeps it)
            self.depth += 1;
            self.run(&content, &res);
            self.depth -= 1;
            self.forced = forced;
            (self.st, self.tm, self.tlm, self.path, self.base) = saved;
            return;
        }
        let Some(p) = font.glyph(code) else { return };
        let to_user = raster::mul(&font.matrix, trm);
        let mode = self.st.mode;
        if matches!(mode, 0 | 2 | 4 | 6) {
            let dev = raster::mul(&to_user, &self.st.ctm);
            let polys: Vec<Vec<(f64, f64)>> = p
                .transformed(&dev)
                .flatten(0.1)
                .into_iter()
                .map(|p| p.0)
                .collect();
            if mode >= 4 {
                self.text_clip.extend(polys.iter().cloned());
            }
            let area = self.st.clip.bounds.intersect(&self.pix.bounds());
            let mask = raster::coverage(&polys, false, area);
            let (clip, alpha, ink) = (
                self.st.clip.clone(),
                self.st.fill_alpha,
                self.st.fill.clone(),
            );
            self.with_paint(&ink, res, |pix, paint| {
                pix.paint(&mask, &clip, paint, alpha)
            });
        }
        if matches!(mode, 1 | 2 | 5 | 6) {
            let user = p.transformed(&to_user);
            let ctm = self.st.ctm;
            self.stroke_path(&user, &ctm, res);
        }
        if matches!(mode, 5) {
            let dev = raster::mul(&to_user, &self.st.ctm);
            self.text_clip
                .extend(p.transformed(&dev).flatten(0.15).into_iter().map(|p| p.0));
        }
    }

    fn do_xobject(&mut self, name: &str, res: &Dict) {
        let Some(o) = named(self.doc, res, "XObject")(name) else {
            return;
        };
        let r = if let Obj::Ref(r) = o { Some(r) } else { None };
        let Obj::Stream(s) = self.doc.resolve(&o) else {
            return;
        };
        // (in a layer that's off)
        if let Some(Obj::Ref(oc)) = s.dict.get("OC")
            && self.oc_off(*oc)
        {
            return;
        }
        match s.dict.name("Subtype") {
            Some("Image") => {
                if self.hidden.is_some() || self.text.is_some() {
                    return;
                }
                // read at the size it's shown (averaged down, as it'd be drawn)
                let (w, h) = image::size(self.doc, &s.dict);
                let shrink = image::factor(w, h, image::shown(&self.st.ctm));
                let read = || {
                    let named = named(self.doc, res, "ColorSpace");
                    image::load(self.doc, &s.dict, &s.data, &named, 0, shrink).ok()
                };
                let img = match r {
                    Some(r) => image::cached(&self.doc.images, r, shrink, read),
                    None => read().map(Arc::new),
                };
                match img {
                    Some(img) => self.draw_image(&img, res),
                    None => {
                        // (one ter can't read: its place shown)
                        let ctm = self.st.ctm;
                        let poly: Vec<(f64, f64)> =
                            [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
                                .iter()
                                .map(|&(x, y)| raster::apply(&ctm, x, y))
                                .collect();
                        let mask = raster::coverage(&[poly], false, self.st.clip.bounds);
                        self.pix
                            .paint(&mask, &self.st.clip, &Paint::Solid([220, 220, 220]), 1.0);
                    }
                }
            }
            Some("Form") => {
                if self.depth > 12 {
                    return;
                }
                // (an optional one that's off)

                let content = self.doc.stream_bytes(&s);
                let form_res = self
                    .doc
                    .get_dict(&s.dict, "Resources")
                    .unwrap_or_else(|| res.clone());
                // a group shown see-through, or blended: drawn by itself first
                let group = self
                    .doc
                    .get_dict(&s.dict, "Group")
                    .is_some_and(|g| g.name("S") == Some("Transparency"));
                if group
                    && self.text.is_none()
                    && (self.st.fill_alpha < 1.0 || self.st.blend != raster::Blend::Normal)
                    && self.depth < 8
                {
                    self.group(&content, &s.dict, &form_res);
                } else {
                    self.form(&content, &s.dict, &form_res, None);
                }
            }
            _ => {}
        }
    }

    /// A form's content in its box, `extra` before its matrix.
    fn form(&mut self, content: &[u8], d: &Dict, res: &Dict, extra: Option<Matrix>) {
        let saved = (
            self.st.clone(),
            self.saved.len(),
            self.base,
            self.path.clone(),
            self.tm,
            self.tlm,
        );
        let m =
            obj_matrix(&self.doc.numbers(&self.doc.get(d, "Matrix"))).unwrap_or(raster::IDENTITY);
        let m = match extra {
            Some(e) => raster::mul(&m, &e),
            None => m,
        };
        self.st.ctm = raster::mul(&m, &self.st.ctm);
        self.base = self.st.ctm;
        let bbox = self.doc.numbers(&self.doc.get(d, "BBox"));
        if bbox.len() >= 4 {
            let ctm = self.st.ctm;
            let b = [
                (bbox[0], bbox[1]),
                (bbox[2], bbox[1]),
                (bbox[2], bbox[3]),
                (bbox[0], bbox[3]),
            ]
            .map(|(x, y)| raster::apply(&ctm, x, y));
            self.st.clip = raster::clip_with(&self.st.clip, &[b.to_vec()], false);
        }
        self.path = Path::default();
        self.depth += 1;
        self.run(content, res);
        self.depth -= 1;
        self.saved.truncate(saved.1);
        (self.st, self.base, self.path, self.tm, self.tlm) =
            (saved.0, saved.2, saved.3, saved.4, saved.5);
    }

    fn draw_image(&mut self, img: &Image, res: &Dict) {
        if self.text.is_some() {
            return;
        }
        let (ctm, clip, alpha) = (self.st.ctm, self.st.clip.clone(), self.st.fill_alpha);
        if img.stencil {
            let ink = self.st.fill.clone();
            self.with_paint(&ink, res, |pix, paint| {
                image::draw(pix, img, &ctm, &clip, alpha, Some(paint))
            });
        } else {
            image::draw(self.pix, img, &ctm, &clip, alpha, None);
        }
    }

    fn sh(&mut self, name: &str, res: &Dict) {
        if self.text.is_some() {
            return;
        }
        if self.hidden.is_some() {
            return;
        }
        let Some(o) = named(self.doc, res, "Shading")(name) else {
            return;
        };
        let named = named(self.doc, res, "ColorSpace");
        let Some(sh) = Shading::load(self.doc, &o, &named) else {
            return;
        };
        let Some(inv) = raster::invert(&self.st.ctm) else {
            return;
        };
        // over the clip (or the shading's box)
        let area = self.st.clip.bounds.intersect(&self.pix.bounds());
        if area.is_empty() {
            return;
        }
        let mask = match sh.bbox {
            Some(b) => {
                let ctm = self.st.ctm;
                let p = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])]
                    .map(|(x, y)| raster::apply(&ctm, x, y));
                raster::coverage(&[p.to_vec()], false, area)
            }
            None => Mask {
                bounds: area,
                alpha: vec![255; ((area.x1 - area.x0) * (area.y1 - area.y0)) as usize],
            },
        };
        let clip = self.st.clip.clone();
        let alpha = self.st.fill_alpha;
        if let Some(tris) = sh.triangles() {
            let ctm = self.st.ctm;
            for t in tris {
                let dev: Vec<(f64, f64)> =
                    t.iter().map(|v| raster::apply(&ctm, v.0, v.1)).collect();
                let m = raster::coverage(&[dev], false, mask.bounds);
                let each = |x: i32, y: i32| {
                    let (u, v) = raster::apply(&inv, x as f64 + 0.5, y as f64 + 0.5);
                    // (just outside: its nearest corner's)
                    shading::in_triangle(t, u, v)
                        .or(Some(t[0].2))
                        .map(|c| [c[0], c[1], c[2], 255])
                };
                self.pix.paint(&m, &clip, &Paint::Each(&each), alpha);
            }
            return;
        }
        let each = |x: i32, y: i32| {
            let (u, v) = raster::apply(&inv, x as f64 + 0.5, y as f64 + 0.5);
            sh.at(u, v).map(|c| [c[0], c[1], c[2], 255])
        };
        self.pix.paint(&mask, &clip, &Paint::Each(&each), alpha);
    }

    /// `BI` … `ID`: the image's dictionary; its data follows to `EI`.
    fn inline_image(&mut self, p: &mut Parser, res: &Dict) {
        let mut d = Dict::default();
        loop {
            match p.lex.next() {
                Tok::Name(k) => {
                    let t = p.lex.next();
                    let v = p.object_from(t, 0).unwrap_or(Obj::Null);
                    // (an abbreviated space or filter: as named in the resources, or spelled out)
                    d.set(&k, v);
                }
                Tok::Word(b"ID") | Tok::End => break,
                _ => {}
            }
        }
        let b = p.lex.b;
        let start = p.lex.pos + 1;
        // its end: `EI` alone, after white space
        let mut end = start;
        let mut found = b.len();
        while end + 2 <= b.len() {
            if &b[end..end + 2] == b"EI"
                && (end == 0 || crate::object::is_white(b[end - 1]))
                && b.get(end + 2).is_none_or(|&c| crate::object::is_white(c))
            {
                found = end;
                break;
            }
            end += 1;
        }
        let data = &b[start.min(b.len())..found.saturating_sub(1).max(start).min(b.len())];
        p.lex.pos = (found + 2).min(b.len());
        if self.hidden.is_some() || self.text.is_some() {
            return;
        }
        // an abbreviated or named colour space
        let named = |n: &str| -> Option<Obj> {
            match n {
                "G" => Some(Obj::Name("DeviceGray".into())),
                "RGB" => Some(Obj::Name("DeviceRGB".into())),
                "CMYK" => Some(Obj::Name("DeviceCMYK".into())),
                "I" => Some(Obj::Name("Indexed".into())),
                _ => named(self.doc, res, "ColorSpace")(n),
            }
        };
        let mut full = d.clone();
        if let Some(cs) = d.get("CS").cloned() {
            full.set("ColorSpace", cs);
        }
        if let Ok(img) = image::load(self.doc, &full, data, &named, 0, 1) {
            self.draw_image(&img, res);
        }
    }

    fn marked_begin(&mut self, args: &[Obj], res: &Dict) {
        self.marked += 1;
        if self.hidden.is_some() {
            return;
        }
        if let [Obj::Name(tag), prop, ..] = args {
            if tag != "OC" {
                return;
            }
            let r = match prop {
                Obj::Name(n) => self
                    .doc
                    .get_dict(res, "Properties")
                    .and_then(|p| p.get(n).cloned()),
                o => Some(o.clone()),
            };
            let Some(Obj::Ref(r)) = r else { return };
            if self.oc_off(r) {
                self.hidden = Some(self.marked);
            }
        }
    }

    /// Whether optional content `r` (a group, or a membership
    /// dictionary) is off, as the document's default configuration has it.
    fn oc_off(&self, r: Ref) -> bool {
        let ocg = self.doc.object(r.0);
        match ocg.as_dict().and_then(|d| d.name("Type")) {
            Some("OCMD") => {
                let d = ocg.as_dict().unwrap();
                let ocgs: Vec<Ref> = match d.get("OCGs") {
                    Some(Obj::Ref(x)) => vec![*x],
                    Some(Obj::Array(a)) => a
                        .iter()
                        .filter_map(|o| if let Obj::Ref(x) = o { Some(*x) } else { None })
                        .collect(),
                    _ => Vec::new(),
                };
                match d.name("P").unwrap_or("AnyOn") {
                    "AllOn" => ocgs.iter().any(|g| self.off.contains(g)),
                    "AnyOff" => !ocgs.iter().any(|g| self.off.contains(g)),
                    "AllOff" => !ocgs.iter().all(|g| self.off.contains(g)),
                    _ => !ocgs.is_empty() && ocgs.iter().all(|g| self.off.contains(g)),
                }
            }
            _ => self.off.contains(&r),
        }
    }

    fn marked_end(&mut self) {
        if self.hidden == Some(self.marked) {
            self.hidden = None;
        }
        self.marked = self.marked.saturating_sub(1);
    }

    pub fn run(&mut self, content: &[u8], res: &Dict) {
        let mut p = Parser::new(content, 0, false);
        let mut args: Vec<Obj> = Vec::new();
        loop {
            self.ops += 1;
            if self.ops > MAX_OPS {
                return;
            }
            let t = p.lex.next();
            let op: &[u8] = match t {
                Tok::End => break,
                Tok::Word(w) if !matches!(w, b"true" | b"false" | b"null") => w,
                t => {
                    if let Some(o) = p.object_from(t, 0) {
                        args.push(o);
                        if args.len() > 4096 {
                            args.clear();
                        }
                    }
                    continue;
                }
            };
            self.op(op, &args, res, &mut p);
            args.clear();
        }
    }

    fn op(&mut self, op: &[u8], a: &[Obj], res: &Dict, p: &mut Parser) {
        self.pix.blend = self.st.blend;
        let n = |i: usize| a.get(i).and_then(Obj::as_f64).unwrap_or(0.0);
        let ctm_pt = |x: f64, y: f64| (x, y);
        match op {
            b"q" => {
                if self.saved.len() < 256 {
                    self.saved.push(self.st.clone());
                }
            }
            b"Q" => {
                if let Some(s) = self.saved.pop() {
                    self.st = s;
                }
            }
            b"cm" => {
                if a.len() >= 6 {
                    self.st.ctm = raster::mul(&[n(0), n(1), n(2), n(3), n(4), n(5)], &self.st.ctm);
                }
            }
            b"w" => self.st.style.width = n(0),
            b"J" => self.st.style.cap = n(0) as u8,
            b"j" => self.st.style.join = n(0) as u8,
            b"M" => self.st.style.miter = n(0),
            b"d" => {
                self.st.style.dash = Arc::new(a.first().map(Obj::numbers).unwrap_or_default());
                self.st.style.phase = n(1);
            }
            b"gs" => {
                if let Some(Obj::Name(g)) = a.first() {
                    self.ext_gstate(g, res);
                }
            }
            b"ri" | b"i" => {}
            b"m" => {
                let pt = ctm_pt(n(0), n(1));
                self.path.segs.push(Seg::Move(pt.0, pt.1));
                (self.at, self.start) = (pt, pt);
            }
            b"l" => {
                self.path.segs.push(Seg::Line(n(0), n(1)));
                self.at = (n(0), n(1));
            }
            b"c" => {
                self.path
                    .segs
                    .push(Seg::Cubic(n(0), n(1), n(2), n(3), n(4), n(5)));
                self.at = (n(4), n(5));
            }
            b"v" => {
                self.path
                    .segs
                    .push(Seg::Cubic(self.at.0, self.at.1, n(0), n(1), n(2), n(3)));
                self.at = (n(2), n(3));
            }
            b"y" => {
                self.path
                    .segs
                    .push(Seg::Cubic(n(0), n(1), n(2), n(3), n(2), n(3)));
                self.at = (n(2), n(3));
            }
            b"h" => {
                self.path.segs.push(Seg::Close);
                self.at = self.start;
            }
            b"re" => {
                let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                self.path.segs.extend([
                    Seg::Move(x, y),
                    Seg::Line(x + w, y),
                    Seg::Line(x + w, y + h),
                    Seg::Line(x, y + h),
                    Seg::Close,
                ]);
                (self.at, self.start) = ((x, y), (x, y));
            }
            b"S" | b"s" => {
                if op == b"s" {
                    self.path.segs.push(Seg::Close);
                }
                let (path, ctm) = (self.path.clone(), self.st.ctm);
                self.stroke_path(&path, &ctm, res);
                self.end_path();
            }
            b"f" | b"F" | b"f*" => {
                self.fill_path(op == b"f*", res);
                self.end_path();
            }
            b"B" | b"B*" | b"b" | b"b*" => {
                if op[0] == b'b' {
                    self.path.segs.push(Seg::Close);
                }
                self.fill_path(op.ends_with(b"*"), res);
                let (path, ctm) = (self.path.clone(), self.st.ctm);
                self.stroke_path(&path, &ctm, res);
                self.end_path();
            }
            b"n" => self.end_path(),
            b"W" => self.pending_clip = Some(false),
            b"W*" => self.pending_clip = Some(true),
            b"BT" => {
                self.tm = raster::IDENTITY;
                self.tlm = raster::IDENTITY;
                self.text_clip.clear();
            }
            b"ET" => {
                if self.st.mode >= 4 {
                    let polys = std::mem::take(&mut self.text_clip);
                    self.st.clip = raster::clip_with(&self.st.clip, &polys, false);
                }
            }
            b"Tc" => self.st.char_spacing = n(0),
            b"Tw" => self.st.word_spacing = n(0),
            b"Tz" => self.st.hscale = n(0) / 100.0,
            b"TL" => self.st.leading = n(0),
            b"Ts" => self.st.rise = n(0),
            b"Tr" => self.st.mode = n(0) as i64,
            b"Tf" => {
                if let Some(Obj::Name(f)) = a.first() {
                    self.set_font(f, n(1), res);
                }
            }
            b"Td" => {
                self.tlm = raster::mul(&[1.0, 0.0, 0.0, 1.0, n(0), n(1)], &self.tlm);
                self.tm = self.tlm;
            }
            b"TD" => {
                self.st.leading = -n(1);
                self.tlm = raster::mul(&[1.0, 0.0, 0.0, 1.0, n(0), n(1)], &self.tlm);
                self.tm = self.tlm;
            }
            b"Tm" => {
                if a.len() >= 6 {
                    self.tlm = [n(0), n(1), n(2), n(3), n(4), n(5)];
                    self.tm = self.tlm;
                }
            }
            b"T*" => {
                self.tlm = raster::mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -self.st.leading], &self.tlm);
                self.tm = self.tlm;
            }
            b"Tj" => {
                if let Some(Obj::Str(s)) = a.first() {
                    self.show(s, res);
                }
            }
            b"'" => {
                self.op(b"T*", &[], res, p);
                if let Some(Obj::Str(s)) = a.first() {
                    self.show(s, res);
                }
            }
            b"\"" => {
                self.st.word_spacing = n(0);
                self.st.char_spacing = n(1);
                self.op(b"T*", &[], res, p);
                if let Some(Obj::Str(s)) = a.get(2) {
                    self.show(s, res);
                }
            }
            b"TJ" => {
                if let Some(Obj::Array(items)) = a.first() {
                    let vertical = self.st.font.as_ref().is_some_and(|f| f.vertical());
                    for it in items {
                        match it {
                            Obj::Str(s) => self.show(s, res),
                            o => {
                                if let Some(v) = o.as_f64() {
                                    let d = -v / 1000.0 * self.st.size;
                                    let m = if vertical {
                                        [1.0, 0.0, 0.0, 1.0, 0.0, d]
                                    } else {
                                        [1.0, 0.0, 0.0, 1.0, d * self.st.hscale, 0.0]
                                    };
                                    self.tm = raster::mul(&m, &self.tm);
                                }
                            }
                        }
                    }
                }
            }
            b"d0" | b"d1" => {
                // a glyph of a Type 3 font that says it has no colour of its own
                if op == b"d1" && self.forced.is_none() {
                    let c = match &self.st.fill {
                        Ink::Color(sp, c) => sp.rgb(c),
                        Ink::Pattern(_, u) => u.unwrap_or([0; 3]),
                    };
                    self.forced = Some(c);
                }
            }
            b"CS" | b"cs" => {
                if self.forced.is_none()
                    && let Some(o) = a.first()
                {
                    self.set_space(op == b"CS", o, res);
                }
            }
            b"SC" | b"SCN" | b"sc" | b"scn" => {
                if self.forced.is_none() {
                    self.set_color(op[0] == b'S', a, res);
                }
            }
            b"G" | b"g" | b"RG" | b"rg" | b"K" | b"k" => {
                if self.forced.is_none() {
                    let sp = match op {
                        b"G" | b"g" => Space::Gray,
                        b"RG" | b"rg" => Space::Rgb,
                        _ => Space::Cmyk,
                    };
                    let ink = Ink::Color(Arc::new(sp), a.iter().filter_map(Obj::as_f64).collect());
                    if op[0].is_ascii_uppercase() {
                        self.st.stroke = ink;
                    } else {
                        self.st.fill = ink;
                    }
                }
            }
            b"sh" => {
                if let Some(Obj::Name(s)) = a.first() {
                    self.sh(s, res);
                }
            }
            b"Do" => {
                if let Some(Obj::Name(x)) = a.first() {
                    self.do_xobject(x, res);
                }
            }
            b"BI" => self.inline_image(p, res),
            b"BMC" => {
                self.marked += 1;
            }
            b"BDC" => self.marked_begin(a, res),
            b"EMC" => self.marked_end(),
            _ => {}
        }
    }
}

struct Tile {
    pix: Pixmap,
    x0: f64,
    y0: f64,
    xstep: f64,
    ystep: f64,
    sx: f64,
    sy: f64,
}

impl Tile {
    /// The cell's colour at a point of pattern space (straight alpha).
    fn at(&self, u: f64, v: f64) -> Option<[u8; 4]> {
        let cu = (u - self.x0).rem_euclid(self.xstep);
        let cv = (v - self.y0).rem_euclid(self.ystep);
        let x = ((cu * self.sx) as u32).min(self.pix.width - 1);
        let y = (((self.ystep - cv) * self.sy) as u32).min(self.pix.height - 1);
        let p = &self.pix.data[((y * self.pix.width + x) * 4) as usize..][..4];
        if p[3] == 0 {
            return None;
        }
        let un = |c: u8| ((c as u32 * 255 + p[3] as u32 / 2) / p[3] as u32).min(255) as u8;
        Some([un(p[0]), un(p[1]), un(p[2]), p[3]])
    }
}

/// The matrix from a page's space to pixels at `scale` pixels a point,
/// turned as the page is.
pub fn page_matrix(page: &PageInfo, scale: f64) -> (Matrix, u32, u32) {
    let c = page.crop;
    let (w, h) = (c[2] - c[0], c[3] - c[1]);
    let s = scale;
    let (m, pw, ph) = match page.rotate {
        90 => ([0.0, s, s, 0.0, -s * c[1], -s * c[0]], h, w),
        180 => ([-s, 0.0, 0.0, s, s * c[2], -s * c[1]], w, h),
        270 => ([0.0, -s, -s, 0.0, s * c[3], s * c[2]], h, w),
        _ => ([s, 0.0, 0.0, -s, -s * c[0], s * c[3]], w, h),
    };
    (
        m,
        (pw * s).round().max(1.0) as u32,
        (ph * s).round().max(1.0) as u32,
    )
}

/// Page `i`'s text, in the order it's drawn.
pub fn text(doc: &Document, i: usize) -> Vec<TextChar> {
    let mut pix = Pixmap::clear(1, 1);
    let mut out = Vec::new();
    if let Some(page) = doc.pages.get(i) {
        let (ctm, _, _) = page_matrix(page, 1.0);
        let mut r = Renderer::new(doc, &mut pix, ctm);
        r.text = Some(Vec::new());
        run_page(&mut r, doc, page, ctm);
        out = r.text.take().unwrap_or_default();
    }
    out
}

/// Page `i` drawn at `scale` pixels a point.
pub fn render(doc: &Document, i: usize, scale: f64) -> Option<Pixmap> {
    let page = doc.pages.get(i)?;
    let (_, w, h) = page_matrix(page, scale);
    render_area(
        doc,
        i,
        scale,
        Bounds {
            x0: 0,
            y0: 0,
            x1: w as i32,
            y1: h as i32,
        },
    )
}

/// The pixels `area` of page `i` drawn at `scale` (as [`render`] would draw
/// them, all of it).
pub fn render_area(doc: &Document, i: usize, scale: f64, area: Bounds) -> Option<Pixmap> {
    let page = doc.pages.get(i)?;
    let (ctm, _, _) = page_matrix(page, scale);
    if area.is_empty() {
        return None;
    }
    let ctm = shifted(&ctm, area);
    let mut pix = Pixmap::new((area.x1 - area.x0) as u32, (area.y1 - area.y0) as u32);
    {
        let mut r = Renderer::new(doc, &mut pix, ctm);
        run_page(&mut r, doc, page, ctm);
    }
    Some(pix)
}

/// A page's content, then its annotations' appearances, within its crop box.
fn run_page(r: &mut Renderer, doc: &Document, page: &PageInfo, ctm: Matrix) {
    let content: Vec<u8> = match doc.get(&page.dict, "Contents") {
        Obj::Stream(s) => doc.stream_bytes(&s),
        Obj::Array(parts) => {
            let mut all = Vec::new();
            for p in parts {
                if let Obj::Stream(s) = doc.resolve(&p) {
                    all.extend(doc.stream_bytes(&s));
                    all.push(b'\n');
                }
            }
            all
        }
        _ => Vec::new(),
    };
    // (the crop box clips)
    let c = page.crop;
    let b = [(c[0], c[1]), (c[2], c[1]), (c[2], c[3]), (c[0], c[3])]
        .map(|(x, y)| raster::apply(&ctm, x, y));
    r.st.clip = raster::clip_with(&r.st.clip, &[b.to_vec()], false);
    let res = page.resources.clone();
    r.run(&content, &res);
    r.saved.clear();
    let base = r.st.clone();
    if let Obj::Array(annots) = doc.get(&page.dict, "Annots") {
        for a in annots {
            r.st = base.clone();
            r.st.ctm = ctm;
            r.base = ctm;
            annotation(r, &doc.resolve(&a));
        }
    }
}

fn annotation(r: &mut Renderer, a: &Obj) {
    let doc = r.doc;
    let Some(d) = a.as_dict() else { return };
    let flags = doc.get(d, "F").as_i64().unwrap_or(0);
    // hidden, or not for showing
    if flags & 2 != 0 || flags & 32 != 0 || d.name("Subtype") == Some("Popup") {
        return;
    }
    let Some(ap) = doc.get_dict(d, "AP") else {
        return;
    };
    let n = doc.get(&ap, "N");
    let s = match n {
        Obj::Stream(s) => s,
        Obj::Dict(states) => {
            let Some(state) = d.name("AS") else { return };
            match doc.get(&states, state) {
                Obj::Stream(s) => s,
                _ => return,
            }
        }
        _ => return,
    };
    let rect = doc.numbers(&doc.get(d, "Rect"));
    let bbox = doc.numbers(&doc.get(&s.dict, "BBox"));
    if rect.len() < 4 || bbox.len() < 4 {
        return;
    }
    // the box, through the form's matrix, fitted to the annotation's rectangle (§12.5.5)
    let m = obj_matrix(&doc.numbers(&doc.get(&s.dict, "Matrix"))).unwrap_or(raster::IDENTITY);
    let corners = [
        (bbox[0], bbox[1]),
        (bbox[2], bbox[1]),
        (bbox[2], bbox[3]),
        (bbox[0], bbox[3]),
    ]
    .map(|(x, y)| raster::apply(&m, x, y));
    let tb = Bounds::of(corners.iter().copied());
    let (bx0, by0) = corners
        .iter()
        .fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
    let (bx1, by1) = corners
        .iter()
        .fold((f64::MIN, f64::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
    let _ = tb;
    let (rx0, ry0, rx1, ry1) = (
        rect[0].min(rect[2]),
        rect[1].min(rect[3]),
        rect[0].max(rect[2]),
        rect[1].max(rect[3]),
    );
    let (sx, sy) = (
        if bx1 > bx0 {
            (rx1 - rx0) / (bx1 - bx0)
        } else {
            1.0
        },
        if by1 > by0 {
            (ry1 - ry0) / (by1 - by0)
        } else {
            1.0
        },
    );
    let fit = [sx, 0.0, 0.0, sy, rx0 - bx0 * sx, ry0 - by0 * sy];
    let content = doc.stream_bytes(&s);
    let res = doc.get_dict(&s.dict, "Resources").unwrap_or_default();
    r.form(&content, &s.dict, &res, Some(fit));
}
