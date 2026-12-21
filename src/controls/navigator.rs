//! Map-app navigation over real terrain: a 3D map (drag the ground, rotate
//! and tilt about the middle of the view, zoom toward the cursor, pinch and
//! twist) and a street view at a set of *stations* — the places imagery was
//! taken from — the way Google Maps, Apple Maps and Google Earth move.
//!
//! [`MapControls`](super::MapControls) is the same idea over a flat ground
//! plane with a look-at state. Here the ground is a [`HeightField`] built
//! from the scene's own triangles, so the point grabbed, zoomed toward or
//! clicked is the surface under the cursor — a hilltop, a roof, the road
//! below — and the camera is a free pose (position, heading, pitch, field of
//! view), so map and street view are one camera that flies between them.
//!
//! The caller forwards platform input — pointers (mouse, pen and each touch
//! as its own pointer id), the wheel, Safari's trackpad gesture events and
//! keys — calls [`tick`](MapNavigator::tick) once a frame, and puts the
//! camera where [`apply`](MapNavigator::apply) says. Y is up; heading 0
//! looks toward −Z (north in an east-north-up frame turned y-up) and grows
//! clockwise seen from above; pitch is radians above the horizon.

use crate::cameras::PerspectiveCamera;
use crate::math::Vector3;
use std::collections::HashSet;
use std::f64::consts::PI;

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add_scaled(a: V3, b: V3, s: f64) -> V3 {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn lerp(a: f64, b: f64, u: f64) -> f64 {
    a + (b - a) * u
}
/// `b − a` as the shortest turn, in (−π, π].
fn ang_diff(a: f64, b: f64) -> f64 {
    (b - a).sin().atan2((b - a).cos())
}

/// The unit direction for a heading and pitch.
pub fn direction(heading: f64, pitch: f64) -> V3 {
    [
        pitch.cos() * heading.sin(),
        pitch.sin(),
        -pitch.cos() * heading.cos(),
    ]
}

/// Heading and pitch of a unit direction.
pub fn heading_pitch(f: V3) -> (f64, f64) {
    (f[0].atan2(-f[2]), f[1].clamp(-1.0, 1.0).asin())
}

/// The top of a surface on a square grid: the highest vertex in each cell,
/// pinholes closed. One patch per [`add_triangles`](Self::add_triangles)
/// call (one per mesh tile, say), so a long corridor costs its own area,
/// not its bounding box's.
#[derive(Debug, Clone, Default)]
pub struct HeightField {
    cell: f64,
    patches: Vec<Patch>,
    min: f64,
    max: f64,
}

#[derive(Debug, Clone)]
struct Patch {
    x0: f64,
    z0: f64,
    x1: f64,
    z1: f64,
    nx: usize,
    nz: usize,
    h: Vec<f32>,
}

impl HeightField {
    pub fn new(cell: f64) -> Self {
        Self {
            cell,
            patches: Vec::new(),
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.patches.is_empty()
    }

    /// Lowest and highest surface.
    pub fn range(&self) -> (f64, f64) {
        (self.min, self.max)
    }

    /// The (x, z) bounds of everything added, if anything was.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        self.patches.iter().fold(None, |b, p| {
            let [a, c, d, e] = b.unwrap_or([p.x0, p.z0, p.x1, p.z1]);
            Some([a.min(p.x0), c.min(p.z0), d.max(p.x1), e.max(p.z1)])
        })
    }

    /// Add a surface given as vertex positions, `[x, y, z, x, y, z, …]`.
    pub fn add_triangles(&mut self, positions: &[f32]) {
        let n = positions.len() / 3;
        if n == 0 {
            return;
        }
        let (mut x0, mut z0, mut x1, mut z1) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for p in positions.chunks_exact(3) {
            let (x, z) = (p[0] as f64, p[2] as f64);
            x0 = x0.min(x);
            x1 = x1.max(x);
            z0 = z0.min(z);
            z1 = z1.max(z);
        }
        let c = self.cell;
        let nx = ((x1 - x0) / c).floor() as usize + 1;
        let nz = ((z1 - z0) / c).floor() as usize + 1;
        let mut h = vec![f32::NEG_INFINITY; nx * nz];
        for p in positions.chunks_exact(3) {
            let k = ((p[2] as f64 - z0) / c) as usize * nx + ((p[0] as f64 - x0) / c) as usize;
            h[k] = h[k].max(p[1]);
        }
        // Close pinholes: an empty cell with two or more filled neighbours
        // takes their mean (a vertex grid as fine as the cells leaves some).
        for _ in 0..2 {
            let g = h.clone();
            for z in 1..nz.saturating_sub(1) {
                for x in 1..nx.saturating_sub(1) {
                    let k = z * nx + x;
                    if g[k] > f32::NEG_INFINITY {
                        continue;
                    }
                    let (mut s, mut m) = (0.0, 0);
                    for o in [k - 1, k + 1, k - nx, k + nx] {
                        if g[o] > f32::NEG_INFINITY {
                            s += g[o];
                            m += 1;
                        }
                    }
                    if m >= 2 {
                        h[k] = s / m as f32;
                    }
                }
            }
        }
        for &v in &h {
            if v > f32::NEG_INFINITY {
                self.min = self.min.min(v as f64);
                self.max = self.max.max(v as f64);
            }
        }
        self.patches.push(Patch {
            x0,
            z0,
            x1: x0 + nx as f64 * c,
            z1: z0 + nz as f64 * c,
            nx,
            nz,
            h,
        });
    }

    /// The surface's top at (x, z), where there is surface.
    pub fn height_at(&self, x: f64, z: f64) -> Option<f64> {
        let mut best: Option<f64> = None;
        for p in &self.patches {
            if x < p.x0 || x >= p.x1 || z < p.z0 || z >= p.z1 {
                continue;
            }
            let i = ((x - p.x0) / self.cell) as usize;
            let j = ((z - p.z0) / self.cell) as usize;
            let v = p.h[j.min(p.nz - 1) * p.nx + i.min(p.nx - 1)];
            if v > f32::NEG_INFINITY {
                best = Some(best.map_or(v as f64, |b: f64| b.max(v as f64)));
            }
        }
        best
    }

    /// Where the ray from `o` along unit `d` first goes under the surface,
    /// within `max_t`: marched in steps under a cell (longer far away, where
    /// a cell is under a pixel anyway), refined by bisection.
    pub fn raycast(&self, o: V3, d: V3, max_t: f64) -> Option<V3> {
        if self.patches.is_empty() {
            return None;
        }
        let at = |t: f64| add_scaled(o, d, t);
        let below = |t: f64| {
            let p = at(t);
            self.height_at(p[0], p[2]).is_some_and(|h| p[1] <= h)
        };
        let (mut t, mut prev) = (0.0, 0.0);
        while t < max_t {
            let y = o[1] + d[1] * t;
            if y > self.max + 0.5 {
                // Above everything: skip straight down to the top.
                if d[1] >= 0.0 {
                    return None;
                }
                prev = t;
                t += (y - self.max) / -d[1] + 0.01;
                continue;
            }
            if y < self.min - 1.0 {
                return None;
            }
            if below(t) {
                let (mut a, mut b) = (prev, t);
                for _ in 0..10 {
                    let m = 0.5 * (a + b);
                    if below(m) {
                        b = m;
                    } else {
                        a = m;
                    }
                }
                return Some(at(b));
            }
            prev = t;
            t += (t * 0.002).clamp(0.2 * self.cell, 0.75 * self.cell);
        }
        None
    }
}

