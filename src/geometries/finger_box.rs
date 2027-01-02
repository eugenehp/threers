//! Laser-cut boxes: finger-jointed panels, worked out from where boards overlap.
//!
//! A design is a set of [`Slab`]s, flat boards standing where they will stand
//! in the finished box, each an axis-aligned cuboid as thick as its board.
//! Boards that should be joined are drawn *overlapping*: a wall runs the full
//! depth of the box, through the end of its neighbour. Wherever two slabs
//! overlap there is a joint, and the joint's kind splits the overlap into
//! cells, each owned by one of the two boards:
//!
//! * [`SlabJointKind::Finger`] slices it along the joint line into an odd
//!   number of fingers, owned alternately, the two end fingers by the board
//!   with the higher priority;
//! * [`SlabJointKind::Halving`] gives one board the lower half and the other
//!   the upper half, for two dividers crossing;
//! * [`SlabJointKind::Plain`] gives the whole overlap to one board;
//! * [`SlabJointKind::Free`] gives it to neither: the boards' own cut-outs
//!   keep them apart, as a sliding lid running in slots.
//!
//! Where three boards meet, the corner block goes whole to the one with the
//! highest priority, and the joints between each pair run only between the
//! corners. A board's cut outline is then its own outline minus every cell
//! somebody else owns, minus its own cut-outs. Each overlapping piece of
//! material has exactly one owner, so the parts fit without gaps or
//! collisions at any thickness. Boards that only touch, such as a lid resting
//! on the walls, are not joined at all.
//!
//! A box with rounded corners has one wall: a strip bent round all four
//! corners on a living hinge ([`plan_hinge`]) and closed by a comb joint at
//! the back. Its straight stretches stand in the design as slabs of their
//! own, mapped onto the strip ([`StripMap`]), so the floor, the top and the
//! dividers are jointed into it exactly as into a flat wall.
//!
//! [`FingerBox`] builds boxes of either shape, open, closed, with a lift-off,
//! inset or sliding lid, with dividers that cross by halving and go through
//! slots, handle slots and a thumb notch, and solves them into [`BoxPart`]s:
//! outlines for the laser ([`pack_sheets`], [`cut_svgs`]), meshes for the
//! screen ([`BoxPart::geometry`], bent part way with [`BentMesh`]), and the
//! order they go together in, worked out from their shapes and gravity
//! ([`plan_assembly`]).
//!
//! ```
//! use threers::geometries::finger_box::{cut_svgs, FingerBox, FingerBoxLid, SheetOptions};
//! let solved = FingerBox { lid: FingerBoxLid::Closed, columns: 1, ..FingerBox::default() }.solve();
//! assert_eq!(solved.parts.len(), 7);
//! assert!(solved.warnings.is_empty());
//! // Every part is one piece of wood.
//! assert!(solved.parts.iter().all(|p| p.regions.len() == 1));
//! let svgs = cut_svgs(&solved.parts, &SheetOptions::default(), false);
//! assert_eq!(svgs[0].matches("<path id").count(), 7);
//! ```
//!
//! Lengths are millimetres. `x` runs across the width, `y` up, `z` from the
//! back to the front; the box stands on `y = 0`, centred on the `y` axis.

mod assembly;
mod hinge;
mod mesh;
mod sheet;
mod wrap;

pub use assembly::{plan_assembly, AssemblyPlan, AssemblyStep, Motion};
pub use hinge::{
    hinge_test_part, plan_hinge, HingeInput, HingeMaterial, HingePlan, HINGE_MATERIALS,
    HINGE_SAFETY,
};
pub use mesh::BentMesh;
pub use sheet::{
    cut_svgs, pack_sheets, sheet_svg, CutSheet, PlacedPart, SheetOptions, CUT_COLOR, HINGE_COLOR,
    LABEL_COLOR,
};
pub use wrap::BentPath;
pub use wrap::Wrap;

use crate::core::BufferGeometry;
use crate::math::polygon_ops::{
    is_positive, Boolean64, ClipType, EndType, FillRule, JoinType, Path64, PathOffset, Paths64,
    Point64, PolyPath64,
};

/// Lengths closer than this are the same length.
const EPS: f64 = 1e-6;

/// Integer units per millimetre for the polygon booleans: a sixty-fifth of a
/// micrometre, with room for boxes many metres across.
const SCALE: f64 = 65536.0;

/// Shortest finger a short joint may be given, in mm.
pub const MIN_FINGER_LENGTH: f64 = 2.0;

// --------------------------------------------------------------- slabs

/// An axis-aligned board: a cuboid, as thick as the board along `normal`.
#[derive(Clone, Debug, PartialEq)]
pub struct Slab {
    /// Shown on the cut sheet and in warnings.
    pub name: String,
    /// What the board is part of: the 3D view colours and explodes by it.
    pub group: SlabGroup,
    /// The axis its thickness runs along: 0 x, 1 y, 2 z.
    pub normal: usize,
    pub min: [f64; 3],
    pub max: [f64; 3],
    /// Higher wins corners and, by default, the end fingers of a joint.
    pub priority: i32,
    /// The board's shape in its `(u, v)` plane ([`plane_axes`]), inside
    /// `min`..`max`; `None` is the whole rectangle.
    pub outline: Option<Vec<[f64; 2]>>,
    /// Holes cut right through, in the board's own `(u, v)` plane, which is
    /// world coordinates on those two axes. A hole crossing the edge is a
    /// notch.
    pub cutouts: Vec<Vec<[f64; 2]>>,
    /// Set for a straight stretch of a bent strip: what is cut from this slab
    /// is cut from the strip.
    pub strip: Option<StripMap>,
}

/// Where a slab lies on a bent strip: strip `x = x0 + dir * u`, strip `y = v`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripMap {
    /// Index into [`BoxDesign::strips`].
    pub strip: usize,
    pub x0: f64,
    pub dir: f64,
}

impl Slab {
    pub fn new(
        name: impl Into<String>,
        group: SlabGroup,
        normal: usize,
        min: [f64; 3],
        max: [f64; 3],
        priority: i32,
    ) -> Self {
        Slab {
            name: name.into(),
            group,
            normal,
            min,
            max,
            priority,
            outline: None,
            cutouts: Vec::new(),
            strip: None,
        }
    }

    fn bounds(&self) -> Cuboid {
        (self.min, self.max)
    }

    /// The board's own rectangle in its `(u, v)` plane.
    pub fn rect(&self) -> [[f64; 2]; 2] {
        let (u, v) = plane_axes(self.normal);
        [[self.min[u], self.min[v]], [self.max[u], self.max[v]]]
    }

    pub fn thickness(&self) -> f64 {
        self.max[self.normal] - self.min[self.normal]
    }
}

/// What a board belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlabGroup {
    Body,
    Lid,
    Divider,
}

/// How the overlap of two boards is shared out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlabJointKind {
    /// Alternating fingers along the joint line.
    Finger,
    /// Two boards crossing: `owner` keeps the lower half along the joint
    /// line, the other the upper half.
    Halving,
    /// One board keeps all of it.
    Plain,
    /// Neither: their cut-outs keep them apart.
    Free,
}

/// A joint other than the default finger joint between two slabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlabJoint {
    pub a: usize,
    pub b: usize,
    pub kind: SlabJointKind,
    /// Finger: owns the end fingers. Halving: keeps the lower half. Plain:
    /// keeps the whole overlap. `None`: the one with the higher priority.
    pub owner: Option<usize>,
}

