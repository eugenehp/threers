//! Cut sheets: the parts laid out as tightly as they go, on one sheet or on
//! as many laser beds as they need, and written as SVG.
//!
//! Packing is MaxRects with the best-short-side rule: every part's box, kerf
//! and gap included, goes into whichever free rectangle it fills most
//! closely, turned a quarter if that fits better, and the free space is kept
//! as every maximal empty rectangle. With no bed, the sheet's width is
//! searched for the one that leaves the smallest sheet.

use super::{bounds2, offset_regions, BoxPart, PlanarRegion, EPS};

/// Colour of the outlines: pure red, what laser software takes for "cut".
pub const CUT_COLOR: &str = "#ff0000";
/// Colour of the living hinge's cuts: their own layer, for their own power.
pub const HINGE_COLOR: &str = "#00a000";
/// Colour of the labels: blue, a layer a cut job can leave off or engrave.
pub const LABEL_COLOR: &str = "#0000ff";

/// How to lay the parts out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetOptions {
    /// The laser's kerf, mm: every outline is grown by half of it.
    pub kerf: f64,
    /// Space between parts, mm.
    pub gap: f64,
    /// Space between the parts and a sheet's edge, mm.
    pub margin: f64,
    /// The laser bed, width and height in mm; `None` lays everything out on
    /// one sheet as small as it goes.
    pub bed: Option<[f64; 2]>,
    /// Parts may be turned a quarter.
    pub rotate: bool,
}

impl Default for SheetOptions {
    fn default() -> Self {
        SheetOptions {
            kerf: 0.15,
            gap: 3.0,
            margin: 5.0,
            bed: None,
            rotate: true,
        }
    }
}

/// A part on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedPart {
    /// Index into the parts.
    pub part: usize,
    /// Sheet coordinates in mm, `y` down as in SVG, kerf included.
    pub regions: Vec<PlanarRegion>,
    pub lines: Vec<Vec<[f64; 2]>>,
    pub label_at: [f64; 2],
    pub rotated: bool,
    /// The part's box on the sheet.
    pub bounds: [[f64; 2]; 2],
}

/// One sheet of parts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CutSheet {
    pub placed: Vec<PlacedPart>,
    pub width: f64,
    pub height: f64,
    /// A part larger than the bed, on a sheet of its own size.
    pub oversize: bool,
}

impl CutSheet {
    /// Share of the sheet the parts' wood takes, 0 to 1.
    pub fn utilisation(&self, parts: &[BoxPart]) -> f64 {
        let wood: f64 = self.placed.iter().map(|p| parts[p.part].area()).sum();
        wood / (self.width * self.height).max(EPS)
    }
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Rect {
    fn contains(&self, o: &Rect) -> bool {
        o.x >= self.x - EPS
            && o.y >= self.y - EPS
            && o.x + o.w <= self.x + self.w + EPS
            && o.y + o.h <= self.y + self.h + EPS
    }
}

/// MaxRects free space.
struct Bin {
    free: Vec<Rect>,
}

impl Bin {
    fn new(w: f64, h: f64) -> Self {
        Bin {
            free: vec![Rect {
                x: 0.0,
                y: 0.0,
                w,
                h,
            }],
        }
    }

    /// The best place for a `w × h` box, best short side first: where, and
    /// whether turned.
    fn find(&self, w: f64, h: f64, rotate: bool) -> Option<(Rect, bool)> {
        let mut best: Option<(f64, f64, Rect, bool)> = None;
        for f in &self.free {
            for (rw, rh, rot) in [(w, h, false), (h, w, true)] {
                if rot && !rotate {
                    continue;
                }
                if rw > f.w + EPS || rh > f.h + EPS {
                    continue;
                }
                let (dw, dh) = (f.w - rw, f.h - rh);
                let (short, long) = (dw.min(dh), dw.max(dh));
                // Ties go to the lower, then the further left.
                let better =
                    best.is_none_or(|(s, l, r, _)| (short, long, f.y, f.x) < (s, l, r.y, r.x));
                if better {
                    best = Some((
                        short,
                        long,
                        Rect {
                            x: f.x,
                            y: f.y,
                            w: rw,
                            h: rh,
                        },
                        rot,
                    ));
                }
            }
        }
        best.map(|(_, _, r, rot)| (r, rot))
    }

