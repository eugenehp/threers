//! MoGraph: Cinema 4D's Cloner and Effectors, on instances.
//!
//! A cloner lays copies out — in a line, a ring, a grid, a honeycomb, or on
//! another geometry's points — cycling through the geometries it is
//! given, and marks each clone with `clone_index` and `clone_factor`
//! (0 → 1 across the clones). Effectors then move, turn and scale the
//! clones, each by a `strength` field: a falloff, a texture, a formula,
//! or one throughout. Plain sets the change; Random draws it per clone; Step ramps it over
//! the clone order; Target turns clones to face a point; Push Apart
//! separates clones that overlap.

use std::sync::Arc;

use super::field::{Field, InstanceContext};
use super::geometry::{Column, Geometry, Instances};
use crate::math::{Euler, Matrix4, Quaternion, Vector3};

/// How a cloner lays its clones out.
#[derive(Debug, Clone, PartialEq)]
pub enum ClonerMode {
    /// `count` clones, each `offset` on from the last, turned a further
    /// `rotation` (Euler, radians) and scaled a further `scale` each step.
    Linear {
        count: u32,
        offset: Vector3,
        rotation: Vector3,
        scale: Vector3,
    },
    /// `count` clones round a circle of `radius` in the XZ plane, from
    /// `start` to `end` radians, each turned to face out when `align`.
    Radial {
        count: u32,
        radius: f32,
        start: f32,
        end: f32,
        align: bool,
    },
    /// `count` clones a side along X, Y and Z, `spacing` apart, centred.
    Grid { count: [u32; 3], spacing: Vector3 },
    /// Rows of `count[0]` by `count[1]` in XZ, every other row shifted
    /// half a step — a honeycomb.
    Honeycomb { count: [u32; 2], spacing: f32 },
    /// `count` clones evenly by length along the first curve of `curve`
    /// (MASH's Curve node, C4D's Spline mode), each turned to run along it
    /// (+Z the tangent) when `align`.
    Curve {
        curve: std::sync::Arc<Geometry>,
        count: u32,
        align: bool,
    },
}