/// Slabs and the joints between them that are not finger joints.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlabDesign {
    pub slabs: Vec<Slab>,
    pub joints: Vec<SlabJoint>,
    /// Target finger length along a joint, mm.
    pub finger: f64,
}

/// A piece of an overlap, and the board that keeps it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlabCell {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub owner: usize,
}

/// A polygon with holes: the outer ring counter-clockwise, holes clockwise.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanarRegion {
    pub outer: Vec<[f64; 2]>,
    pub holes: Vec<Vec<[f64; 2]>>,
}

/// One board, solved: the outline the laser cuts.
#[derive(Clone, Debug, PartialEq)]
pub struct SlabPart {
    pub slab: Slab,
    /// In the board's `(u, v)` plane. One region for a board that holds
    /// together; none when nothing is left of it.
    pub regions: Vec<PlanarRegion>,
}

/// Something about the design that will not work as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlabWarning {
    /// Two parallel boards overlap: there is no joint that could hold them.
    Overlap(usize, usize),
    /// A finger joint too short for even three fingers.
    NoFingers(usize, usize),
    /// Nothing is left of a board.
    Empty(usize),
    /// A board falls apart into this many pieces.
    Pieces(usize, usize),
}

/// Solved slabs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolvedSlabs {
    pub parts: Vec<SlabPart>,
    pub cells: Vec<SlabCell>,
    pub warnings: Vec<SlabWarning>,
}

impl SlabWarning {
    /// In words, with the boards' names.
    pub fn describe(&self, slabs: &[Slab]) -> String {
        let name = |i: usize| slabs.get(i).map_or("?", |s| s.name.as_str());
        match *self {
            Self::Overlap(a, b) => format!("{} and {} overlap face to face", name(a), name(b)),
            Self::NoFingers(a, b) => {
                format!("{} and {}: joint too short for fingers", name(a), name(b))
            }
            Self::Empty(a) => format!("nothing is left of {}", name(a)),
            Self::Pieces(a, n) => format!("{} falls apart into {n} pieces", name(a)),
        }
    }
}

/// The board's own `(u, v)` axes for a normal: x has (z, y), y has (x, z),
/// z has (x, y).
pub fn plane_axes(normal: usize) -> (usize, usize) {
    match normal {
        0 => (2, 1),
        1 => (0, 2),
        _ => (0, 1),
    }
}

type Cuboid = ([f64; 3], [f64; 3]);

/// The overlap of two cuboids, when it has volume.
fn intersect(a: Cuboid, b: Cuboid) -> Option<Cuboid> {
    let mut lo = [0.0; 3];
    let mut hi = [0.0; 3];
    for k in 0..3 {
        lo[k] = a.0[k].max(b.0[k]);
        hi[k] = a.1[k].min(b.1[k]);
        if hi[k] - lo[k] <= EPS {
            return None;
        }
    }
    Some((lo, hi))
}

/// How many segments a finger joint of `length` gets: odd, so both ends
/// share an owner, and at least three (narrowed down to
/// [`MIN_FINGER_LENGTH`]) where the joint allows it. 1 is no fingers.
pub fn finger_count(length: f64, finger: f64) -> usize {
    let odd = |n: usize| {
        if n.is_multiple_of(2) {
            n.saturating_sub(1)
        } else {
            n
        }
    };
    let mut n = odd(((length / finger.max(EPS)).floor() as usize).max(1));
    if n < 3 {
        n = n.max(odd(((length / MIN_FINGER_LENGTH).floor() as usize).min(3)));
    }
    n.max(1)
}

/// `base` without the stretches in `cuts`.
fn subtract_intervals(base: [f64; 2], cuts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut pieces = vec![base];
    for c in cuts {
        let mut next = Vec::new();
        for p in pieces {
            if c[1] <= p[0] + EPS || c[0] >= p[1] - EPS {
                next.push(p);
                continue;
            }
            if c[0] - p[0] > EPS {
                next.push([p[0], c[0]]);
            }
            if p[1] - c[1] > EPS {
                next.push([c[1], p[1]]);
            }
        }
        pieces = next;
    }
    pieces
}

/// Shares out every overlap of the design and cuts each board's outline.
pub fn solve_slabs(design: &SlabDesign) -> SolvedSlabs {
    let slabs = &design.slabs;
    let n = slabs.len();
    let mut warnings = Vec::new();
    let higher = |a: usize, b: usize| {
        if slabs[b].priority > slabs[a].priority {
            b
        } else {
            a
        }
    };
    let spec = |i: usize, j: usize| {
        design
            .joints
            .iter()
            .find(|s| (s.a == i && s.b == j) || (s.a == j && s.b == i))
    };
    let free = |i: usize, j: usize| spec(i, j).is_some_and(|s| s.kind == SlabJointKind::Free);

    // Corners: three boards with three different normals, overlapping.
    struct Corner {
        members: [usize; 3],
        min: [f64; 3],
        max: [f64; 3],
        owner: usize,
    }
    let mut corners = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            if slabs[i].normal == slabs[j].normal || free(i, j) {
                continue;
            }
            let Some(ij) = intersect(slabs[i].bounds(), slabs[j].bounds()) else {
                continue;
            };
            for k in j + 1..n {
                if slabs[k].normal == slabs[i].normal
                    || slabs[k].normal == slabs[j].normal
                    || free(i, k)
                    || free(j, k)
                {
                    continue;
                }
                if let Some((min, max)) = intersect(ij, slabs[k].bounds()) {
                    corners.push(Corner {
                        members: [i, j, k],
                        min,
                        max,
                        owner: higher(higher(i, j), k),
                    });
                }
            }
        }
    }

    let mut cells = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let Some((lo, hi)) = intersect(slabs[i].bounds(), slabs[j].bounds()) else {
                continue;
            };
            let spec = spec(i, j);
            let kind = spec.map_or(SlabJointKind::Finger, |s| s.kind);
            if kind == SlabJointKind::Free {
                continue;
            }
            if slabs[i].normal == slabs[j].normal {
                warnings.push(SlabWarning::Overlap(i, j));
                continue;
            }
            let first = spec.and_then(|s| s.owner).unwrap_or_else(|| higher(i, j));
            let second = if first == i { j } else { i };
            // The joint line: the one axis neither board is thick along.
            let dir = 3 - slabs[i].normal - slabs[j].normal;
            let slice = |s0: f64, s1: f64, owner: usize| {
                let (mut min, mut max) = (lo, hi);
                min[dir] = s0;
                max[dir] = s1;
                SlabCell { min, max, owner }
            };

            let mut corner_spans = Vec::new();
            for c in corners
                .iter()
                .filter(|c| c.members.contains(&i) && c.members.contains(&j))
            {
                corner_spans.push([c.min[dir], c.max[dir]]);
                // The whole cross-section of this joint over the corner's
                // stretch goes to the corner's owner, whoever of the three
                // that is, so no two joints hand the same block out twice.
                cells.push(slice(c.min[dir], c.max[dir], c.owner));
            }
            let domains = subtract_intervals([lo[dir], hi[dir]], &corner_spans);
            match kind {
                SlabJointKind::Finger => {
                    let mut fingered = false;
                    for [s0, s1] in &domains {
                        let count = finger_count(s1 - s0, design.finger);
                        fingered |= count > 1;
                        let w = (s1 - s0) / count as f64;
                        for f in 0..count {
                            let a = s0 + f as f64 * w;
                            let b = if f + 1 == count { *s1 } else { a + w };
                            cells.push(slice(a, b, if f % 2 == 0 { first } else { second }));
                        }
                    }
                    if !domains.is_empty() && !fingered {
                        warnings.push(SlabWarning::NoFingers(i, j));
                    }
                }
                SlabJointKind::Halving => {
                    let Some(l) = domains.first().map(|d| d[0]) else {
                        continue;
                    };
                    let h = domains.last().map_or(l, |d| d[1]);
                    let mid = 0.5 * (l + h);
                    for [s0, s1] in &domains {
                        if mid > s0 + EPS {
                            cells.push(slice(*s0, mid.min(*s1), first));
                        }
                        if mid < s1 - EPS {
                            cells.push(slice(mid.max(*s0), *s1, second));
                        }
                    }
                }
                SlabJointKind::Plain => {
                    for [s0, s1] in &domains {
                        cells.push(slice(*s0, *s1, first));
                    }
                }
                SlabJointKind::Free => {}
            }
        }
    }

    let parts: Vec<SlabPart> = slabs
        .iter()
        .enumerate()
        .map(|(idx, slab)| {
            let mut cuts = cells_cut_from(&cells, idx, slab);
            cuts.extend(slab.cutouts.iter().cloned());
            let [a, b] = slab.rect();
            let base = slab.outline.clone().unwrap_or_else(|| rect_ring(a, b));
            let regions = difference(&[base], &cuts);
            if regions.is_empty() {
                warnings.push(SlabWarning::Empty(idx));
            } else if regions.len() > 1 {
                warnings.push(SlabWarning::Pieces(idx, regions.len()));
            }
            SlabPart {
                slab: slab.clone(),
                regions,
            }
        })
        .collect();

    SolvedSlabs {
        parts,
        cells,
        warnings,
    }
}