    fn place(&mut self, r: Rect) {
        let mut next = Vec::with_capacity(self.free.len() + 4);
        for f in self.free.drain(..) {
            let apart = r.x >= f.x + f.w - EPS
                || r.x + r.w <= f.x + EPS
                || r.y >= f.y + f.h - EPS
                || r.y + r.h <= f.y + EPS;
            if apart {
                next.push(f);
                continue;
            }
            if r.x > f.x + EPS {
                next.push(Rect { w: r.x - f.x, ..f });
            }
            if r.x + r.w < f.x + f.w - EPS {
                next.push(Rect {
                    x: r.x + r.w,
                    w: f.x + f.w - r.x - r.w,
                    ..f
                });
            }
            if r.y > f.y + EPS {
                next.push(Rect { h: r.y - f.y, ..f });
            }
            if r.y + r.h < f.y + f.h - EPS {
                next.push(Rect {
                    y: r.y + r.h,
                    h: f.y + f.h - r.y - r.h,
                    ..f
                });
            }
        }
        // Keep only the maximal ones.
        let keep: Vec<bool> = (0..next.len())
            .map(|i| {
                !(0..next.len()).any(|j| {
                    j != i && next[j].contains(&next[i]) && (!next[i].contains(&next[j]) || j < i)
                })
            })
            .collect();
        self.free = next
            .into_iter()
            .zip(keep)
            .filter(|(_, k)| *k)
            .map(|(r, _)| r)
            .collect();
    }
}

/// Where an item went: its index, its box in the bin, and whether turned.
type Placed = (usize, Rect, bool);

/// A part ready to place: grown by the kerf, and its box.
struct Item {
    part: usize,
    regions: Vec<PlanarRegion>,
    lines: Vec<Vec<[f64; 2]>>,
    b: [[f64; 2]; 2],
}

impl Item {
    fn size(&self) -> (f64, f64) {
        (self.b[1][0] - self.b[0][0], self.b[1][1] - self.b[0][1])
    }

    /// Onto a sheet with its box's corner at `(x, y)`, turned or not.
    fn place(&self, x: f64, y: f64, rotated: bool) -> PlacedPart {
        let b = self.b;
        // Upright, v up becomes y down. Turned, u runs down and v across:
        // a quarter turn of the upright layout on the sheet.
        let map = |p: &[f64; 2]| -> [f64; 2] {
            if rotated {
                [p[1] - b[0][1] + x, p[0] - b[0][0] + y]
            } else {
                [p[0] - b[0][0] + x, b[1][1] - p[1] + y]
            }
        };
        let (w, h) = self.size();
        let (w, h) = if rotated { (h, w) } else { (w, h) };
        PlacedPart {
            part: self.part,
            regions: self
                .regions
                .iter()
                .map(|r| PlanarRegion {
                    outer: r.outer.iter().map(map).collect(),
                    holes: r
                        .holes
                        .iter()
                        .map(|h| h.iter().map(map).collect())
                        .collect(),
                })
                .collect(),
            lines: self
                .lines
                .iter()
                .map(|l| l.iter().map(map).collect())
                .collect(),
            label_at: [x + 0.5 * w, y + 0.5 * h],
            rotated,
            bounds: [[x, y], [x + w, y + h]],
        }
    }
}

fn items(parts: &[BoxPart], o: &SheetOptions) -> Vec<Item> {
    let half = 0.5 * o.kerf.max(0.0);
    let mut out: Vec<Item> = parts
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.regions.is_empty())
        .map(|(i, p)| {
            let regions = offset_regions(&p.regions, half);
            let mut b = bounds2(&regions);
            for q in p.lines.iter().flatten() {
                for k in 0..2 {
                    b[0][k] = b[0][k].min(q[k]);
                    b[1][k] = b[1][k].max(q[k]);
                }
            }
            Item {
                part: i,
                regions,
                lines: p.lines.clone(),
                b,
            }
        })
        .collect();
    // Biggest first: what is hard to fit gets the most room to choose from.
    out.sort_by(|a, b| {
        let (aw, ah) = a.size();
        let (bw, bh) = b.size();
        (bw * bh)
            .total_cmp(&(aw * ah))
            .then(bw.max(bh).total_cmp(&aw.max(ah)))
    });
    out
}