/// The clones' transforms for a layout.
fn layout(mode: &ClonerMode) -> Vec<Matrix4> {
    let euler = |v: Vector3| Quaternion::from_euler(Euler::new(v.x, v.y, v.z));
    match *mode {
        ClonerMode::Linear {
            count,
            offset,
            rotation,
            scale,
        } => (0..count.min(100_000))
            .map(|i| {
                let k = i as f32;
                let s = Vector3::new(scale.x.powf(k), scale.y.powf(k), scale.z.powf(k));
                Matrix4::compose(offset * k, euler(rotation * k), s)
            })
            .collect(),
        ClonerMode::Radial {
            count,
            radius,
            start,
            end,
            align,
        } => {
            let n = count.clamp(1, 100_000);
            let full = (end - start).abs() >= std::f32::consts::TAU - 1e-4;
            let steps = if full || n == 1 { n } else { n - 1 } as f32;
            (0..n)
                .map(|i| {
                    let a = start + (end - start) * i as f32 / steps;
                    let at = Vector3::new(radius * a.cos(), 0.0, radius * a.sin());
                    let turn = if align {
                        Quaternion::from_axis_angle(Vector3::UP, -a)
                    } else {
                        Quaternion::IDENTITY
                    };
                    Matrix4::compose(at, turn, Vector3::ONE)
                })
                .collect()
        }
        ClonerMode::Grid { count, spacing } => {
            let c = count.map(|n| n.clamp(1, 1000) as usize);
            if c[0] * c[1] * c[2] > 1_000_000 {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(c[0] * c[1] * c[2]);
            for k in 0..c[2] {
                for j in 0..c[1] {
                    for i in 0..c[0] {
                        let at = Vector3::new(
                            (i as f32 - (c[0] - 1) as f32 / 2.0) * spacing.x,
                            (j as f32 - (c[1] - 1) as f32 / 2.0) * spacing.y,
                            (k as f32 - (c[2] - 1) as f32 / 2.0) * spacing.z,
                        );
                        out.push(Matrix4::compose(at, Quaternion::IDENTITY, Vector3::ONE));
                    }
                }
            }
            out
        }
        ClonerMode::Curve {
            ref curve,
            count,
            align,
        } => {
            let g = super::curve_types::poly(curve);
            let Some(c) = g.curves.as_ref().filter(|c| c.curves_len() > 0) else {
                return Vec::new();
            };
            let idx: Vec<usize> = c.points(0).collect();
            let frames = super::nodes::curve_frames(c, 0);
            let mut acc = vec![0.0f32];
            for w in idx.windows(2) {
                acc.push(acc.last().unwrap() + c.positions[w[0]].distance_to(c.positions[w[1]]));
            }
            let total = *acc.last().unwrap();
            let n = count.clamp(1, 100_000);
            (0..n)
                .map(|k| {
                    let s = if n > 1 {
                        total * k as f32 / (n - 1) as f32
                    } else {
                        0.0
                    };
                    let seg = acc
                        .windows(2)
                        .position(|w| s <= w[1])
                        .unwrap_or(acc.len().saturating_sub(2));
                    let t = if acc.len() > 1 && acc[seg + 1] > acc[seg] {
                        (s - acc[seg]) / (acc[seg + 1] - acc[seg])
                    } else {
                        0.0
                    };
                    let j = (seg + 1).min(idx.len() - 1);
                    let at = c.positions[idx[seg]].lerp(c.positions[idx[j]], t);
                    let turn = if align {
                        // Columns: normal, binormal, tangent — +Z along the curve.
                        let (tn, nn, bn) = frames[seg];
                        let mut m = Matrix4::identity();
                        m.elements[0..3].copy_from_slice(&[nn.x, nn.y, nn.z]);
                        m.elements[4..7].copy_from_slice(&[bn.x, bn.y, bn.z]);
                        m.elements[8..11].copy_from_slice(&[tn.x, tn.y, tn.z]);
                        Quaternion::from_rotation_matrix(&m)
                    } else {
                        Quaternion::IDENTITY
                    };
                    Matrix4::compose(at, turn, Vector3::ONE)
                })
                .collect()
        }
        ClonerMode::Honeycomb { count, spacing } => {
            let (w, h) = (
                count[0].clamp(1, 1000) as usize,
                count[1].clamp(1, 1000) as usize,
            );
            let row = spacing * 3f32.sqrt() / 2.0;
            let mut out = Vec::with_capacity(w * h);
            for j in 0..h {
                for i in 0..w {
                    let shift = if j % 2 == 1 { spacing / 2.0 } else { 0.0 };
                    let at = Vector3::new(
                        (i as f32 - (w - 1) as f32 / 2.0) * spacing + shift,
                        0.0,
                        (j as f32 - (h - 1) as f32 / 2.0) * row,
                    );
                    out.push(Matrix4::compose(at, Quaternion::IDENTITY, Vector3::ONE));
                }
            }
            out
        }
    }
}

/// Cloner: `clones` (cycled through in order) laid out by `mode`, as
/// instances with `clone_index` and `clone_factor`.
pub fn cloner(clones: &[Geometry], mode: &ClonerMode) -> Geometry {
    if clones.is_empty() {
        return Geometry::default();
    }
    let transforms = layout(mode);
    with_clone_attributes(Instances {
        references: clones.iter().map(|g| Arc::new(g.clone())).collect(),
        reference_index: (0..transforms.len())
            .map(|i| (i % clones.len()) as u32)
            .collect(),
        transforms: transforms.into(),
        attributes: Default::default(),
    })
}

/// Cloner in Object mode: a clone on every point of `points` (as Instance
/// on Points), cycling through `clones`.
pub fn clone_onto(points: &Geometry, clones: &[Geometry]) -> Geometry {
    let pool = super::nodes::geometry_to_instance(clones);
    let placed = super::nodes::instance_on_points_pick(
        points,
        &Field::from(true),
        &pool,
        &Field::Index,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    match placed.instances {
        Some(i) => with_clone_attributes(i),
        None => Geometry::default(),
    }
}

fn with_clone_attributes(mut inst: Instances) -> Geometry {
    let n = inst.transforms.len();
    inst.attributes
        .insert("clone_index".into(), Column::Int((0..n as i32).collect()));
    inst.attributes.insert(
        "clone_factor".into(),
        Column::Float(
            (0..n)
                .map(|i| {
                    if n > 1 {
                        i as f32 / (n - 1) as f32
                    } else {
                        0.0
                    }
                })
                .collect(),
        ),
    );
    Geometry::from_instances(inst)
}

fn decompose(m: &Matrix4) -> (Vector3, Quaternion, Vector3) {
    m.decompose()
}

/// Each instance changed by `f(position, rotation, scale, strength, index)`.
fn each_instance(
    geometry: &Geometry,
    strength: &Field,
    f: &dyn Fn(Vector3, Quaternion, Vector3, f32, usize) -> (Vector3, Quaternion, Vector3),
) -> Geometry {
    let mut g = geometry.clone();
    if let Some(inst) = &mut g.instances {
        let w: Vec<f32> = strength
            .evaluate(&InstanceContext(inst))
            .iter()
            .map(|v| v.as_float())
            .collect();
        for (i, m) in inst.transforms.iter_mut().enumerate() {
            let (p, q, s) = decompose(m);
            let (p, q, s) = f(p, q, s, w[i], i);
            *m = Matrix4::compose(p, q, s);
        }
    }
    g
}

/// The change an effector makes to a clone: moved by `position` (in the
/// geometry's frame), turned by `rotation` (Euler, radians, in its own
/// frame), scaled by `scale` (1 none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    pub position: Vector3,
    pub rotation: Vector3,
    pub scale: Vector3,
}

impl Default for Change {
    fn default() -> Self {
        Self {
            position: Vector3::ZERO,
            rotation: Vector3::ZERO,
            scale: Vector3::ONE,
        }
    }
}

fn apply(
    p: Vector3,
    q: Quaternion,
    s: Vector3,
    c: &Change,
    w: f32,
) -> (Vector3, Quaternion, Vector3) {
    let turn = Quaternion::from_euler(Euler::new(
        c.rotation.x * w,
        c.rotation.y * w,
        c.rotation.z * w,
    ));
    let k = Vector3::ONE + (c.scale - Vector3::ONE) * w;
    (
        p + c.position * w,
        q.multiply(turn),
        Vector3::new(s.x * k.x, s.y * k.y, s.z * k.z),
    )
}

/// Plain effector: every clone changed by `change`, weighted by `strength`
/// (a falloff, a texture — C4D's Shader effector — or a formula).
pub fn plain_effector(geometry: &Geometry, change: &Change, strength: &Field) -> Geometry {
    each_instance(geometry, strength, &|p, q, s, w, _| {
        apply(p, q, s, change, w)
    })
}

/// Random effector: each clone changed by a random fraction (−1 to 1 per
/// component, scale 0 to the given amount) of `change`, from `seed`;
/// `uniform_scale` scales all axes alike.
pub fn random_effector(
    geometry: &Geometry,
    change: &Change,
    seed: u32,
    uniform_scale: bool,
    strength: &Field,
) -> Geometry {
    each_instance(geometry, strength, &|p, q, s, w, i| {
        let r = |c: u32| super::field::hash01(i as u32, seed, c) * 2.0 - 1.0;
        let pick = |v: Vector3, c: u32| Vector3::new(v.x * r(c), v.y * r(c + 1), v.z * r(c + 2));
        let u = r(9);
        let scale = if uniform_scale {
            Vector3::ONE + (change.scale - Vector3::ONE) * u
        } else {
            Vector3::ONE
                + Vector3::new(
                    (change.scale.x - 1.0) * r(6),
                    (change.scale.y - 1.0) * r(7),
                    (change.scale.z - 1.0) * r(8),
                )
        };
        let c = Change {
            position: pick(change.position, 0),
            rotation: pick(change.rotation, 3),
            scale,
        };
        apply(p, q, s, &c, w)
    })
}

/// Step effector: the change ramped over the clones in order — none on the
/// first, all of it on the last.
pub fn step_effector(geometry: &Geometry, change: &Change, strength: &Field) -> Geometry {
    let n = geometry.instances.as_ref().map(|i| i.len()).unwrap_or(0);
    each_instance(geometry, strength, &|p, q, s, w, i| {
        let t = if n > 1 {
            i as f32 / (n - 1) as f32
        } else {
            1.0
        };
        apply(p, q, s, change, w * t)
    })
}

/// Target effector: clones turned so their +Z faces `target` (their +Y
/// kept as near up as it can be), by `strength`.
pub fn target_effector(geometry: &Geometry, target: Vector3, strength: &Field) -> Geometry {
    each_instance(geometry, strength, &|p, q, s, w, _| {
        let d = target - p;
        if d.length() < 1e-9 {
            return (p, q, s);
        }
        let z = d.normalize();
        let up = if z.y.abs() > 0.999 {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::UP
        };
        let x = up.cross(z).normalize();
        let y = z.cross(x);
        let mut m = Matrix4::identity();
        m.elements[0..3].copy_from_slice(&[x.x, x.y, x.z]);
        m.elements[4..7].copy_from_slice(&[y.x, y.y, y.z]);
        m.elements[8..11].copy_from_slice(&[z.x, z.y, z.z]);
        let aim = Quaternion::from_rotation_matrix(&m);
        (p, q.slerp(aim, w.clamp(0.0, 1.0)), s)
    })
}

/// Signal effector (MASH's Signal, C4D's noise falloff in time): each
/// clone changed by noise in −1…1 of its position and `time` — `frequency`
/// cells a unit, `speed` per second — so the clones shimmer as time runs.
pub fn signal_effector(
    geometry: &Geometry,
    change: &Change,
    time: f32,
    frequency: f32,
    speed: f32,
    strength: &Field,
) -> Geometry {
    each_instance(geometry, strength, &|p, q, s, w, _| {
        let base = p * frequency.max(1e-3) + Vector3::new(time * speed, 0.0, -time * speed * 0.7);
        let n = |o: f32| super::field::fbm(base + Vector3::new(o, o * 1.3, o * 0.7)) * 2.0 - 1.0;
        let c = Change {
            position: Vector3::new(
                change.position.x * n(0.0),
                change.position.y * n(11.0),
                change.position.z * n(23.0),
            ),
            rotation: Vector3::new(
                change.rotation.x * n(37.0),
                change.rotation.y * n(41.0),
                change.rotation.z * n(53.0),
            ),
            scale: Vector3::ONE + (change.scale - Vector3::ONE) * n(61.0),
        };
        apply(p, q, s, &c, w)
    })
}

/// Push Apart effector: clones closer than `radius` × their scale apart
/// moved away from each other, `iterations` rounds, weighted by `strength`.
pub fn push_apart(geometry: &Geometry, radius: f32, iterations: u32, strength: &Field) -> Geometry {
    let mut g = geometry.clone();
    let Some(inst) = &mut g.instances else {
        return g;
    };
    let w: Vec<f32> = strength
        .evaluate(&InstanceContext(inst))
        .iter()
        .map(|v| v.as_float())
        .collect();
    let mut parts: Vec<(Vector3, Quaternion, Vector3)> =
        inst.transforms.iter().map(decompose).collect();
    let r: Vec<f32> = parts
        .iter()
        .map(|(_, _, s)| radius * (s.x.abs() + s.y.abs() + s.z.abs()) / 3.0)
        .collect();
    let cell = r.iter().cloned().fold(1e-6f32, f32::max) * 2.0;
    for _ in 0..iterations.min(200) {
        let mut grid: std::collections::HashMap<[i64; 3], Vec<usize>> = Default::default();
        let key = |p: Vector3| {
            [
                (p.x / cell).floor() as i64,
                (p.y / cell).floor() as i64,
                (p.z / cell).floor() as i64,
            ]
        };
        for (i, (p, _, _)) in parts.iter().enumerate() {
            grid.entry(key(*p)).or_default().push(i);
        }
        let mut push = vec![Vector3::ZERO; parts.len()];
        let mut moved = false;
        for i in 0..parts.len() {
            let k = key(parts[i].0);
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        for &j in grid
                            .get(&[k[0] + dx, k[1] + dy, k[2] + dz])
                            .into_iter()
                            .flatten()
                        {
                            if j <= i {
                                continue;
                            }
                            let d = parts[j].0 - parts[i].0;
                            let want = r[i] + r[j];
                            let len = d.length();
                            if len < want {
                                let dir = if len > 1e-9 {
                                    d * (1.0 / len)
                                } else {
                                    Vector3::new(1.0, 0.0, 0.0)
                                };
                                let over = (want - len) * 0.5;
                                push[i] = push[i] - dir * over;
                                push[j] = push[j] + dir * over;
                                moved = true;
                            }
                        }
                    }
                }
            }
        }
        if !moved {
            break;
        }
        for i in 0..parts.len() {
            parts[i].0 = parts[i].0 + push[i] * w[i];
        }
    }
    inst.transforms = parts
        .iter()
        .map(|(p, q, s)| Matrix4::compose(*p, *q, *s))
        .collect();
    g
}