/// A camera pose: position, heading, pitch (radians) and vertical field of
/// view (degrees).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavPose {
    pub pos: V3,
    pub heading: f64,
    pub pitch: f64,
    pub fov: f64,
}

/// A place imagery was taken from, which street view stands at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Station {
    pub pos: V3,
    /// Unit view direction of the imagery.
    pub forward: V3,
    /// Vertical field of view of the imagery, degrees.
    pub fov: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavMode {
    Map,
    Street,
}

#[derive(Debug, Clone, Copy)]
enum Grip {
    /// Keep this surface point under the pointer.
    Pan(V3),
    /// Turn and tilt about this point.
    Orbit(V3),
    /// Street view: turn the view with the pointer.
    Look,
    /// Two pointers: pinch, twist, and both moving up or down to tilt.
    Two {
        centre: (f64, f64),
        spread: f64,
        angle: f64,
        pivot: V3,
    },
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    grip: Grip,
    last: (f64, f64),
    start: (f64, f64),
    t0: f64,
    moved: bool,
}

#[derive(Debug, Clone, Copy)]
struct Flight {
    from: NavPose,
    to: NavPose,
    t: f64,
    secs: f64,
    /// Height added at the middle of the flight, so long hops go up and over.
    arc: f64,
    then: Then,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Then {
    Nothing,
    Drive,
}

/// See the [module docs](self).
#[derive(Debug, Clone)]
pub struct MapNavigator {
    pub pose: NavPose,
    pub mode: NavMode,
    pub terrain: HeightField,
    /// The ground's level where there is no terrain.
    pub ground: f64,
    pub stations: Vec<Station>,
    /// The station street view is at (or last was).
    pub current: usize,
    /// Choosing where to enter street view: the next click on the map does.
    pub picking: bool,
    /// The station a click would go to, while picking.
    pub hover: Option<usize>,
    /// Field of view on the map, degrees.
    pub map_fov: f64,
    /// Furthest the map zooms out, metres from the point looked at.
    pub max_distance: f64,
    /// Lowest the map camera goes above the surface.
    pub clearance: f64,
    /// Driving along the stations in street view, and how fast (m/s).
    pub driving: bool,
    pub drive_speed: f64,
    viewport: (f64, f64),
    pointers: Vec<(i32, (f64, f64))>,
    drag: Option<Drag>,
    /// Pan this frame, and the glide velocity (m/s) a flick leaves.
    pan_step: (f64, f64),
    pan_vel: (f64, f64),
    last_pan: f64,
    flight: Option<Flight>,
    keys: HashSet<String>,
    drive_t: f64,
    time: f64,
    gesture: (f64, f64),
}

impl Default for MapNavigator {
    fn default() -> Self {
        Self::new()
    }
}

impl MapNavigator {
    pub fn new() -> Self {
        Self {
            pose: NavPose {
                pos: [0.0, 100.0, 0.0],
                heading: 0.0,
                pitch: -0.8,
                fov: 50.0,
            },
            mode: NavMode::Map,
            terrain: HeightField::new(2.0),
            ground: 0.0,
            stations: Vec::new(),
            current: 0,
            picking: false,
            hover: None,
            map_fov: 50.0,
            max_distance: 6000.0,
            clearance: 3.0,
            driving: false,
            drive_speed: 14.0,
            viewport: (1.0, 1.0),
            pointers: Vec::new(),
            drag: None,
            pan_step: (0.0, 0.0),
            pan_vel: (0.0, 0.0),
            last_pan: 0.0,
            flight: None,
            keys: HashSet::new(),
            drive_t: 0.0,
            time: 0.0,
            gesture: (1.0, 0.0),
        }
    }

    /// Viewport size in the same units as pointer positions (CSS pixels).
    pub fn set_viewport(&mut self, w: f64, h: f64) {
        self.viewport = (w.max(1.0), h.max(1.0));
    }

