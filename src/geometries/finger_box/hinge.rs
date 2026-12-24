//! Living hinges: rows of cuts that let a flat board bend round a corner.
//!
//! The cuts are lines across the bend, each broken into pieces with bridges
//! of wood left standing, every other line shifted by half a piece so its
//! bridges fall in the middle of its neighbours' cuts. Bent, the strip of wood
//! between two lines does not stretch: it twists, a torsion bar held by one
//! line's bridge at one end and the next line's at the other. So the hinge is
//! planned from torsion. A bar of length `l` and thickness `b` (the lesser of
//! the web between the lines and the board) twisted through `φ` shears its
//! surface by about `γ = φ b / l`. With the wood's allowable shear `γ`, each
//! web can turn the strip by `φ = γ l / b`, and a corner of angle `θ` needs
//! `θ / φ` webs, times [`HINGE_SAFETY`].
//!
//! That sets the number of lines from the radius instead of from a fixed
//! spacing. A gentle bend gets few lines and wide webs, which keep the wall
//! stiff, and a tight one gets more and thinner webs, which twist more
//! easily, down to the thinnest the wood stands ([`HingeInput::min_web`]).
//! Below the radius that allows, [`HingePlan::holds`] says no and gives the
//! tightest radius that would work. The lines start and end exactly where the
//! corner does, so the straight walls stay flat. Each cut ends in a small
//! round hole, which stops a crack growing from the sharp tip of the slit.
//!
//! The allowable strains in [`HINGE_MATERIALS`] are estimates: cut
//! [`hinge_test_part`] in the board at hand and adjust the strain until the
//! test strip bends to its radius without cracking.

use std::f64::consts::FRAC_PI_2;

use super::{BoxPart, Placement, SlabGroup, EPS};

/// How much more twist each web could take than it is asked for.
pub const HINGE_SAFETY: f64 = 1.5;

/// A board and the shear strain its wood takes before it cracks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HingeMaterial {
    pub name: &'static str,
    pub shear_strain: f64,
    /// kg/m³.
    pub density: f64,
}

/// Estimated allowable shear strains, a starting point for a test strip, and
/// typical densities.
pub const HINGE_MATERIALS: &[HingeMaterial] = &[
    HingeMaterial {
        name: "birch plywood",
        shear_strain: 0.02,
        density: 680.0,
    },
    HingeMaterial {
        name: "poplar plywood",
        shear_strain: 0.025,
        density: 450.0,
    },
    HingeMaterial {
        name: "MDF",
        shear_strain: 0.012,
        density: 750.0,
    },
    HingeMaterial {
        name: "acrylic",
        shear_strain: 0.008,
        density: 1190.0,
    },
    HingeMaterial {
        name: "card",
        shear_strain: 0.05,
        density: 700.0,
    },
];

/// What a hinge has to do, and with what.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HingeInput {
    /// Radius of the bend, measured to the middle of the board, mm.
    pub radius: f64,
    /// How far it bends, radians.
    pub angle: f64,
    pub thickness: f64,
    /// Height of the strip across the bend, mm.
    pub height: f64,
    pub kerf: f64,
    pub shear_strain: f64,
    /// Wood left uncut along each edge, mm.
    pub edge: f64,
    /// Thinnest web between two lines of cuts, mm.
    pub min_web: f64,
    /// End each cut in a round hole.
    pub relief: bool,
}

impl HingeInput {
    /// A hinge with the usual edge, web and relief for the board.
    pub fn new(radius: f64, angle: f64, thickness: f64, height: f64) -> Self {
        HingeInput {
            radius,
            angle,
            thickness,
            height,
            kerf: 0.15,
            shear_strain: HINGE_MATERIALS[0].shear_strain,
            edge: thickness.max(2.0),
            min_web: (0.4 * thickness).max(1.0),
            relief: true,
        }
    }
}

/// A hinge, planned.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HingePlan {
    /// Length of the bend along the middle of the board, mm.
    pub length: f64,
    /// Lines of cuts across it, the first and last where the bend begins and
    /// ends.
    pub lines: usize,
    /// From one line to the next, mm.
    pub spacing: f64,
    /// Wood between two lines, the kerf taken off, mm.
    pub web: f64,
    /// Length of each cut, and of the bridges between them, mm.
    pub cut: f64,
    pub bridge: f64,
    /// A cut and a bridge.
    pub period: f64,
    /// How far each web may twist, degrees.
    pub twist: f64,
    /// About the tightest radius the board could take with the thinnest
    /// webs, mm, measured to the middle of the board (lines come in whole
    /// numbers, so a radius a little above it can still fall a line short:
    /// [`holds`](Self::holds) is the answer for this radius); infinite when
    /// the strip is too narrow for any hinge.
    pub min_radius: f64,
    /// Whether this hinge reaches its radius.
    pub holds: bool,
    /// The cuts, in the bend's own coordinates: `x` from 0 to `length` along
    /// it, `y` from 0 to the strip's height. Straight cuts are two points;
    /// the relief holes closed rings, the first point repeated.
    pub cuts: Vec<Vec<[f64; 2]>>,
}