/// Packs into one bin `w` wide and as tall as needed: the placements and the
/// space they take.
fn pack_strip(items: &[Item], w: f64, gap: f64, rotate: bool) -> Option<(Vec<Placed>, f64, f64)> {
    let mut bin = Bin::new(w + gap, 1e9);
    let mut placed = Vec::new();
    let (mut used_w, mut used_h) = (0.0f64, 0.0f64);
    for (k, it) in items.iter().enumerate() {
        let (iw, ih) = it.size();
        let (r, rot) = bin.find(iw + gap, ih + gap, rotate)?;
        bin.place(r);
        used_w = used_w.max(r.x + r.w - gap);
        used_h = used_h.max(r.y + r.h - gap);
        placed.push((k, r, rot));
    }
    Some((placed, used_w, used_h))
}

/// Lays the parts out: on one sheet as small as it goes, or on laser beds,
/// as few as they fit on.
pub fn pack_sheets(parts: &[BoxPart], o: &SheetOptions) -> Vec<CutSheet> {
    let items = items(parts, o);
    if items.is_empty() {
        return Vec::new();
    }
    let (gap, m) = (o.gap.max(0.0), o.margin.max(0.0));
    let sheet_of = |placed: &[Placed], w: f64, h: f64, oversize: bool| CutSheet {
        placed: placed
            .iter()
            .map(|&(k, r, rot)| items[k].place(r.x + m, r.y + m, rot))
            .collect(),
        width: w,
        height: h,
        oversize,
    };

    let Some([bed_w, bed_h]) = o.bed.filter(|b| b[0] > 0.0 && b[1] > 0.0) else {
        // The narrowest width every part fits across, up to all in a row:
        // the width that leaves the smallest sheet wins.
        let narrow = items
            .iter()
            .map(|it| {
                let (w, h) = it.size();
                if o.rotate {
                    w.min(h)
                } else {
                    w
                }
            })
            .fold(0.0, f64::max);
        let total: f64 = items
            .iter()
            .map(|it| it.size().0.max(it.size().1) + gap)
            .sum();
        let area: f64 = items
            .iter()
            .map(|it| (it.size().0 + gap) * (it.size().1 + gap))
            .sum();
        let mut widths: Vec<f64> = (0..=40)
            .map(|k| narrow + (total - narrow) * (k as f64 / 40.0).powi(2))
            .collect();
        widths.extend([1.0, 1.15, 1.3, 1.5].map(|f| (area.sqrt() * f).max(narrow)));
        let mut best: Option<(f64, Vec<Placed>, f64, f64)> = None;
        // Turning is a heuristic's choice too, and not always the better
        // one: try every width both ways.
        let turns: &[bool] = if o.rotate { &[true, false] } else { &[false] };
        for (w, &rotate) in widths
            .iter()
            .flat_map(|w| turns.iter().map(move |r| (*w, r)))
        {
            if let Some((placed, uw, uh)) = pack_strip(&items, w, gap, rotate) {
                let score = uw * uh * (1.0 + 0.02 * (uw.max(uh) / uw.min(uh).max(EPS)));
                if best.as_ref().is_none_or(|b| score < b.0) {
                    best = Some((score, placed, uw, uh));
                }
            }
        }
        let (_, placed, uw, uh) = best.expect("a width every part fits");
        return vec![sheet_of(&placed, uw + 2.0 * m, uh + 2.0 * m, false)];
    };

    let (inner_w, inner_h) = (bed_w - 2.0 * m + gap, bed_h - 2.0 * m + gap);
    let mut bins: Vec<(Bin, Vec<Placed>)> = Vec::new();
    let mut sheets = Vec::new();
    for (k, it) in items.iter().enumerate() {
        let (w, h) = it.size();
        let (w, h) = (w + gap, h + gap);
        let mut done = false;
        for (bin, placed) in bins.iter_mut() {
            if let Some((r, rot)) = bin.find(w, h, o.rotate) {
                bin.place(r);
                placed.push((k, r, rot));
                done = true;
                break;
            }
        }
        if done {
            continue;
        }
        let mut bin = Bin::new(inner_w, inner_h);
        match bin.find(w, h, o.rotate) {
            Some((r, rot)) => {
                bin.place(r);
                bins.push((bin, vec![(k, r, rot)]));
            }
            None => {
                // Bigger than the bed: a sheet of its own, as large as it is.
                let r = Rect {
                    x: 0.0,
                    y: 0.0,
                    w,
                    h,
                };
                sheets.push(sheet_of(
                    &[(k, r, false)],
                    w - gap + 2.0 * m,
                    h - gap + 2.0 * m,
                    true,
                ));
            }
        }
    }
    let mut out: Vec<CutSheet> = bins
        .iter()
        .map(|(_, placed)| sheet_of(placed, bed_w, bed_h, false))
        .collect();
    out.extend(sheets);
    out
}