    pub fn is_flying(&self) -> bool {
        self.flight.is_some()
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    // ---- geometry of the view

    fn basis(&self) -> (V3, V3, V3) {
        let f = direction(self.pose.heading, self.pose.pitch);
        let l = f[0].hypot(f[2]).max(1e-9);
        let r = [-f[2] / l, 0.0, f[0] / l];
        let u = [
            r[1] * f[2] - r[2] * f[1],
            r[2] * f[0] - r[0] * f[2],
            r[0] * f[1] - r[1] * f[0],
        ];
        (f, r, u)
    }

    /// The unit ray through a point on screen.
    pub fn ray(&self, sx: f64, sy: f64) -> V3 {
        let (f, r, u) = self.basis();
        let (w, h) = self.viewport;
        let ty = (self.pose.fov.to_radians() / 2.0).tan();
        let x = (2.0 * sx / w - 1.0) * ty * w / h;
        let y = (1.0 - 2.0 * sy / h) * ty;
        let d = [0, 1, 2].map(|k| f[k] + r[k] * x + u[k] * y);
        let l = len(d);
        d.map(|v| v / l)
    }

    /// Where a world point is on screen, and how far in front; `None`
    /// behind the camera.
    pub fn project(&self, p: V3) -> Option<(f64, f64, f64)> {
        let (f, r, u) = self.basis();
        let v = sub(p, self.pose.pos);
        let z = dot(v, f);
        if z < 0.5 {
            return None;
        }
        let (w, h) = self.viewport;
        let ty = (self.pose.fov.to_radians() / 2.0).tan();
        let x = dot(v, r) / (z * ty * w / h);
        let y = dot(v, u) / (z * ty);
        Some(((x + 1.0) / 2.0 * w, (1.0 - y) / 2.0 * h, z))
    }

    /// The surface under a point on screen; else where its ray meets the
    /// ground level; else `None` (sky).
    pub fn pick(&self, sx: f64, sy: f64) -> Option<V3> {
        let d = self.ray(sx, sy);
        let o = self.pose.pos;
        self.terrain
            .raycast(o, d, 4.0 * self.max_distance)
            .or_else(|| {
                let s = (self.ground - o[1]) / d[1];
                (d[1] < -1e-3 && s > 0.0).then(|| add_scaled(o, d, s))
            })
    }

    /// The point in the middle of the view, or 200 m ahead at the sky.
    pub fn look_point(&self) -> V3 {
        let (w, h) = self.viewport;
        self.pick(w / 2.0, h / 2.0).unwrap_or_else(|| {
            add_scaled(
                self.pose.pos,
                direction(self.pose.heading, self.pose.pitch),
                200.0,
            )
        })
    }

    /// Height of the camera above the surface below it.
    pub fn altitude(&self) -> f64 {
        let p = self.pose.pos;
        p[1] - self.terrain.height_at(p[0], p[2]).unwrap_or(self.ground)
    }

    /// Metres per pixel in the middle of the view (for a scale bar).
    pub fn metres_per_pixel(&self) -> f64 {
        let d = len(sub(self.look_point(), self.pose.pos));
        2.0 * d * (self.pose.fov.to_radians() / 2.0).tan() / self.viewport.1
    }

    fn keep_above_ground(&mut self) {
        if self.mode != NavMode::Map {
            return;
        }
        let p = self.pose.pos;
        let floor = self.terrain.height_at(p[0], p[2]).unwrap_or(self.ground) + self.clearance;
        if p[1] < floor {
            self.pose.pos[1] = floor;
        }
    }

    /// Put `camera` where the pose says, with clip planes for its height.
    pub fn apply(&self, camera: &mut PerspectiveCamera) {
        let p = self.pose.pos;
        let f = direction(self.pose.heading, self.pose.pitch);
        camera.position = Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32);
        camera.target = Vector3::new(
            (p[0] + f[0]) as f32,
            (p[1] + f[1]) as f32,
            (p[2] + f[2]) as f32,
        );
        camera.up = Vector3::new(0.0, 1.0, 0.0);
        camera.fov = (self.pose.fov as f32).to_radians();
        let alt = self.altitude().max(1.0);
        camera.near = (alt * 0.004).clamp(0.05, 10.0) as f32;
        camera.far = (self.max_distance * 3.0).max(alt * 20.0) as f32;
    }

    // ---- flights

    /// Fly to `to` over `secs` seconds, eased, arcing up over long hops.
    pub fn fly_to(&mut self, to: NavPose, secs: f64) {
        self.start_flight(to, secs, Then::Nothing);
    }

    fn start_flight(&mut self, to: NavPose, secs: f64, then: Then) {
        let from = self.pose;
        let dist = (to.pos[0] - from.pos[0]).hypot(to.pos[2] - from.pos[2]);
        let arc = if dist > 150.0 {
            (dist * 0.3).min(600.0)
        } else {
            0.0
        };
        self.flight = Some(Flight {
            from,
            to,
            t: 0.0,
            secs: secs.max(1e-3),
            arc,
            then,
        });
        self.pan_vel = (0.0, 0.0);
    }

    fn step_flight(&mut self, dt: f64) {
        let Some(fl) = &mut self.flight else { return };
        fl.t += dt;
        let u = (fl.t / fl.secs).min(1.0);
        let e = if u < 0.5 {
            4.0 * u * u * u
        } else {
            1.0 - (-2.0 * u + 2.0).powi(3) / 2.0
        };
        let (a, b) = (fl.from, fl.to);
        let mut pos = [0, 1, 2].map(|k| lerp(a.pos[k], b.pos[k], e));
        pos[1] += fl.arc * (PI * e).sin();
        self.pose = NavPose {
            pos,
            heading: a.heading + ang_diff(a.heading, b.heading) * e,
            pitch: lerp(a.pitch, b.pitch, e),
            fov: lerp(a.fov, b.fov, e),
        };
        if u >= 1.0 {
            let then = fl.then;
            self.flight = None;
            if then == Then::Drive {
                self.start_drive();
            }
        }
    }

    /// A map view looking at `p` from `r` metres.
    pub fn orbit_pose(&self, p: V3, r: f64, heading: f64, pitch: f64) -> NavPose {
        NavPose {
            pos: add_scaled(p, direction(heading, pitch), -r),
            heading,
            pitch,
            fov: self.map_fov,
        }
    }