/// Time effector: the change made again every second — a clone turns, moves
/// or grows on as `time` (seconds) goes by.
pub fn time_effector(
    geometry: &Geometry,
    change: &Change,
    time: f32,
    strength: &Field,
) -> Geometry {
    each_instance(geometry, strength, &|p, q, s, w, _| {
        apply(p, q, s, change, w * time)
    })
}

/// Where the elements of a geometry are: its instances' transforms, or its
/// points as transforms without turn or size.
fn transforms_of(geometry: &Geometry) -> Vec<Matrix4> {
    if let Some(i) = geometry.instances.as_ref().filter(|i| !i.is_empty()) {
        return i.transforms.to_vec();
    }
    super::sample::all_positions(geometry)
        .into_iter()
        .map(Matrix4::translation)
        .collect()
}

fn mix(
    a: (Vector3, Quaternion, Vector3),
    b: (Vector3, Quaternion, Vector3),
    t: f32,
) -> (Vector3, Quaternion, Vector3) {
    (a.0.lerp(b.0, t), a.1.slerp(b.1, t), a.2.lerp(b.2, t))
}

/// Inheritance effector: each clone takes the place, turn and size of the
/// element of `source` with its number (its instances, or its points; round
/// again where there are fewer), as far as `strength` says.
pub fn inheritance_effector(geometry: &Geometry, source: &Geometry, strength: &Field) -> Geometry {
    let from = transforms_of(source);
    if from.is_empty() {
        return geometry.clone();
    }
    each_instance(geometry, strength, &|p, q, s, w, i| {
        mix(
            (p, q, s),
            decompose(&from[i % from.len()]),
            w.clamp(0.0, 1.0),
        )
    })
}