fn fmt(x: f64) -> String {
    let r = (x * 1000.0).round() / 1000.0;
    if r == 0.0 {
        "0".into()
    } else {
        format!("{r}")
    }
}

fn path(rings: impl Iterator<Item = (bool, impl AsRef<[[f64; 2]]>)>) -> String {
    let mut d = String::new();
    for (close, ring) in rings {
        for (k, p) in ring.as_ref().iter().enumerate() {
            d.push(if k == 0 { 'M' } else { 'L' });
            d.push_str(&fmt(p[0]));
            d.push(' ');
            d.push_str(&fmt(p[1]));
        }
        if close {
            d.push('Z');
        }
    }
    d
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// One sheet as SVG in millimetres: outlines hairline red, the hinge's cuts
/// green, and with `labels` each part's name in blue.
pub fn sheet_svg(parts: &[BoxPart], sheet: &CutSheet, labels: bool) -> String {
    let (w, h) = (fmt(sheet.width), fmt(sheet.height));
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">\n"
    );
    s.push_str(&format!(
        "<g fill=\"none\" stroke=\"{CUT_COLOR}\" stroke-width=\"0.1\" fill-rule=\"evenodd\">\n"
    ));
    for p in &sheet.placed {
        let rings = p
            .regions
            .iter()
            .flat_map(|r| std::iter::once(&r.outer).chain(r.holes.iter()))
            .map(|r| (true, r));
        s.push_str(&format!(
            "<path id=\"part-{}\" data-name=\"{}\" d=\"{}\"/>\n",
            p.part,
            escape(&parts[p.part].name),
            path(rings)
        ));
    }
    s.push_str("</g>\n");
    if sheet.placed.iter().any(|p| !p.lines.is_empty()) {
        s.push_str(&format!(
            "<g fill=\"none\" stroke=\"{HINGE_COLOR}\" stroke-width=\"0.1\">\n"
        ));
        for p in sheet.placed.iter().filter(|p| !p.lines.is_empty()) {
            s.push_str(&format!(
                "<path data-hinge=\"{}\" d=\"{}\"/>\n",
                p.part,
                path(p.lines.iter().map(|l| (false, l)))
            ));
        }
        s.push_str("</g>\n");
    }
    if labels {
        s.push_str(&format!(
            "<g fill=\"{LABEL_COLOR}\" font-family=\"sans-serif\" text-anchor=\"middle\" dominant-baseline=\"middle\">\n"
        ));
        for p in &sheet.placed {
            let [[x0, y0], [x1, y1]] = p.bounds;
            let size = (0.3 * (y1 - y0).min(x1 - x0)).clamp(2.0, 6.0);
            s.push_str(&format!(
                "<text x=\"{}\" y=\"{}\" font-size=\"{}\">{}</text>\n",
                fmt(p.label_at[0]),
                fmt(p.label_at[1]),
                fmt(size),
                escape(&parts[p.part].name)
            ));
        }
        s.push_str("</g>\n");
    }
    s.push_str("</svg>\n");
    s
}

/// Every sheet's SVG ([`pack_sheets`], [`sheet_svg`]).
pub fn cut_svgs(parts: &[BoxPart], o: &SheetOptions, labels: bool) -> Vec<String> {
    pack_sheets(parts, o)
        .iter()
        .map(|sheet| sheet_svg(parts, sheet, labels))
        .collect()
}