    /// The whole of the stations' path, seen across it; the terrain's middle
    /// without stations.
    pub fn overview(&self) -> NavPose {
        if self.stations.is_empty() {
            let [x0, z0, x1, z1] = self
                .terrain
                .bounds()
                .unwrap_or([-100.0, -100.0, 100.0, 100.0]);
            let c = [(x0 + x1) / 2.0, self.ground, (z0 + z1) / 2.0];
            return self.orbit_pose(c, (x1 - x0).max(z1 - z0).max(100.0) * 0.8, 0.0, -0.8);
        }
        let n = self.stations.len() as f64;
        let mut m = [0.0; 3];
        for s in &self.stations {
            for k in 0..3 {
                m[k] += s.pos[k] / n;
            }
        }
        let (a, b) = (
            self.stations[0].pos,
            self.stations[self.stations.len() - 1].pos,
        );
        let span = (a[0] - b[0]).hypot(a[2] - b[2]).max(300.0);
        let along = (b[0] - a[0]).atan2(-(b[2] - a[2]));
        self.orbit_pose(m, span * 0.62, along - PI / 2.0, -0.8)
    }

    pub fn go_overview(&mut self) {
        self.set_mode(NavMode::Map);
        let to = self.overview();
        self.fly_to(to, 1.2);
    }

    /// Zoom by `factor` about the middle of the view (animated); in street
    /// view, the field of view by its square root.
    pub fn zoom_middle(&mut self, factor: f64) {
        match self.mode {
            NavMode::Map => {
                let (w, h) = self.viewport;
                self.zoom_at(w / 2.0, h / 2.0, factor, 0.3);
            }
            NavMode::Street => self.pose.fov = (self.pose.fov * factor.sqrt()).clamp(15.0, 100.0),
        }
    }

    /// Turn to face north (about the middle of the view, on the map).
    pub fn reset_north(&mut self) {
        let to = match self.mode {
            NavMode::Map => self.orbit_about(self.look_point(), Some(0.0), None),
            NavMode::Street => NavPose {
                heading: 0.0,
                ..self.pose
            },
        };
        self.fly_to(to, 0.6);
    }

    /// Between looking straight down (2D) and a tilted view (3D).
    pub fn toggle_tilt(&mut self) {
        if self.mode != NavMode::Map {
            return;
        }
        let pitch = if self.pose.pitch < -1.3 { -0.75 } else { -1.55 };
        let to = self.orbit_about(self.look_point(), None, Some(pitch));
        self.fly_to(to, 0.6);
    }

    // ---- map moves

    fn set_mode(&mut self, m: NavMode) {
        self.mode = m;
        if m == NavMode::Map {
            self.driving = false;
        } else {
            self.picking = false;
        }
    }

    /// Zoom by `factor` (under 1 is in) toward the surface under a point on
    /// screen; animated over `secs` if that is above 0.
    pub fn zoom_at(&mut self, sx: f64, sy: f64, factor: f64, secs: f64) {
        let Some(g) = self.pick(sx, sy) else { return };
        let d = len(sub(self.pose.pos, g)).max(1e-6);
        let nd = (d * factor).clamp(4.0, self.max_distance);
        let pos = add_scaled(g, sub(self.pose.pos, g), nd / d);
        if secs > 0.0 {
            self.fly_to(NavPose { pos, ..self.pose }, secs);
        } else {
            self.pose.pos = pos;
            self.keep_above_ground();
        }
    }

    fn orbit_about(&self, pivot: V3, heading: Option<f64>, pitch: Option<f64>) -> NavPose {
        let r = len(sub(self.pose.pos, pivot));
        let heading = heading.unwrap_or(self.pose.heading);
        let pitch = pitch.unwrap_or(self.pose.pitch).clamp(-1.55, -0.05);
        NavPose {
            fov: self.pose.fov,
            ..self.orbit_pose(pivot, r, heading, pitch)
        }
    }

    /// Turn by `dh` and tilt by `dp` (radians) about `pivot`.
    pub fn rotate_tilt(&mut self, dh: f64, dp: f64, pivot: V3) {
        self.pose = self.orbit_about(
            pivot,
            Some(self.pose.heading + dh),
            Some(self.pose.pitch + dp),
        );
        self.keep_above_ground();
    }

    /// Slide the view so the surface point `g` (at its own level) is under
    /// the screen point.
    fn pan_to(&mut self, g: V3, sx: f64, sy: f64) {
        let d = self.ray(sx, sy);
        if d[1] > -0.02 {
            return;
        }
        let s = (g[1] - self.pose.pos[1]) / d[1];
        if s <= 0.0 || s > 20.0 * self.max_distance {
            return;
        }
        let q = add_scaled(self.pose.pos, d, s);
        let mv = (g[0] - q[0], g[2] - q[2]);
        self.pose.pos[0] += mv.0;
        self.pose.pos[2] += mv.1;
        self.pan_step.0 += mv.0;
        self.pan_step.1 += mv.1;
        self.last_pan = self.time;
        self.keep_above_ground();
    }

    // ---- street view

    /// The station nearest a point (horizontally), within `within` metres.
    pub fn nearest_station(&self, p: V3, within: f64) -> Option<usize> {
        self.stations
            .iter()
            .enumerate()
            .map(|(i, s)| (i, (s.pos[0] - p[0]).hypot(s.pos[2] - p[2])))
            .filter(|x| x.1 < within)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|x| x.0)
    }

    /// Stand at station `i`: looking its imagery's way, or keeping the
    /// current heading; animated over `secs` if that is above 0.
    pub fn go_to(&mut self, i: usize, keep_look: bool, secs: f64) {
        let Some(s) = self.stations.get(i).copied() else {
            return;
        };
        self.current = i;
        self.drive_t = i as f64;
        let (h, p) = heading_pitch(s.forward);
        let to = if keep_look {
            NavPose {
                pos: s.pos,
                heading: self.pose.heading,
                pitch: self.pose.pitch.clamp(-0.6, 0.4),
                fov: self.pose.fov,
            }
        } else {
            NavPose {
                pos: s.pos,
                heading: h,
                pitch: p,
                fov: s.fov,
            }
        };
        self.set_mode(NavMode::Street);
        if secs > 0.0 {
            self.fly_to(to, secs);
        } else {
            self.flight = None;
            self.pose = to;
        }
    }