/// How the clones of a [`delay_effector`] catch up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DelayMode {
    /// Each frame a clone goes part of the way that is left: half of it in
    /// `amount` seconds.
    Blend,
    /// A clone is drawn to its place as by a spring that swings once in
    /// `amount` seconds, and overshoots before it settles.
    Spring,
}

/// The attribute [`delay_effector`] keeps each clone's speed in.
pub const DELAY_VELOCITY: &str = "delay_velocity";

/// Delay effector: clones that lag behind where the cloner and the other
/// effectors put them. `geometry` is this frame's clones; `previous` is what
/// this gave for the last frame — the state of a Simulation zone. `strength`
/// is how much of the lag a clone keeps: 0 puts it in its place at once.
///
/// Where `previous` has not the same number of clones, they start in place.
pub fn delay_effector(
    geometry: &Geometry,
    previous: &Geometry,
    mode: DelayMode,
    amount: f32,
    dt: f32,
    strength: &Field,
) -> Geometry {
    let was = previous.instances.as_ref();
    let n = geometry.instances.as_ref().map_or(0, |i| i.len());
    let was = was.filter(|w| w.len() == n);
    let speeds: Option<Vec<Vector3>> = was.and_then(|w| match w.attributes.get(DELAY_VELOCITY) {
        Some(Column::Vector(v)) if v.len() == n => Some(v.to_vec()),
        _ => None,
    });
    let (amount, dt) = (amount.max(1e-6), dt.max(0.0));
    let new_speeds = std::cell::RefCell::new(vec![Vector3::ZERO; n]);
    let mut g = each_instance(geometry, strength, &|p, q, s, w, i| {
        let Some(was) = was else {
            return (p, q, s);
        };
        let old = decompose(&was.transforms[i]);
        let share = 1.0 - 0.5f32.powf(dt / amount);
        let now = match mode {
            DelayMode::Blend => mix(old, (p, q, s), share),
            DelayMode::Spring => {
                let k = (std::f32::consts::TAU / amount).powi(2);
                let c = 2.0 * 0.35 * k.sqrt();
                let steps = ((dt * (k.sqrt() + c) / 0.5).ceil() as usize).clamp(1, 256);
                let h = dt / steps as f32;
                let (mut x, mut v) = (old.0, speeds.as_ref().map_or(Vector3::ZERO, |v| v[i]));
                for _ in 0..steps {
                    v = v + ((p - x) * k - v * c) * h;
                    x = x + v * h;
                }
                new_speeds.borrow_mut()[i] = v;
                let turned = mix(old, (p, q, s), share);
                (x, turned.1, turned.2)
            }
        };
        mix((p, q, s), now, w.clamp(0.0, 1.0))
    });
    if let Some(inst) = &mut g.instances {
        inst.attributes.insert(
            DELAY_VELOCITY.into(),
            Column::Vector(new_speeds.into_inner().into()),
        );
    }
    g
}