/// The rectangles, in the slab's `(u, v)` plane, of every cell another board
/// owns that reaches into this one.
fn cells_cut_from(cells: &[SlabCell], idx: usize, slab: &Slab) -> Vec<Vec<[f64; 2]>> {
    let (u, v) = plane_axes(slab.normal);
    cells
        .iter()
        .filter(|c| c.owner != idx)
        .filter_map(|c| intersect((c.min, c.max), slab.bounds()))
        .map(|(lo, hi)| rect_ring([lo[u], lo[v]], [hi[u], hi[v]]))
        .collect()
}

// --------------------------------------------------------- polygon helpers

pub(crate) fn rect_ring(a: [f64; 2], b: [f64; 2]) -> Vec<[f64; 2]> {
    vec![[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]]
}

/// A rectangle `±hw × ±hd` about `centre` with corners of radius `r`.
pub(crate) fn rounded_rect(centre: [f64; 2], hw: f64, hd: f64, r: f64) -> Vec<[f64; 2]> {
    let r = r.clamp(0.0, hw.min(hd));
    if r < EPS {
        return rect_ring(
            [centre[0] - hw, centre[1] - hd],
            [centre[0] + hw, centre[1] + hd],
        );
    }
    let steps = ((r * std::f64::consts::FRAC_PI_2 / 1.5).ceil() as usize).clamp(4, 32);
    let mut ring = Vec::new();
    for (k, (cx, cy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        let (ox, oy) = (centre[0] + cx * (hw - r), centre[1] + cy * (hd - r));
        for s in 0..=steps {
            let a = std::f64::consts::FRAC_PI_2 * (k as f64 + s as f64 / steps as f64);
            ring.push([ox + r * a.cos(), oy + r * a.sin()]);
        }
    }
    ring
}

/// A circle as a ring.
pub(crate) fn circle_ring(c: [f64; 2], r: f64, steps: usize) -> Vec<[f64; 2]> {
    (0..steps)
        .map(|k| {
            let a = std::f64::consts::TAU * k as f64 / steps as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

fn to_path(ring: &[[f64; 2]], positive: bool) -> Path64 {
    let mut p: Path64 = ring
        .iter()
        .map(|q| Point64::new((q[0] * SCALE).round() as i64, (q[1] * SCALE).round() as i64))
        .collect();
    if p.len() >= 3 && is_positive(&p) != positive {
        p.reverse();
    }
    p
}

fn from_path(path: &Path64) -> Vec<[f64; 2]> {
    path.iter()
        .map(|q| [q.x as f64 / SCALE, q.y as f64 / SCALE])
        .collect()
}

fn region_paths(regions: &[PlanarRegion]) -> Paths64 {
    let mut out = Paths64::new();
    for r in regions {
        out.push(to_path(&r.outer, true));
        out.extend(r.holes.iter().map(|h| to_path(h, false)));
    }
    out
}

fn tree_regions(root: &PolyPath64) -> Vec<PlanarRegion> {
    fn walk(node: &PolyPath64, out: &mut Vec<PlanarRegion>) {
        for outer in &node.childs {
            out.push(PlanarRegion {
                outer: from_path(&outer.polygon),
                holes: outer.childs.iter().map(|h| from_path(&h.polygon)).collect(),
            });
            for hole in &outer.childs {
                walk(hole, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

fn boolean(op: ClipType, subject: Paths64, clip: Paths64) -> Vec<PlanarRegion> {
    let mut c = Boolean64::new();
    c.add_subject(&subject);
    c.add_clip(&clip);
    let (_, tree, _) = c.execute_tree(op, FillRule::NonZero);
    tree_regions(&tree)
}

fn ring_paths(rings: &[Vec<[f64; 2]>]) -> Paths64 {
    rings.iter().map(|r| to_path(r, true)).collect()
}

/// `subject` minus every ring in `cuts`, non-zero filled.
pub(crate) fn difference(subject: &[Vec<[f64; 2]>], cuts: &[Vec<[f64; 2]>]) -> Vec<PlanarRegion> {
    boolean(ClipType::Difference, ring_paths(subject), ring_paths(cuts))
}

/// Every ring, merged.
pub(crate) fn union(rings: &[Vec<[f64; 2]>]) -> Vec<PlanarRegion> {
    boolean(ClipType::Union, ring_paths(rings), Paths64::new())
}

/// The regions inside the rectangle `a`..`b`.
pub(crate) fn clip_rect(regions: &[PlanarRegion], a: [f64; 2], b: [f64; 2]) -> Vec<PlanarRegion> {
    boolean(
        ClipType::Intersection,
        region_paths(regions),
        vec![to_path(&rect_ring(a, b), true)],
    )
}

/// The regions grown by `d` (shrunk where negative), corners kept sharp: a
/// laser beam's kerf, taken back.
pub fn offset_regions(regions: &[PlanarRegion], d: f64) -> Vec<PlanarRegion> {
    if d.abs() < EPS {
        return regions.to_vec();
    }
    let mut o = PathOffset::new(1e6, 0.25 * SCALE, false, false);
    o.add_paths(&region_paths(regions), JoinType::Miter, EndType::Polygon);
    tree_regions(&o.execute_tree(d * SCALE))
}

/// The first regions minus the others.
#[cfg(feature = "brep-kernel")]
pub(crate) fn subtract(from: &[PlanarRegion], cuts: &[PlanarRegion]) -> Vec<PlanarRegion> {
    boolean(ClipType::Difference, region_paths(from), region_paths(cuts))
}

/// Rings and a region in one, each ring whichever way it goes, as rings that
/// cross nowhere: outlines anticlockwise and holes clockwise.
#[cfg(feature = "brep-kernel")]
pub(crate) fn joined(rings: &[Vec<[f64; 2]>], with: &PlanarRegion) -> Vec<Vec<[f64; 2]>> {
    let clip = region_paths(std::slice::from_ref(with));
    let all = boolean(ClipType::Union, ring_paths(rings), clip);
    region_paths(&all).iter().map(from_path).collect()
}

/// A ring minus others as [`joined`] gives them, each of those made smaller by
/// `less`.
#[cfg(feature = "brep-kernel")]
pub(crate) fn regions_minus_rings(
    ring: &[[f64; 2]],
    cuts: &[Vec<[f64; 2]>],
    less: f64,
) -> Vec<PlanarRegion> {
    let paths: Paths64 = cuts
        .iter()
        .map(|r| {
            let on = r.iter();
            on.map(|q| Point64::new((q[0] * SCALE).round() as i64, (q[1] * SCALE).round() as i64))
                .collect()
        })
        .collect();
    // All of them first: where they lap is no edge to come back from.
    let all = boolean(ClipType::Union, paths, Paths64::new());
    let all = offset_round(&all, -less, 0.5 * less);
    boolean(
        ClipType::Difference,
        vec![to_path(ring, true)],
        region_paths(&all),
    )
}

/// The regions grown by `d` with round corners: where the middle of a disc
/// of that radius touches them. The arcs are within `fine`.
#[cfg(feature = "brep-kernel")]
pub(crate) fn offset_round(regions: &[PlanarRegion], d: f64, fine: f64) -> Vec<PlanarRegion> {
    let mut o = PathOffset::new(2.0, fine * SCALE, false, false);
    o.add_paths(&region_paths(regions), JoinType::Round, EndType::Polygon);
    tree_regions(&o.execute_tree(d * SCALE))
}

pub(crate) fn signed_area(ring: &[[f64; 2]]) -> f64 {
    let mut a = 0.0;
    for (k, p) in ring.iter().enumerate() {
        let q = ring[(k + 1) % ring.len()];
        a += p[0] * q[1] - q[0] * p[1];
    }
    0.5 * a
}

/// Area of a region: its outer ring less its holes.
pub fn region_area(r: &PlanarRegion) -> f64 {
    signed_area(&r.outer).abs() - r.holes.iter().map(|h| signed_area(h).abs()).sum::<f64>()
}

fn in_ring(p: [f64; 2], ring: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Whether a point lies in the region's material.
pub fn region_contains(r: &PlanarRegion, p: [f64; 2]) -> bool {
    in_ring(p, &r.outer) && !r.holes.iter().any(|h| in_ring(p, h))
}

pub(crate) fn bounds2(regions: &[PlanarRegion]) -> [[f64; 2]; 2] {
    let mut b = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for p in regions.iter().flat_map(|r| r.outer.iter()) {
        for k in 0..2 {
            b[0][k] = b[0][k].min(p[k]);
            b[1][k] = b[1][k].max(p[k]);
        }
    }
    b
}

impl SlabPart {
    /// Whether a world point lies in this part's material.
    pub fn contains(&self, w: [f64; 3]) -> bool {
        let s = &self.slab;
        let (u, v) = plane_axes(s.normal);
        let t = w[s.normal];
        t > s.min[s.normal]
            && t < s.max[s.normal]
            && self
                .regions
                .iter()
                .any(|r| region_contains(r, [w[u], w[v]]))
    }
}

// ----------------------------------------------------------- box parts

/// Where a part stands in the box.
#[derive(Clone, Debug, PartialEq)]
pub enum Placement {
    /// A flat board: its `(u, v)` plane is world coordinates on
    /// [`plane_axes`], and it is as thick as `min`..`max` along `normal`.
    Flat {
        normal: usize,
        min: [f64; 3],
        max: [f64; 3],
    },
    /// A strip bent round the corners: its `(u, v)` is the [`Wrap`]'s
    /// `(x, y)`.
    Wrapped(Wrap),
}

/// One piece to cut, flat as it is cut, and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxPart {
    pub name: String,
    pub group: SlabGroup,
    pub thickness: f64,
    /// The outline, in the part's own `(u, v)` plane.
    pub regions: Vec<PlanarRegion>,
    /// Open cuts that do not go round any material: a living hinge's lines
    /// and the round holes at their ends (a closed ring repeats its first
    /// point). Cut on their own layer.
    pub lines: Vec<Vec<[f64; 2]>>,
    pub place: Placement,
    /// When the part goes in while the box is put together, from 0; parts
    /// with the same step go in together.
    pub step: u32,
    /// Unit vector the part comes in along, pointing from where it is to
    /// where it comes from.
    pub approach: [f64; 3],
}

impl BoxPart {
    /// The part as a solid standing where it stands in the box.
    pub fn geometry(&self) -> BufferGeometry {
        mesh::part_geometry(self)
    }

    /// The living hinge's cuts drawn on both faces of the part, as a line
    /// list; `None` without any.
    pub fn lines_geometry(&self) -> Option<BufferGeometry> {
        mesh::lines_geometry(self)
    }

    /// Area of wood the part takes, mm².
    pub fn area(&self) -> f64 {
        self.regions.iter().map(region_area).sum()
    }

    /// Which way the part moves when the view is pulled apart: lids and
    /// dividers up, the bottom down, walls out through their own faces, a
    /// bent strip not at all.
    pub fn explode_direction(&self) -> [f64; 3] {
        let Placement::Flat { normal, min, max } = &self.place else {
            return if self.group == SlabGroup::Lid {
                [0.0, 1.0, 0.0]
            } else {
                [0.0; 3]
            };
        };
        match self.group {
            SlabGroup::Lid | SlabGroup::Divider => [0.0, 1.0, 0.0],
            SlabGroup::Body => {
                // The box is centred on x and z, so a wall's side of the
                // middle is the sign of its centre; the bottom is the lowest
                // flat board.
                let mut d = [0.0; 3];
                d[*normal] = if *normal == 1 {
                    if self.name == "bottom" {
                        -1.0
                    } else {
                        1.0
                    }
                } else if min[*normal] + max[*normal] >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
                d
            }
        }
    }
}

// ------------------------------------------------------------- the box

/// The corners of a [`FingerBox`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FingerBoxShape {
    /// Four walls finger-jointed at the corners.
    Square,
    /// One strip bent round all four corners on a living hinge.
    Rounded {
        /// Outside radius of the corners, mm.
        radius: f64,
    },
}

/// What closes a [`FingerBox`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FingerBoxLid {
    /// Bottom and walls only.
    Open,
    /// A top jointed in like the bottom: glued shut.
    Closed,
    /// A shallow box of its own that slips over the walls and rests on them.
    LiftOff {
        /// Outside height of the lid, mm.
        height: f64,
        /// Play all round between the lid's skirt and the walls, mm.
        clearance: f64,
    },
    /// A board resting on the walls with a second, smaller one glued under
    /// it that plugs into the opening.
    Inset {
        /// Play all round between the plug and the walls, mm.
        clearance: f64,
    },
    /// A board sliding in slots through the side walls, out over the front
    /// wall, which is lower. Square corners only.
    Sliding {
        /// Play above and below the board in the slots, mm.
        clearance: f64,
    },
}

/// A finger-jointed box, every dimension a parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FingerBox {
    /// Width, depth and height of the body (the lid not counted), mm.
    pub width: f64,
    pub depth: f64,
    pub height: f64,
    /// The sizes (and a rounded box's radius) are the space inside rather
    /// than the outside.
    pub inside: bool,
    /// Board thickness, mm.
    pub thickness: f64,
    /// Target finger length, mm.
    pub finger: f64,
    /// The laser's kerf, mm: what the hinge's webs lose.
    pub kerf: f64,
    pub shape: FingerBoxShape,
    pub lid: FingerBoxLid,
    /// Dividers parallel to the front, splitting the depth into `rows + 1`.
    pub rows: u32,
    /// Dividers parallel to the sides, splitting the width into `columns + 1`.
    pub columns: u32,
    /// Height of the dividers, as a share of the inside height, 0 to 1.
    pub divider_height: f64,
    /// A slot in each side wall to lift the box by.
    pub handles: bool,
    /// A half-round notch in the top of the front wall, to lift an inset lid
    /// or reach into an open box.
    pub notch: bool,
    /// How far the board's wood may shear before it cracks, for the living
    /// hinge ([`HINGE_MATERIALS`]).
    pub shear_strain: f64,
    /// Density of the board, kg/m³, for the box's weight.
    pub density: f64,
}

impl Default for FingerBox {
    fn default() -> Self {
        Self {
            width: 160.0,
            depth: 110.0,
            height: 70.0,
            inside: false,
            thickness: 4.0,
            finger: 12.0,
            kerf: 0.15,
            shape: FingerBoxShape::Square,
            lid: FingerBoxLid::Open,
            rows: 0,
            columns: 0,
            divider_height: 0.8,
            handles: false,
            notch: false,
            shear_strain: HINGE_MATERIALS[0].shear_strain,
            density: HINGE_MATERIALS[0].density,
        }
    }
}

/// Room between a handle slot and what covers or joins the top of the wall,
/// mm on top of the board thickness.
const HANDLE_MARGIN: f64 = 8.0;
/// Room between a handle slot or the notch and the dividers below it, mm.
const DIVIDER_GAP: f64 = 4.0;

/// Everything about the box worked out from its settings.
#[derive(Clone, Copy, Debug)]
struct Frame {
    t: f64,
    hw: f64,
    hd: f64,
    h: f64,
    /// Corner radius; 0 for square corners.
    r: f64,
    /// Height of the floor board's underside: 0 for square corners, the
    /// strip's margin below it when rounded.
    floor: f64,
    /// Strip left standing above and below a board jointed into it.
    margin: f64,
    /// Length of the comb joint closing a strip.
    seam: f64,
}

impl Frame {
    /// What a strip keeps above a board jointed into its top; 0 for square
    /// corners, where the top is jointed flush.
    fn top_margin(&self) -> f64 {
        if self.r > 0.0 {
            self.margin
        } else {
            0.0
        }
    }
}

/// A bent strip of the design: a wall, or a lid's skirt.
#[derive(Clone, Debug, PartialEq)]
pub struct StripSpec {
    pub name: String,
    pub group: SlabGroup,
    pub wrap: Wrap,
}

/// A box as slabs, and the strips some of them stand for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxDesign {
    pub slabs: SlabDesign,
    pub strips: Vec<StripSpec>,
    /// Settings that had to give way, in words.
    pub notes: Vec<String>,
}

/// A solved box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolvedBox {
    pub parts: Vec<BoxPart>,
    /// What will not work as drawn, and what was changed to make it work.
    pub warnings: Vec<String>,
    /// The living hinge at one corner of the body, for a rounded box.
    pub hinge: Option<HingePlan>,
    /// The order the parts go together in, and what the box weighs.
    pub assembly: AssemblyPlan,
    /// The slabs as solved, the strips' straight stretches among them.
    pub slabs: SolvedSlabs,
}

fn finite(x: f64, lo: f64, hi: f64, default: f64) -> f64 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        default
    }
}

impl FingerBox {
    /// The box with every size brought into a range that can be built, the
    /// sizes made outside sizes, and a sliding lid on a rounded box made an
    /// inset one.
    pub fn clamped(&self) -> FingerBox {
        let d = FingerBox::default();
        let t = finite(self.thickness, 0.5, 30.0, d.thickness);
        let shape = match self.shape {
            FingerBoxShape::Square => FingerBoxShape::Square,
            FingerBoxShape::Rounded { radius } => FingerBoxShape::Rounded {
                radius: finite(radius, 0.0, 1e4, 20.0) + if self.inside { t } else { 0.0 },
            },
        };
        let rounded = shape != FingerBoxShape::Square;
        let lid = match self.lid {
            FingerBoxLid::LiftOff { height, clearance } => FingerBoxLid::LiftOff {
                height: finite(height, 0.0, 5000.0, 24.0),
                clearance: finite(clearance, 0.0, 10.0, 0.5),
            },
            FingerBoxLid::Inset { clearance } => FingerBoxLid::Inset {
                clearance: finite(clearance, 0.0, 10.0, 0.5),
            },
            FingerBoxLid::Sliding { clearance } if !rounded => FingerBoxLid::Sliding {
                clearance: finite(clearance, 0.0, 5.0, 0.4),
            },
            FingerBoxLid::Sliding { clearance } => FingerBoxLid::Inset {
                clearance: finite(clearance, 0.0, 10.0, 0.5),
            },
            other => other,
        };
        let mut b = FingerBox {
            width: finite(self.width, 1.0, 5000.0, d.width),
            depth: finite(self.depth, 1.0, 5000.0, d.depth),
            height: finite(self.height, 1.0, 5000.0, d.height),
            inside: false,
            thickness: t,
            finger: finite(self.finger, MIN_FINGER_LENGTH, 1000.0, d.finger),
            kerf: finite(self.kerf, 0.0, 2.0, d.kerf),
            shape,
            lid,
            rows: self.rows.min(20),
            columns: self.columns.min(20),
            divider_height: finite(self.divider_height, 0.1, 1.0, d.divider_height),
            handles: self.handles,
            notch: self.notch,
            shear_strain: finite(self.shear_strain, 1e-4, 0.5, d.shear_strain),
            density: finite(self.density, 1.0, 20000.0, d.density),
        };
        if self.inside {
            let f = b.frame();
            b.width += 2.0 * t;
            b.depth += 2.0 * t;
            // The floor below the space, and a top or a lid in slots above it.
            let top = match b.lid {
                FingerBoxLid::Closed => f.top_margin() + t,
                FingerBoxLid::Sliding { clearance } => f.margin + t + clearance,
                _ => 0.0,
            };
            b.height += f.floor + t + top;
        }
        // Walls at least a few boards long and tall.
        let min = 6.0 * t;
        b.width = b.width.max(min);
        b.depth = b.depth.max(min);
        b.height = b.height.max(min);
        if let FingerBoxShape::Rounded { radius } = b.shape {
            let f = b.frame();
            // The back's straight stretch carries the comb joint and a joint
            // either side of it.
            let need = 2.0 * (2.0 * t + f.seam + 3.0 * t);
            b.width = b.width.max(need);
            let hi = (0.5 * b.width - f.seam - 3.0 * t).min(0.5 * b.depth - t);
            b.shape = FingerBoxShape::Rounded {
                radius: radius.clamp(2.0 * t, hi.max(2.0 * t)),
            };
        }
        if let FingerBoxLid::LiftOff { height, clearance } = b.lid {
            let f = b.frame();
            b.lid = FingerBoxLid::LiftOff {
                height: height.clamp(3.0 * t + 2.0 * f.top_margin(), 5000.0),
                clearance,
            };
        }
        b
    }

    fn frame(&self) -> Frame {
        let t = self.thickness;
        let r = match self.shape {
            FingerBoxShape::Square => 0.0,
            FingerBoxShape::Rounded { radius } => radius,
        };
        let margin = t.max(3.0);
        Frame {
            t,
            hw: 0.5 * self.width,
            hd: 0.5 * self.depth,
            h: self.height,
            r,
            floor: if r > 0.0 { margin } else { 0.0 },
            margin,
            seam: 2.0 * t,
        }
    }

    /// How far down from the top of the walls a lid covers or joins them.
    fn reserved_top(&self, f: &Frame) -> f64 {
        match self.lid {
            FingerBoxLid::Open => 0.0,
            FingerBoxLid::Closed => f.top_margin() + f.t,
            FingerBoxLid::LiftOff { height, .. } => height - f.t - f.top_margin(),
            FingerBoxLid::Inset { .. } => f.t,
            FingerBoxLid::Sliding { clearance } => f.margin + f.t + clearance,
        }
    }

    fn notch_radius(&self, f: &Frame) -> Option<f64> {
        let lid_allows = matches!(self.lid, FingerBoxLid::Open | FingerBoxLid::Inset { .. });
        let straight = f.hw - f.r.max(f.t);
        let r = (0.25 * straight).clamp(8.0, 20.0);
        (self.notch && lid_allows && straight > r + 2.0 && r < 0.4 * f.h).then_some(r)
    }

    /// The handle slot: `(bottom, top)` in height and half its length, when
    /// the walls are tall enough for one.
    fn handle(&self, f: &Frame) -> Option<(f64, f64, f64)> {
        if !self.handles {
            return None;
        }
        let top = f.h - self.reserved_top(f) - HANDLE_MARGIN - f.t;
        let tall = (0.18 * f.h).clamp(10.0, 26.0);
        let bottom = top - tall;
        let straight = f.hd - f.r.max(f.t);
        let half = (0.5 * straight).min(50.0);
        (bottom > f.floor + 2.0 * f.t + 10.0 && half > tall).then_some((bottom, top, half))
    }

    /// The box as slabs and strips, sizes clamped first.
    pub fn design(&self) -> BoxDesign {
        let b = self.clamped();
        let mut d = Builder {
            b,
            f: b.frame(),
            out: BoxDesign {
                slabs: SlabDesign {
                    finger: b.finger,
                    ..SlabDesign::default()
                },
                ..BoxDesign::default()
            },
        };
        if matches!(self.lid, FingerBoxLid::Sliding { .. })
            && !matches!(b.lid, FingerBoxLid::Sliding { .. })
        {
            d.out
                .notes
                .push("a sliding lid needs square corners: made an inset lid".into());
        }
        d.build();
        d.out
    }

    /// The box, solved.
    pub fn solve(&self) -> SolvedBox {
        let design = self.design();
        let b = self.clamped();
        let solved = solve_slabs(&design.slabs);
        let slabs = &design.slabs.slabs;
        let mut warnings: Vec<String> = design.notes.clone();
        warnings.extend(solved.warnings.iter().map(|w| w.describe(slabs)));

        let mut parts: Vec<BoxPart> = solved
            .parts
            .iter()
            .filter(|p| p.slab.strip.is_none())
            .map(|p| {
                let (step, approach) = (0, [0.0, 1.0, 0.0]);
                BoxPart {
                    name: p.slab.name.clone(),
                    group: p.slab.group,
                    thickness: p.slab.thickness(),
                    regions: p.regions.clone(),
                    lines: Vec::new(),
                    place: Placement::Flat {
                        normal: p.slab.normal,
                        min: p.slab.min,
                        max: p.slab.max,
                    },
                    step,
                    approach,
                }
            })
            .collect();

        let mut hinge = None;
        for (k, strip) in design.strips.iter().enumerate() {
            let wrap = &strip.wrap;
            // What every board standing in one of its straight stretches
            // takes out of it, and that stretch's own cut-outs.
            let mut cuts = Vec::new();
            for (idx, slab) in slabs.iter().enumerate() {
                let Some(map) = slab.strip.filter(|m| m.strip == k) else {
                    continue;
                };
                let to_strip = |ring: Vec<[f64; 2]>| -> Vec<[f64; 2]> {
                    ring.iter()
                        .map(|p| [map.x0 + map.dir * p[0], p[1]])
                        .collect()
                };
                cuts.extend(
                    cells_cut_from(&solved.cells, idx, slab)
                        .into_iter()
                        .map(to_strip),
                );
                cuts.extend(slab.cutouts.iter().cloned().map(to_strip));
            }
            let regions = difference(&[wrap.flat_outline(b.finger)], &cuts);
            match regions.len() {
                0 => warnings.push(format!("nothing is left of {}", strip.name)),
                1 => {}
                n => warnings.push(format!("{} falls apart into {n} pieces", strip.name)),
            }
            let plan = wrap.hinge(b.kerf, b.shear_strain);
            if !plan.holds {
                warnings.push(format!(
                    "{}: the hinge bends to a {:.0} mm radius at the tightest, the corners ask for {:.0} mm",
                    strip.name,
                    plan.min_radius + 0.5 * wrap.thickness,
                    wrap.radius
                ));
            }
            let mut lines = Vec::new();
            for start in wrap.arc_starts() {
                lines.extend(plan.cuts.iter().map(|l| {
                    l.iter()
                        .map(|p| [start + p[0], wrap.y0 + p[1]])
                        .collect::<Vec<_>>()
                }));
            }
            if strip.group == SlabGroup::Body || hinge.is_none() {
                hinge = Some(plan);
            }
            parts.push(BoxPart {
                name: strip.name.clone(),
                group: strip.group,
                thickness: wrap.thickness,
                regions,
                lines,
                place: Placement::Wrapped(wrap.clone()),
                step: 0,
                approach: [0.0, 1.0, 0.0],
            });
        }

        // The order it goes together in, from the parts' shapes.
        let assembly = plan_assembly(&parts, b.density);
        for (k, step) in assembly.steps.iter().enumerate() {
            for &i in &step.parts {
                parts[i].step = k as u32;
                parts[i].approach = step.approach;
            }
        }

        SolvedBox {
            parts,
            warnings,
            hinge,
            slabs: solved,
            assembly,
        }
    }
}

struct Builder {
    b: FingerBox,
    f: Frame,
    out: BoxDesign,
}

/// Priorities: boards that own their corners rank higher.
const P_STRIP: i32 = 6;
const P_FLAT: i32 = 5;
const P_FRONT: i32 = 4;
const P_SIDE: i32 = 3;
const P_ROW: i32 = 2;
const P_COLUMN: i32 = 1;

/// The slabs standing in for a strip's straight stretches.
struct StripSlabs {
    stretches: Vec<usize>,
    /// The left and right ones, for the handles.
    sides: Vec<usize>,
}

impl Builder {
    fn push(&mut self, s: Slab) -> usize {
        self.out.slabs.slabs.push(s);
        self.out.slabs.slabs.len() - 1
    }

    fn build(&mut self) {
        let Frame {
            t, hw, hd, h, r, ..
        } = self.f;
        let sides = if r > 0.0 {
            let strip = self.strip(SlabGroup::Body, hw, hd, r, 0.0, h);
            let floor = self.f.floor;
            self.plate("bottom", SlabGroup::Body, &strip, floor);
            strip.sides
        } else {
            let body = SlabGroup::Body;
            self.push(Slab::new(
                "bottom",
                body,
                1,
                [-hw, 0.0, -hd],
                [hw, t, hd],
                P_FLAT,
            ));
            let front_top = match self.b.lid {
                FingerBoxLid::Sliding { clearance } => self.lid_y() - clearance,
                _ => h,
            };
            let front = [hw, front_top, hd];
            self.push(Slab::new(
                "front",
                body,
                2,
                [-hw, 0.0, hd - t],
                front,
                P_FRONT,
            ));
            self.push(Slab::new(
                "back",
                body,
                2,
                [-hw, 0.0, -hd],
                [hw, h, -hd + t],
                P_FRONT,
            ));
            let left = self.push(Slab::new(
                "left",
                body,
                0,
                [-hw, 0.0, -hd],
                [-hw + t, h, hd],
                P_SIDE,
            ));
            let right = self.push(Slab::new(
                "right",
                body,
                0,
                [hw - t, 0.0, -hd],
                [hw, h, hd],
                P_SIDE,
            ));
            vec![left, right]
        };
        self.lid();
        self.cutouts(&sides);
        self.dividers();
    }

    /// The front wall, or the strip's front stretch.
    fn front(&self) -> Option<usize> {
        self.out
            .slabs
            .slabs
            .iter()
            .position(|s| s.name == "front" || s.name == "wall (front)")
    }

    /// Height of a sliding lid's underside.
    fn lid_y(&self) -> f64 {
        self.f.h - self.f.margin - self.f.t
    }

    /// A strip bent round a rounded rectangle, and the slabs standing in for
    /// its straight stretches.
    fn strip(
        &mut self,
        group: SlabGroup,
        hw: f64,
        hd: f64,
        r: f64,
        y0: f64,
        y1: f64,
    ) -> StripSlabs {
        let t = self.f.t;
        let seam = self.f.seam;
        let wrap = Wrap {
            hw,
            hd,
            radius: r,
            thickness: t,
            y0,
            y1,
            seam,
        };
        let k = self.out.strips.len();
        let prefix = if group == SlabGroup::Lid {
            "lid wall"
        } else {
            "wall"
        };
        let s = wrap.segment_starts();
        let (sx, sz) = (hw - r, hd - r);
        let stretch = |me: &mut Builder,
                       label: &str,
                       normal: usize,
                       min: [f64; 3],
                       max: [f64; 3],
                       x0: f64,
                       dir: f64| {
            let along = if normal == 0 { 2 } else { 0 };
            if max[along] - min[along] <= EPS {
                return None;
            }
            let mut slab = Slab::new(
                format!("{prefix} ({label})"),
                group,
                normal,
                min,
                max,
                P_STRIP,
            );
            slab.strip = Some(StripMap { strip: k, x0, dir });
            Some(me.push(slab))
        };
        // In the strip's order round the box, from the comb joint at the
        // middle of the back (`Wrap`).
        let back = stretch(
            self,
            "back",
            2,
            [seam, y0, -hd],
            [sx, y1, -hd + t],
            0.0,
            1.0,
        );
        let right = stretch(
            self,
            "right",
            0,
            [hw - t, y0, -sz],
            [hw, y1, sz],
            s[2] + sz,
            1.0,
        );
        let front = stretch(
            self,
            "front",
            2,
            [-sx, y0, hd - t],
            [sx, y1, hd],
            s[4] + sx,
            -1.0,
        );
        let left = stretch(
            self,
            "left",
            0,
            [-hw, y0, -sz],
            [-hw + t, y1, sz],
            s[6] + sz,
            -1.0,
        );
        let back_left = stretch(
            self,
            "back left",
            2,
            [-sx, y0, -hd],
            [0.0, y1, -hd + t],
            s[8] + sx,
            1.0,
        );
        self.out.strips.push(StripSpec {
            name: format!("{prefix} strip"),
            group,
            wrap,
        });
        StripSlabs {
            stretches: [back, right, front, left, back_left]
                .into_iter()
                .flatten()
                .collect(),
            sides: [left, right].into_iter().flatten().collect(),
        }
    }

    /// A board inside the last strip, at height `y0`, reaching into the
    /// strip's straight stretches to be jointed there.
    fn plate(&mut self, name: &str, group: SlabGroup, strip: &StripSlabs, y0: f64) -> usize {
        let t = self.f.t;
        let wrap = self.out.strips.last().expect("a strip").wrap.clone();
        let mut rings = vec![rounded_rect(
            [0.0, 0.0],
            wrap.hw - t,
            wrap.hd - t,
            wrap.radius - t,
        )];
        // A tab's worth of board under each straight stretch, reaching a
        // millimetre into the plate so the union is no near-touch.
        for &k in &strip.stretches {
            let s = &self.out.slabs.slabs[k];
            let (mut lo, mut hi) = ([s.min[0], s.min[2]], [s.max[0], s.max[2]]);
            let axis = if s.normal == 2 { 1 } else { 0 };
            if lo[axis] < 0.0 {
                hi[axis] += 1.0;
            } else {
                lo[axis] -= 1.0;
            }
            rings.push(rect_ring(lo, hi));
        }
        let mut slab = Slab::new(
            name,
            group,
            1,
            [-wrap.hw, y0, -wrap.hd],
            [wrap.hw, y0 + t, wrap.hd],
            P_FLAT,
        );
        slab.outline = union(&rings).into_iter().next().map(|r| r.outer);
        self.push(slab)
    }

    /// The body strip's stretches again, for a second board inside it.
    fn body_strip(&self) -> StripSlabs {
        let stretches = (0..self.out.slabs.slabs.len())
            .filter(|&k| self.out.slabs.slabs[k].strip.is_some_and(|m| m.strip == 0))
            .collect();
        StripSlabs {
            stretches,
            sides: Vec::new(),
        }
    }

    fn lid(&mut self) {
        let Frame {
            t,
            hw,
            hd,
            h,
            r,
            margin,
            ..
        } = self.f;
        let rounded = r > 0.0;
        let lid = SlabGroup::Lid;
        match self.b.lid {
            FingerBoxLid::Open => {}
            FingerBoxLid::Closed => {
                if rounded {
                    let strip = self.body_strip();
                    self.plate("top", SlabGroup::Body, &strip, h - margin - t);
                } else {
                    self.push(Slab::new(
                        "top",
                        SlabGroup::Body,
                        1,
                        [-hw, h - t, -hd],
                        [hw, h, hd],
                        P_FLAT,
                    ));
                }
            }
            FingerBoxLid::LiftOff { height, clearance } => {
                let (lw, ld) = (hw + clearance + t, hd + clearance + t);
                if rounded {
                    let y1 = h + t + margin;
                    let strip = self.strip(lid, lw, ld, r + t + clearance, y1 - height, y1);
                    self.plate("lid top", lid, &strip, h);
                } else {
                    // Its skirt stands outside the walls, its top rests on them.
                    let (y0, y1) = (h + t - height, h + t);
                    self.push(Slab::new(
                        "lid top",
                        lid,
                        1,
                        [-lw, h, -ld],
                        [lw, y1, ld],
                        P_FLAT,
                    ));
                    self.push(Slab::new(
                        "lid front",
                        lid,
                        2,
                        [-lw, y0, ld - t],
                        [lw, y1, ld],
                        P_FRONT,
                    ));
                    self.push(Slab::new(
                        "lid back",
                        lid,
                        2,
                        [-lw, y0, -ld],
                        [lw, y1, -ld + t],
                        P_FRONT,
                    ));
                    self.push(Slab::new(
                        "lid left",
                        lid,
                        0,
                        [-lw, y0, -ld],
                        [-lw + t, y1, ld],
                        P_SIDE,
                    ));
                    self.push(Slab::new(
                        "lid right",
                        lid,
                        0,
                        [lw - t, y0, -ld],
                        [lw, y1, ld],
                        P_SIDE,
                    ));
                }
            }
            FingerBoxLid::Inset { clearance } => {
                let mut top = Slab::new("lid top", lid, 1, [-hw, h, -hd], [hw, h + t, hd], P_FLAT);
                top.outline = Some(rounded_rect([0.0, 0.0], hw, hd, r));
                self.push(top);
                let (pw, pd) = (hw - t - clearance, hd - t - clearance);
                let mut plug =
                    Slab::new("lid plug", lid, 1, [-pw, h - t, -pd], [pw, h, pd], P_FLAT);
                plug.outline = Some(rounded_rect(
                    [0.0, 0.0],
                    pw,
                    pd,
                    (r - t - clearance).max(0.0),
                ));
                self.push(plug);
            }
            FingerBoxLid::Sliding { clearance } => {
                let y = self.lid_y();
                // Its edges run in slots through the side walls, half a
                // board into them. Its back stops a board short of the back
                // wall, which leaves each side a post holding the rail above
                // the slot.
                let back = -hd + 2.0 * t + clearance;
                let mut board = Slab::new(
                    "sliding lid",
                    lid,
                    1,
                    [-hw + 0.5 * t, y, back],
                    [hw - 0.5 * t, y + t, hd],
                    P_FLAT,
                );
                let pull = (0.06 * hw).clamp(7.0, 12.0);
                board
                    .cutouts
                    .push(circle_ring([0.0, hd - pull - 6.0], pull, 32));
                let board = self.push(board);
                let slot = rect_ring(
                    [-hd + 2.0 * t, y - clearance],
                    [hd + 1.0, y + t + clearance],
                );
                for k in 0..board {
                    let s = &self.out.slabs.slabs[k];
                    if s.group == SlabGroup::Body && s.normal == 0 {
                        self.out.slabs.slabs[k].cutouts.push(slot.clone());
                        self.out.slabs.joints.push(SlabJoint {
                            a: k,
                            b: board,
                            kind: SlabJointKind::Free,
                            owner: None,
                        });
                    }
                }
            }
        }
    }

    fn cutouts(&mut self, sides: &[usize]) {
        let (b, f) = (self.b, self.f);
        if let Some((y0, y1, half)) = b.handle(&f) {
            let slot = stadium(0.0, 0.5 * (y0 + y1), half, 0.5 * (y1 - y0));
            for &k in sides {
                self.out.slabs.slabs[k].cutouts.push(slot.clone());
            }
        } else if b.handles {
            self.out
                .notes
                .push("the walls are too low for handle slots".into());
        }
        match (b.notch_radius(&f), self.front()) {
            (Some(rn), Some(k)) => {
                let top = self.out.slabs.slabs[k].max[1];
                self.out.slabs.slabs[k]
                    .cutouts
                    .push(circle_ring([0.0, top], rn, 40));
            }
            _ if b.notch => self
                .out
                .notes
                .push("no room for a thumb notch with this lid".into()),
            _ => {}
        }
    }

    /// Top of the dividers.
    fn divider_top(&self) -> f64 {
        let (b, f) = (&self.b, &self.f);
        let inner_top = match b.lid {
            FingerBoxLid::Closed => f.h - f.top_margin() - f.t,
            FingerBoxLid::Inset { .. } => f.h - f.t,
            FingerBoxLid::Sliding { clearance } => self.lid_y() - clearance - DIVIDER_GAP,
            _ => f.h,
        };
        let floor_top = f.floor + f.t;
        let mut top = floor_top + b.divider_height * (inner_top - floor_top);
        // Full height reaches into a closed top and is jointed to it.
        if b.lid == FingerBoxLid::Closed && b.divider_height >= 1.0 {
            top = inner_top + f.t;
        }
        if let Some((bottom, _, _)) = b.handle(f) {
            top = top.min(bottom - DIVIDER_GAP);
        }
        if let Some(rn) = b.notch_radius(f) {
            top = top.min(f.h - rn - DIVIDER_GAP);
        }
        top.max(floor_top + f.t)
    }

    fn dividers(&mut self) {
        let Frame {
            t,
            hw,
            hd,
            r,
            floor,
            ..
        } = self.f;
        let b = self.b;
        let top = self.divider_top();
        // Spread between the walls' insides, or along the straight stretches
        // of a rounded box, where there is a flat wall to joint into.
        let edge = if r > 0.0 { r + t } else { t };
        let place = |half: f64, k: u32, n: u32| {
            let s = half - edge;
            -s + 2.0 * s * k as f64 / (n + 1) as f64
        };
        let room_rows = hd - edge > 0.5 * t;
        let room_columns = hw - edge > 0.5 * t;
        if b.rows > 0 && !room_rows {
            self.out
                .notes
                .push("no straight wall for dividers across: the corners are too round".into());
        }
        if b.columns > 0 && !room_columns {
            self.out
                .notes
                .push("no straight wall for dividers along: the corners are too round".into());
        }
        // Into the front or back wall only where one stands: a rounded box
        // has its comb joint in the middle of the back.
        let reaches = |me: &Builder, x: f64, side: f64| {
            me.out.slabs.slabs.iter().any(|s| {
                s.group == SlabGroup::Body
                    && s.normal == 2
                    && s.min[1] < floor + t
                    && (s.min[2] + s.max[2]) * side > 0.0
                    && s.min[0] <= x - 0.5 * t
                    && s.max[0] >= x + 0.5 * t
            })
        };
        let mut rows = Vec::new();
        if room_rows {
            for k in 1..=b.rows {
                let z = place(hd, k, b.rows);
                let (min, max) = ([-hw, floor, z - 0.5 * t], [hw, top, z + 0.5 * t]);
                rows.push(self.push(Slab::new(
                    format!("divider {k} (across)"),
                    SlabGroup::Divider,
                    2,
                    min,
                    max,
                    P_ROW,
                )));
            }
        }
        if room_columns {
            for k in 1..=b.columns {
                let x = place(hw, k, b.columns);
                let z0 = if reaches(self, x, -1.0) { -hd } else { -hd + t };
                let z1 = if reaches(self, x, 1.0) { hd } else { hd - t };
                let (min, max) = ([x - 0.5 * t, floor, z0], [x + 0.5 * t, top, z1]);
                let col = self.push(Slab::new(
                    format!("divider {k} (along)"),
                    SlabGroup::Divider,
                    0,
                    min,
                    max,
                    P_COLUMN,
                ));
                for &row in &rows {
                    self.out.slabs.joints.push(SlabJoint {
                        a: row,
                        b: col,
                        kind: SlabJointKind::Halving,
                        owner: Some(row),
                    });
                }
            }
        }
    }
}

/// A slot with round ends, centred on `(cu, cv)`, `half` long each way and
/// `r` the radius of its ends.
fn stadium(cu: f64, cv: f64, half: f64, r: f64) -> Vec<[f64; 2]> {
    const STEPS: usize = 12;
    let reach = (half - r).max(0.0);
    let mut ring = Vec::with_capacity(2 * (STEPS + 1));
    for (centre, a0) in [(cu + reach, -0.5), (cu - reach, 0.5)] {
        for k in 0..=STEPS {
            let a = std::f64::consts::PI * (a0 + k as f64 / STEPS as f64);
            ring.push([centre + r * a.cos(), cv + r * a.sin()]);
        }
    }
    ring
}

#[cfg(test)]
mod tests;