/// Plans the hinge: as few lines as reach the radius with the wood's shear
/// to spare.
pub fn plan_hinge(i: &HingeInput) -> HingePlan {
    let t = i.thickness.max(0.1);
    let length = i.angle.abs() * i.radius.max(0.0);
    let bridge = t.clamp(2.0, 6.0);
    let avail = i.height - 2.0 * i.edge;
    let mut plan = HingePlan {
        length,
        bridge,
        min_radius: f64::INFINITY,
        ..HingePlan::default()
    };
    if avail < 3.0 * bridge || length <= EPS {
        return plan;
    }
    // Pieces about ten boards long, a whole number of them up the strip:
    // the longer the cuts, the longer the torsion bars and the more each web
    // turns, but the floppier the wall.
    let target = (10.0 * t).clamp(20.0, 50.0);
    let mut m = ((avail / target).round() as usize).max(1);
    while m > 1 && avail / m as f64 - bridge < 2.0 * bridge {
        m -= 1;
    }
    let period = avail / m as f64;
    let cut = period - bridge;
    if cut < 2.0 * bridge {
        return plan;
    }
    // Between one line's bridge and the next line's, half a period apart.
    let torsion = 0.5 * (cut - bridge);
    let twist = |web: f64| i.shear_strain * torsion / web.min(t).max(EPS);
    let s_min = i.min_web + i.kerf;
    let need = i.angle.abs() * HINGE_SAFETY;
    let reaches = |n: usize| {
        let s = length / (n - 1) as f64;
        s - i.kerf >= i.min_web - EPS && need / (n - 1) as f64 <= twist(s - i.kerf)
    };
    let n_max = ((length / s_min).floor() as usize + 1).max(2);
    let n = (2..=n_max).find(|&n| reaches(n)).unwrap_or(n_max);
    let spacing = length / (n - 1) as f64;

    plan.lines = n;
    plan.spacing = spacing;
    plan.web = spacing - i.kerf;
    plan.cut = cut;
    plan.period = period;
    plan.twist = twist(plan.web).to_degrees();
    plan.min_radius = HINGE_SAFETY * s_min / twist(i.min_web);
    plan.holds = reaches(n);

    let relief = i.kerf.max(0.3);
    let (lo, hi) = (i.edge, i.height - i.edge);
    for k in 0..n {
        let x = k as f64 * spacing;
        // Even lines start half a bridge in; odd ones half a period later,
        // their first and last cuts cut short at the edges.
        let start = lo + 0.5 * bridge + if k % 2 == 1 { -0.5 * period } else { 0.0 };
        for j in 0..=m {
            let a = (start + j as f64 * period).max(lo);
            let b = (start + j as f64 * period + cut).min(hi);
            if b - a < bridge {
                continue;
            }
            plan.cuts.push(vec![[x, a], [x, b]]);
            if i.relief {
                for y in [a, b] {
                    let mut ring: Vec<[f64; 2]> = (0..10)
                        .map(|s| {
                            let a = std::f64::consts::TAU * s as f64 / 10.0;
                            [x + relief * a.cos(), y + relief * a.sin()]
                        })
                        .collect();
                    ring.push(ring[0]);
                    plan.cuts.push(ring);
                }
            }
        }
    }
    plan
}

/// A strip to cut and bend before the box: the hinge for a quarter turn at
/// `radius` (to the middle of the board), with 20 mm flat at each end to
/// hold, and the radius it is for in its name.
pub fn hinge_test_part(radius: f64, thickness: f64, kerf: f64, shear_strain: f64) -> BoxPart {
    const FLAT: f64 = 20.0;
    let height = (8.0 * thickness).clamp(30.0, 60.0);
    let plan = plan_hinge(&HingeInput {
        kerf,
        shear_strain,
        ..HingeInput::new(radius, FRAC_PI_2, thickness, height)
    });
    let len = plan.length + 2.0 * FLAT;
    BoxPart {
        name: format!("hinge test R{radius:.0}"),
        group: SlabGroup::Body,
        thickness,
        regions: vec![super::PlanarRegion {
            outer: super::rect_ring([0.0, 0.0], [len, height]),
            holes: Vec::new(),
        }],
        lines: plan
            .cuts
            .iter()
            .map(|l| l.iter().map(|p| [p[0] + FLAT, p[1]]).collect())
            .collect(),
        place: Placement::Flat {
            normal: 1,
            min: [0.0, 0.0, 0.0],
            max: [len, thickness, height],
        },
        step: 0,
        approach: [0.0, 1.0, 0.0],
    }
}