/// How loud a sound is in each of `bands` bands of pitch, low to high, each
/// an equal step in pitch wide: for a [`sound_effector`]. `samples` are a
/// moment of one channel, from −1 to 1 — about a thousand is a good moment —
/// and a steady tone at full height gives about 1 in its band.
pub fn spectrum(samples: &[f32], bands: usize) -> Vec<f32> {
    let n = samples.len().next_power_of_two().max(8);
    let mut data: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let s = samples.get(i).copied().unwrap_or(0.0);
            // A Hann window, so that a tone between two bins does not smear.
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos();
            (f64::from(s) * w, 0.0)
        })
        .collect();
    crate::utils::fft::fft(&mut data, false);
    let half = n / 2;
    // The window halves a tone's height, and it is in two bins' halves.
    let size = |i: usize| (data[i].0.hypot(data[i].1) * 4.0 / n as f64) as f32;
    // Where each band starts: the same number, whichever band asks.
    let edge = |b: usize| {
        let at = (half as f32).powf(b as f32 / bands.max(1) as f32);
        (at.round() as usize).clamp(1, half - 1)
    };
    (0..bands)
        .map(|b| {
            let lo = edge(b);
            let hi = edge(b + 1).clamp(lo + 1, half);
            (lo..hi).map(size).fold(0.0, f32::max)
        })
        .collect()
}