    /// Into street view at station `i`, swooping down from the map.
    pub fn enter_street(&mut self, i: usize) {
        let secs = if self.mode == NavMode::Map { 1.3 } else { 0.6 };
        self.go_to(i, false, secs);
    }

    /// Into street view at the station nearest the middle of the view.
    pub fn enter_street_here(&mut self) -> bool {
        match self.nearest_station(self.look_point(), f64::INFINITY) {
            Some(i) => {
                self.enter_street(i);
                true
            }
            None => false,
        }
    }

    /// Back up to the map, above where street view was.
    pub fn exit_street(&mut self) {
        let p = self.pose.pos;
        let g = [
            p[0],
            self.terrain.height_at(p[0], p[2]).unwrap_or(p[1] - 1.6),
            p[2],
        ];
        self.set_mode(NavMode::Map);
        let to = self.orbit_pose(g, 180.0, self.pose.heading, -0.75);
        self.fly_to(to, 1.1);
    }

    /// To the next station ahead (`sign` 1) or behind (−1) along the heading.
    pub fn step(&mut self, sign: f64) {
        let f = direction(self.pose.heading, 0.0);
        // From where a hop under way lands, so quick presses keep going.
        let here = self.flight.map_or(self.pose.pos, |f| f.to.pos);
        let best = self
            .stations
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.current)
            .filter_map(|(i, s)| {
                let v = (s.pos[0] - here[0], s.pos[2] - here[2]);
                let d = v.0.hypot(v.1);
                let cos = sign * (v.0 * f[0] + v.1 * f[2]) / d.max(1e-9);
                (d >= 1.0 && d <= 60.0 && cos >= 0.7).then_some((i, d * (2.0 - cos)))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = best {
            self.driving = false;
            self.go_to(i, true, 0.45);
        }
    }

    /// Start or stop driving along the stations from the current one.
    pub fn toggle_drive(&mut self) {
        if self.mode == NavMode::Map {
            if let Some(i) = self.nearest_station(self.look_point(), f64::INFINITY) {
                self.go_to(i, false, 1.3);
                if let Some(f) = &mut self.flight {
                    f.then = Then::Drive;
                }
            }
            return;
        }
        if self.driving {
            self.driving = false;
        } else {
            self.start_drive();
        }
    }

    fn start_drive(&mut self) {
        self.driving = true;
        self.drive_t = self.current as f64;
        if let Some(s) = self.stations.get(self.current) {
            self.pose.fov = s.fov;
        }
    }

    fn drive(&mut self, dt: f64) {
        let n = self.stations.len();
        let mut i = self.drive_t as usize;
        if n < 2 || i >= n - 1 {
            self.driving = false;
            return;
        }
        let (a, b) = (self.stations[i].pos, self.stations[i + 1].pos);
        self.drive_t += self.drive_speed * dt / len(sub(b, a)).max(0.5);
        i = (self.drive_t as usize).min(n - 2);
        let u = (self.drive_t - i as f64).min(1.0);
        let (p, q) = (self.stations[i].pos, self.stations[i + 1].pos);
        self.pose.pos = [0, 1, 2].map(|k| lerp(p[k], q[k], u));
        // Look a few stations ahead, so the heading turns smoothly.
        let ahead = self.stations[(i + 4).min(n - 1)].pos;
        let f = sub(ahead, self.pose.pos);
        let l = len(f);
        if l > 1.0 {
            let (h, pt) = heading_pitch(f.map(|v| v / l));
            let k = (dt * 3.0).min(1.0);
            self.pose.heading += ang_diff(self.pose.heading, h) * k;
            self.pose.pitch += (pt * 0.5 - self.pose.pitch) * k;
        }
        self.current = i;
    }

    // ---- input

    /// A pointer went down. `button` is the DOM's (0 main, 2 secondary);
    /// `modifier` is ctrl, shift or alt held — rotate instead of pan.
    pub fn pointer_down(&mut self, id: i32, x: f64, y: f64, button: i32, modifier: bool) {
        self.pointers.retain(|p| p.0 != id);
        self.pointers.push((id, (x, y)));
        self.flight = None;
        self.pan_vel = (0.0, 0.0);
        self.driving = false;
        if self.pointers.len() == 2 {
            let grip = self.two_finger();
            self.drag = Some(Drag {
                grip,
                last: (x, y),
                start: (x, y),
                t0: self.time,
                moved: true,
            });
            return;
        }
        if self.pointers.len() > 2 {
            return;
        }
        let grip = match self.mode {
            NavMode::Street => Grip::Look,
            NavMode::Map if button == 2 || modifier => Grip::Orbit(self.look_point()),
            NavMode::Map => match self.pick(x, y) {
                Some(g) => Grip::Pan(g),
                None => Grip::Orbit(self.look_point()),
            },
        };
        self.drag = Some(Drag {
            grip,
            last: (x, y),
            start: (x, y),
            t0: self.time,
            moved: false,
        });
    }

    /// Turning and tilting about the middle of the view from a control (a
    /// compass dragged, say), whatever the pointer is over.
    pub fn rotate_down(&mut self, id: i32, x: f64, y: f64) {
        self.pointers.retain(|p| p.0 != id);
        self.pointers.push((id, (x, y)));
        self.flight = None;
        let grip = if self.mode == NavMode::Map {
            Grip::Orbit(self.look_point())
        } else {
            Grip::Look
        };
        self.drag = Some(Drag {
            grip,
            last: (x, y),
            start: (x, y),
            t0: self.time,
            moved: true,
        });
    }

    fn two_finger(&self) -> Grip {
        let (a, b) = (self.pointers[0].1, self.pointers[1].1);
        let centre = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        Grip::Two {
            centre,
            spread: (a.0 - b.0).hypot(a.1 - b.1).max(1.0),
            angle: (b.1 - a.1).atan2(b.0 - a.0),
            pivot: self
                .pick(centre.0, centre.1)
                .unwrap_or_else(|| self.look_point()),
        }
    }

    pub fn pointer_move(&mut self, id: i32, x: f64, y: f64) {
        let Some(slot) = self.pointers.iter().position(|p| p.0 == id) else {
            // Hovering.
            if self.picking {
                self.hover = self.pick(x, y).and_then(|p| self.nearest_station(p, 120.0));
            }
            return;
        };
        self.pointers[slot].1 = (x, y);
        let Some(mut drag) = self.drag else { return };
        if (x - drag.start.0).hypot(y - drag.start.1) > 4.0 {
            drag.moved = true;
        }
        if !drag.moved {
            self.drag = Some(drag);
            return;
        }
        let (dx, dy) = (x - drag.last.0, y - drag.last.1);
        drag.last = (x, y);
        match drag.grip {
            Grip::Two {
                centre,
                spread,
                angle,
                pivot,
            } => {
                if self.pointers.len() < 2 {
                    return;
                }
                let Grip::Two {
                    centre: c,
                    spread: s,
                    angle: a,
                    ..
                } = self.two_finger()
                else {
                    unreachable!()
                };
                match self.mode {
                    NavMode::Map => {
                        self.zoom_at(c.0, c.1, spread / s, 0.0);
                        // Both fingers moving up or down together tilt.
                        let tilt = if (s - spread).abs() < 4.0 {
                            (centre.1 - c.1) * 0.004
                        } else {
                            0.0
                        };
                        self.rotate_tilt(-ang_diff(angle, a), tilt, pivot);
                    }
                    NavMode::Street => {
                        self.pose.fov = (self.pose.fov * spread / s).clamp(15.0, 100.0);
                        self.pose.heading -= ang_diff(angle, a);
                    }
                }
                drag.grip = Grip::Two {
                    centre: c,
                    spread: s,
                    angle: a,
                    pivot,
                };
            }
            Grip::Look => {
                // Grab the scene: it moves with the pointer.
                let k = self.pose.fov / self.viewport.1 * PI / 180.0;
                self.pose.heading -= dx * k;
                self.pose.pitch = (self.pose.pitch + dy * k).clamp(-1.5, 1.5);
            }
            Grip::Orbit(pivot) => self.rotate_tilt(dx * 0.005, -dy * 0.004, pivot),
            Grip::Pan(g) => self.pan_to(g, x, y),
        }
        self.drag = Some(drag);
    }

    /// A pointer went up; a press that did not move is a click.
    pub fn pointer_up(&mut self, id: i32, x: f64, y: f64) {
        if !self.pointers.iter().any(|p| p.0 == id) {
            return;
        }
        self.pointers.retain(|p| p.0 != id);
        let Some(drag) = self.drag else { return };
        if let Grip::Two { .. } = drag.grip {
            // One finger left: carry on panning from where it is.
            self.drag = None;
            if let Some(&(_, (px, py))) = self.pointers.first() {
                let grip = match self.mode {
                    NavMode::Map => self.pick(px, py).map_or(Grip::Look, Grip::Pan),
                    NavMode::Street => Grip::Look,
                };
                self.drag = Some(Drag {
                    grip,
                    last: (px, py),
                    start: (px, py),
                    t0: self.time,
                    moved: true,
                });
            }
            return;
        }
        if !self.pointers.is_empty() {
            return;
        }
        self.drag = None;
        if matches!(drag.grip, Grip::Pan(_)) && self.time - self.last_pan > 0.06 {
            self.pan_vel = (0.0, 0.0);
        }
        if !drag.moved && self.time - drag.t0 < 0.5 {
            self.click(x, y);
        }
    }

    /// A click: while picking, or in street view, go to the station nearest
    /// the surface clicked.
    pub fn click(&mut self, x: f64, y: f64) {
        if !(self.picking || self.mode == NavMode::Street) {
            return;
        }
        let Some(p) = self.pick(x, y) else { return };
        let within = if self.picking { 120.0 } else { 40.0 };
        let Some(i) = self.nearest_station(p, within) else {
            return;
        };
        if self.picking {
            self.enter_street(i);
        } else if i != self.current {
            self.go_to(i, true, 0.5);
        }
    }

    pub fn double_click(&mut self, x: f64, y: f64) {
        if self.mode == NavMode::Map && !self.picking {
            self.zoom_at(x, y, 0.4, 0.45);
        }
    }

    /// Wheel or trackpad scroll in pixels. A pinch on a trackpad arrives as
    /// a wheel with ctrl held; a sideways two-finger swipe pans.
    pub fn wheel(&mut self, x: f64, y: f64, dx: f64, dy: f64, ctrl: bool) {
        self.flight = None;
        match self.mode {
            NavMode::Street => {
                self.pose.fov = (self.pose.fov * (dy * 0.001).exp()).clamp(15.0, 100.0)
            }
            NavMode::Map if !ctrl && dx.abs() > dy.abs() => {
                if let Some(g) = self.pick(x, y) {
                    self.pan_to(g, x - dx, y - dy);
                }
            }
            NavMode::Map => {
                let k = if ctrl { 0.006 } else { 0.0015 };
                self.zoom_at(x, y, (dy * k).exp(), 0.0);
            }
        }
    }

    /// Safari's trackpad `gesturestart`.
    pub fn gesture_start(&mut self) {
        self.gesture = (1.0, 0.0);
        self.flight = None;
    }

    /// Safari's `gesturechange`: cumulative `scale` and `rotation` (degrees,
    /// clockwise) since the start, about the screen point (cx, cy).
    pub fn gesture_change(&mut self, cx: f64, cy: f64, scale: f64, rotation: f64) {
        let (s0, r0) = self.gesture;
        self.gesture = (scale, rotation);
        let ds = s0 / scale.max(1e-3);
        let dr = (rotation - r0).to_radians();
        match self.mode {
            NavMode::Map => {
                self.zoom_at(cx, cy, ds, 0.0);
                let pivot = self.look_point();
                self.rotate_tilt(-dr, 0.0, pivot);
            }
            NavMode::Street => {
                self.pose.fov = (self.pose.fov * ds).clamp(15.0, 100.0);
                self.pose.heading -= dr;
            }
        }
    }

    /// A key went down (the DOM's `key`, any case). Returns whether the
    /// navigator used it (so the page can stop it scrolling).
    pub fn key_down(&mut self, key: &str) -> bool {
        let k = key.to_lowercase();
        let street = self.mode == NavMode::Street;
        let (w, h) = self.viewport;
        match k.as_str() {
            "escape" => {
                if self.picking {
                    self.picking = false;
                } else if street {
                    self.exit_street();
                } else {
                    return false;
                }
            }
            "o" => self.go_overview(),
            "n" => self.reset_north(),
            "enter" => {
                self.enter_street_here();
            }
            " " => self.toggle_drive(),
            "arrowup" if street => self.step(1.0),
            "arrowdown" if street => self.step(-1.0),
            "+" | "=" if !street => self.zoom_at(w / 2.0, h / 2.0, 0.5, 0.3),
            "-" | "_" if !street => self.zoom_at(w / 2.0, h / 2.0, 2.0, 0.3),
            "+" | "=" => self.pose.fov = (self.pose.fov / 1.4).clamp(15.0, 100.0),
            "-" | "_" => self.pose.fov = (self.pose.fov * 1.4).clamp(15.0, 100.0),
            "w" | "a" | "s" | "d" | "q" | "e" | "shift" | "arrowleft" | "arrowright"
            | "arrowup" | "arrowdown" => {
                self.keys.insert(k.clone());
                return k.starts_with("arrow");
            }
            _ => return false,
        }
        true
    }

    pub fn key_up(&mut self, key: &str) {
        self.keys.remove(&key.to_lowercase());
    }

    /// Forget held keys (the window lost focus).
    pub fn clear_keys(&mut self) {
        self.keys.clear();
    }

    // ---- per frame

    /// Advance flights, driving, held keys and gliding by `dt` seconds.
    pub fn tick(&mut self, dt: f64) {
        let dt = dt.clamp(0.0, 0.1);
        self.time += dt;
        self.step_flight(dt);
        if self.driving {
            self.drive(dt);
        }
        self.held_keys(dt);
        // A flick: the pan's speed at release carries on and dies away.
        if self.drag.is_some() {
            if dt > 0.0 {
                let v = (self.pan_step.0 / dt, self.pan_step.1 / dt);
                self.pan_vel = (
                    lerp(self.pan_vel.0, v.0, 0.5),
                    lerp(self.pan_vel.1, v.1, 0.5),
                );
            }
        } else if self.pan_vel != (0.0, 0.0) {
            self.pose.pos[0] += self.pan_vel.0 * dt;
            self.pose.pos[2] += self.pan_vel.1 * dt;
            let k = (-dt * 6.0).exp();
            self.pan_vel = (self.pan_vel.0 * k, self.pan_vel.1 * k);
            if self.pan_vel.0.hypot(self.pan_vel.1) < 0.05 {
                self.pan_vel = (0.0, 0.0);
            }
            self.keep_above_ground();
        }
        self.pan_step = (0.0, 0.0);
    }

    fn held_keys(&mut self, dt: f64) {
        let keys = self.keys.clone();
        let has = |k: &str| keys.contains(k);
        let fast = if has("shift") { 4.0 } else { 1.0 };
        let s = (self.altitude() * 1.2).max(12.0) * fast * dt;
        let hd = self.pose.heading;
        let fwd = [hd.sin(), 0.0, -hd.cos()];
        let right = [hd.cos(), 0.0, hd.sin()];
        let mut d = [0.0; 3];
        let push = |d: &mut V3, v: V3, k: f64| (0..3).for_each(|j| d[j] += v[j] * k);
        let axis = |a: &str, b: &str| (has(a) as i32 - has(b) as i32) as f64;
        push(&mut d, fwd, s * axis("w", "s"));
        push(&mut d, right, s * axis("d", "a"));
        d[1] += s * axis("e", "q");
        match self.mode {
            NavMode::Map if has("shift") => {
                let (turn, tilt) = (
                    axis("arrowright", "arrowleft"),
                    axis("arrowup", "arrowdown"),
                );
                if turn != 0.0 || tilt != 0.0 {
                    self.flight = None;
                    let pivot = self.look_point();
                    self.rotate_tilt(turn * dt * 1.2, tilt * dt * 0.8, pivot);
                }
            }
            NavMode::Map => {
                push(&mut d, fwd, s * axis("arrowup", "arrowdown"));
                push(&mut d, right, s * axis("arrowright", "arrowleft"));
            }
            NavMode::Street => self.pose.heading += axis("arrowright", "arrowleft") * dt * 1.5,
        }
        if d.iter().any(|v| *v != 0.0) {
            self.flight = None;
            self.driving = false;
            self.pan_vel = (0.0, 0.0);
            self.pose.pos = [0, 1, 2].map(|j| self.pose.pos[j] + d[j]);
            self.keep_above_ground();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 400 m square of ground at y = 0 with a 20 m hill at its middle.
    fn hilly() -> MapNavigator {
        let mut pos = Vec::new();
        for i in -200..=200 {
            for j in -200..=200 {
                let (x, z) = (i as f32, j as f32);
                let y = 20.0 * (-(x * x + z * z) / 800.0).exp();
                pos.extend([x, y, z]);
            }
        }
        let mut n = MapNavigator::new();
        n.terrain.add_triangles(&pos);
        n.set_viewport(800.0, 600.0);
        n.pose = NavPose {
            pos: [0.0, 150.0, 200.0],
            heading: 0.0,
            pitch: -0.6,
            fov: 50.0,
        };
        n
    }

    fn near(a: V3, b: V3, tol: f64) -> bool {
        len(sub(a, b)) < tol
    }

    #[test]
    fn picks_the_hilltop_not_the_ground_plane() {
        let mut n = hilly();
        n.pose = NavPose {
            pos: [0.0, 100.0, 0.0],
            heading: 0.0,
            pitch: -PI / 2.0 + 1e-3,
            fov: 50.0,
        };
        let p = n.pick(400.0, 300.0).unwrap();
        assert!((p[1] - 20.0).abs() < 0.5, "{p:?}");
        // The ray's own point projects back to where it was picked.
        let (sx, sy, _) = n.project(n.pick(250.0, 120.0).unwrap()).unwrap();
        assert!((sx - 250.0).abs() < 0.5 && (sy - 120.0).abs() < 0.5);
    }

    #[test]
    fn panning_keeps_the_grabbed_point_under_the_pointer() {
        let mut n = hilly();
        let g = n.pick(300.0, 350.0).unwrap();
        n.pointer_down(1, 300.0, 350.0, 0, false);
        for k in 1..=10 {
            n.pointer_move(1, 300.0 + 12.0 * k as f64, 350.0 - 6.0 * k as f64);
        }
        let (sx, sy, _) = n.project(g).unwrap();
        assert!(
            (sx - 420.0).abs() < 1.0 && (sy - 290.0).abs() < 1.0,
            "{sx} {sy}"
        );
        n.pointer_up(1, 420.0, 290.0);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor_and_stays_above_ground() {
        let mut n = hilly();
        let g = n.pick(500.0, 260.0).unwrap();
        n.wheel(500.0, 260.0, 0.0, -300.0, false);
        let (sx, sy, _) = n.project(g).unwrap();
        assert!((sx - 500.0).abs() < 1.0 && (sy - 260.0).abs() < 1.0);
        for _ in 0..50 {
            n.wheel(400.0, 300.0, 0.0, -1000.0, false);
        }
        assert!(n.altitude() >= n.clearance - 1e-6, "{}", n.altitude());
    }

    #[test]
    fn rotating_keeps_the_middle_of_the_view() {
        let mut n = hilly();
        let mid = n.look_point();
        n.pointer_down(1, 400.0, 300.0, 2, false);
        n.pointer_move(1, 480.0, 260.0);
        n.pointer_up(1, 480.0, 260.0);
        assert!(n.pose.heading > 0.1 && n.pose.pitch > -0.6);
        assert!(
            near(n.look_point(), mid, 0.5),
            "{:?} vs {mid:?}",
            n.look_point()
        );
    }

    #[test]
    fn pinch_zooms_and_twist_turns() {
        let mut n = hilly();
        let (d0, h0) = (len(sub(n.pose.pos, n.look_point())), n.pose.heading);
        n.pointer_down(1, 350.0, 300.0, 0, false);
        n.pointer_down(2, 450.0, 300.0, 0, false);
        // Spread apart and twist clockwise on screen.
        n.pointer_move(1, 300.0, 280.0);
        n.pointer_move(2, 500.0, 320.0);
        n.pointer_up(2, 500.0, 320.0);
        n.pointer_up(1, 300.0, 280.0);
        assert!(len(sub(n.pose.pos, n.look_point())) < d0 * 0.8);
        assert!(n.pose.heading < h0);
    }

    #[test]
    fn a_flick_glides_and_stops() {
        let mut n = hilly();
        n.pointer_down(1, 400.0, 300.0, 0, false);
        for k in 1..=5 {
            n.pointer_move(1, 400.0 + 20.0 * k as f64, 300.0);
            n.tick(1.0 / 60.0);
        }
        n.pointer_up(1, 500.0, 300.0);
        let before = n.pose.pos;
        n.tick(1.0 / 60.0);
        assert!(!near(n.pose.pos, before, 1e-3));
        for _ in 0..300 {
            n.tick(1.0 / 60.0);
        }
        let after = n.pose.pos;
        n.tick(1.0 / 60.0);
        assert!(near(n.pose.pos, after, 1e-9));
    }

    #[test]
    fn street_view_enters_steps_and_exits() {
        let mut n = hilly();
        for i in 0..10 {
            let z = 150.0 - 10.0 * i as f64;
            n.stations.push(Station {
                pos: [100.0, 1.6, z],
                forward: [0.0, 0.0, -1.0],
                fov: 40.0,
            });
        }
        n.picking = true;
        let (sx, sy, _) = n.project([100.0, 0.0, 120.0]).unwrap();
        n.pointer_down(1, sx, sy, 0, false);
        n.pointer_up(1, sx, sy);
        assert_eq!(n.mode, NavMode::Street);
        assert_eq!(n.current, 3);
        for _ in 0..120 {
            n.tick(1.0 / 60.0);
        }
        assert!(near(n.pose.pos, n.stations[3].pos, 1e-6) && !n.is_flying());
        // Facing −z (north), forward is the next station.
        n.key_down("ArrowUp");
        assert_eq!(n.current, 4);
        n.key_down("ArrowDown");
        assert_eq!(n.current, 3);
        n.key_down("Escape");
        assert_eq!(n.mode, NavMode::Map);
        for _ in 0..120 {
            n.tick(1.0 / 60.0);
        }
        assert!(n.altitude() > 50.0);
    }

    #[test]
    fn north_up_and_clockwise_heading() {
        let d = direction(0.0, 0.0);
        assert!(near(d, [0.0, 0.0, -1.0], 1e-12));
        let d = direction(PI / 2.0, 0.0);
        assert!(near(d, [1.0, 0.0, 0.0], 1e-12));
        let (h, p) = heading_pitch(direction(2.0, -0.3));
        assert!((h - 2.0).abs() < 1e-12 && (p + 0.3).abs() < 1e-12);
    }
}