/// Bands of loudness as points, for a node tree's `SoundEffector`: one point
/// a band, with the loudness as its height and as its `level`.
pub fn spectrum_points(bands: &[f32]) -> Geometry {
    let positions: Vec<Vector3> = bands
        .iter()
        .enumerate()
        .map(|(i, b)| Vector3::new(i as f32, *b, 0.0))
        .collect();
    let mut points = super::geometry::PointCloud {
        positions: positions.into(),
        ..Default::default()
    };
    points
        .attributes
        .insert("level".into(), Column::Float(bands.to_vec().into()));
    Geometry::from_points(points)
}

/// Sound effector: the change made as far as a sound is loud. The clones are
/// spread over `bands` ([`spectrum`]) in their order, the first at the lowest
/// band, each between two bands taking a mix of them.
pub fn sound_effector(
    geometry: &Geometry,
    change: &Change,
    bands: &[f32],
    strength: &Field,
) -> Geometry {
    let n = geometry.instances.as_ref().map_or(0, |i| i.len());
    each_instance(geometry, strength, &|p, q, s, w, i| {
        let level = match bands.len() {
            0 => 0.0,
            1 => bands[0],
            m => {
                let at = if n > 1 {
                    i as f32 / (n - 1) as f32
                } else {
                    0.0
                } * (m - 1) as f32;
                let k = (at.floor() as usize).min(m - 2);
                bands[k] + (bands[k + 1] - bands[k]) * (at - k as f32)
            }
        };
        apply(p, q, s, change, w * level)
    })
}

/// Tracer: the paths the elements of a geometry have taken, as curves — one
/// for each instance, or for each point where there are no instances.
/// `previous` is what this gave for the last frame (the state of a
/// Simulation zone); each call adds where the elements are now and drops
/// what is older than `length` places. Where `previous` has not a curve for
/// each element, the paths start here.
pub fn tracer(geometry: &Geometry, previous: &Geometry, length: u32) -> Geometry {
    let now: Vec<Vector3> = transforms_of(geometry)
        .iter()
        .map(|m| Vector3::new(m.elements[12], m.elements[13], m.elements[14]))
        .collect();
    let length = length.max(1) as usize;
    let old = previous
        .curves
        .as_ref()
        .filter(|c| c.curves_len() == now.len());
    let mut positions = Vec::new();
    let mut offsets = vec![0u32];
    for (i, p) in now.iter().enumerate() {
        if let Some(c) = old {
            let r = c.points(i);
            let keep = r.len().min(length - 1);
            positions.extend_from_slice(&c.positions[r.end - keep..r.end]);
        }
        positions.push(*p);
        offsets.push(positions.len() as u32);
    }
    Geometry::from_curves(super::geometry::Curves {
        positions: positions.into(),
        curve_offsets: offsets.into(),
        cyclic: vec![false; now.len()].into(),
        ..Default::default()
    })
}
