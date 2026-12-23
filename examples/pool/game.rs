//! The game: rules, the scene, the HUD and the input, everything of the pool
//! example but the window. `examples/pool.rs` runs it in a winit window and
//! `crates/threers-pool` in a browser canvas; both feed [`App`] the pointer,
//! keys and the time, and draw its scene and overlay.

use crate::physics::{v3, Ball, Event, Params, Stroke, Table, DT, MISCUE, R, V3};
use std::sync::Arc;

use threers::cameras::Camera;
use threers::overlay::Overlay;
use threers::textures::{Texture, TextureFormat};
use threers::{
    AmbientLight, BasicMaterial, BoxGeometry, BufferAttribute, BufferGeometry, Color,
    CylinderGeometry, DirectionalLight, Mesh, Object3D, ObjectId, OrbitControls, PerspectiveCamera,
    PointerEvent, Quaternion, Raycaster, Scene, SphereGeometry, StandardMaterial, Vector2, Vector3,
};

// ---------------------------------------------------------------------------
// Between the physics' frame (x along, y across, z up, ball centres at z = 0)
// and the scene's (y up, the bed's surface at y = 0).

pub fn world(p: V3) -> Vector3 {
    Vector3::new(p.x as f32, (p.z + R) as f32, -p.y as f32)
}

pub fn table_point(v: Vector3) -> V3 {
    v3(v.x as f64, -v.z as f64, v.y as f64 - R)
}

/// The same map applied to a rotation: its axis turns like a position.
pub fn world_rotation(q: [f64; 4]) -> Quaternion {
    Quaternion {
        w: q[0] as f32,
        x: q[1] as f32,
        y: q[3] as f32,
        z: -q[2] as f32,
    }
}

// ---------------------------------------------------------------------------
// Balls

pub const COLOURS: [u32; 8] = [
    0xf4f1e6, 0xf2b705, 0x1c46b4, 0xcf1f1f, 0x5b2d8e, 0xf06a1c, 0x14804a, 0x7c1c22,
];

pub fn ball_colour(n: usize) -> [u8; 3] {
    let hex = match n {
        0 => COLOURS[0],
        8 => 0x151515,
        n => COLOURS[(n - 1) % 7 + 1],
    };
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

/// A glyph mask for `n`, drawn by the overlay's text renderer, with the box
/// its ink occupies.
pub struct Glyph {
    alpha: Vec<u8>,
    width: usize,
    centre: (f32, f32),
    height: f32,
}

pub fn glyph(n: usize) -> Glyph {
    let (w, h) = (192u32, 96u32);
    let mut o = Overlay::new(w, h);
    o.fill(Color::new(1.0, 1.0, 1.0));
    o.text_size(64.0);
    o.text_weight(700);
    o.text_centered(w as f32 / 2.0, 12.0, &n.to_string());
    let px = o.pixels();
    let alpha: Vec<u8> = px.chunks_exact(4).map(|p| p[3]).collect();
    let (mut x0, mut y0, mut x1, mut y1) = (w as usize, h as usize, 0, 0);
    for y in 0..h as usize {
        for x in 0..w as usize {
            if alpha[y * w as usize + x] > 64 {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    Glyph {
        alpha,
        width: w as usize,
        centre: ((x0 + x1) as f32 / 2.0, (y0 + y1) as f32 / 2.0),
        height: (y1 - y0 + 1) as f32,
    }
}

impl Glyph {
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let (xi, yi) = (x.floor() as i64, y.floor() as i64);
        let h = self.alpha.len() / self.width;
        if xi < 0 || yi < 0 || xi as usize >= self.width || yi as usize >= h {
            return 0.0;
        }
        self.alpha[yi as usize * self.width + xi as usize] as f32 / 255.0
    }
}

/// An equirectangular texture for ball `n`, laid out as `SphereGeometry`'s
/// UVs are: row 0 at the top pole, `phi` round from `-x`.
pub fn ball_texture(n: usize) -> Texture {
    let (w, h) = (512usize, 256usize);
    let base = ball_colour(n);
    let white = [244u8, 241, 230];
    let stripe = n > 8;
    let glyph = (n > 0).then(|| glyph(n));
    let spots = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let disc = 0.45f32; // angular radius of the number's white disc
    let mut data = vec![0u8; w * h * 4];
    for row in 0..h {
        for col in 0..w {
            let mut acc = [0.0f32; 3];
            for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let theta = std::f32::consts::PI * (row as f32 + sy) / h as f32;
                let phi = std::f32::consts::TAU * (col as f32 + sx) / w as f32;
                let d = [
                    -phi.cos() * theta.sin(),
                    theta.cos(),
                    phi.sin() * theta.sin(),
                ];
                let mut c = if stripe && d[1].abs() > 0.45 {
                    white
                } else {
                    base
                };
                if let Some(g) = &glyph {
                    // A white disc on each side, the number in it.
                    for side in [1.0f32, -1.0] {
                        let facing = d[0] * side;
                        if facing < disc.cos() {
                            continue;
                        }
                        c = white;
                        // Seen from outside: up is +y, right is (−c) × y.
                        let right = [0.0, 0.0, -side];
                        let s = (d[0] * right[0] + d[2] * right[2]) / facing / disc.tan();
                        let t = d[1] / facing / disc.tan();
                        let scale = g.height / 1.15;
                        let a = g.at(g.centre.0 + s * scale, g.centre.1 - t * scale);
                        for ch in &mut c {
                            *ch = (*ch as f32 * (1.0 - a) + 20.0 * a) as u8;
                        }
                    }
                } else {
                    // The cue ball: red spots on its axes, to show the spin.
                    for s in &spots {
                        if d[0] * s[0] + d[1] * s[1] + d[2] * s[2] > 0.11f32.cos() {
                            c = [200, 30, 30];
                        }
                    }
                }
                for k in 0..3 {
                    acc[k] += c[k] as f32 / 4.0;
                }
            }
            let i = (row * w + col) * 4;
            data[i..i + 4].copy_from_slice(&[acc[0] as u8, acc[1] as u8, acc[2] as u8, 255]);
        }
    }
    Texture::new(w as u32, h as u32, TextureFormat::Rgba8UnormSrgb, data)
}

// ---------------------------------------------------------------------------
// The table

/// A prism standing on a convex polygon (in the table's plane), from `y0` to
/// `y1`, with flat normals.
pub fn prism(poly: &[V3], y0: f32, y1: f32) -> BufferGeometry {
    let mut poly = poly.to_vec();
    let area: f64 = (0..poly.len())
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    if area < 0.0 {
        poly.reverse();
    }
    let at = |p: V3, y: f32| Vector3::new(p.x as f32, y, -p.y as f32);
    let mut pos = Vec::new();
    let mut nor = Vec::new();
    let mut tri = |a: Vector3, b: Vector3, c: Vector3| {
        let n = (b - a).cross(c - a).normalize();
        for v in [a, b, c] {
            pos.extend_from_slice(&[v.x, v.y, v.z]);
            nor.extend_from_slice(&[n.x, n.y, n.z]);
        }
    };
    // Anticlockwise seen from above in the table's frame stays so in the
    // scene's, so the fan faces up.
    for i in 1..poly.len() - 1 {
        tri(at(poly[0], y1), at(poly[i], y1), at(poly[i + 1], y1));
    }
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        tri(at(a, y0), at(b, y0), at(b, y1));
        tri(at(a, y0), at(b, y1), at(a, y1));
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(pos, 3));
    g.set_attribute("normal", BufferAttribute::new(nor, 3));
    g
}

pub const CUSHION_TOP: f32 = 0.040;
pub const CUSHION_WIDTH: f64 = 0.052;
pub const FRAME_WIDTH: f64 = 0.13;
pub const FRAME_TOP: f32 = 0.046;

pub fn build_table(scene: &mut Scene, t: &Table) {
    let (hl, hw) = (t.length / 2.0, t.width / 2.0);
    let outer = (
        hl + CUSHION_WIDTH + FRAME_WIDTH,
        hw + CUSHION_WIDTH + FRAME_WIDTH,
    );
    let cloth = StandardMaterial::new(Color::from_hex(0x1a6e4c)).with_roughness(0.95);
    let mut bed = Object3D::mesh(Mesh::new(
        BoxGeometry::new(2.0 * outer.0 as f32, 0.04, 2.0 * outer.1 as f32),
        cloth.clone().into(),
    ));
    bed.position = Vector3::new(0.0, -0.02, 0.0);
    bed.receive_shadow = true;
    scene.add(bed);

    // Cushions: each rail's three pieces of nose, backed to a common depth.
    let cushion = StandardMaterial::new(Color::from_hex(0x176343)).with_roughness(0.9);
    for rail in t.cushions.chunks(3) {
        let (f0, j0, j1, f1) = (rail[0].a, rail[1].a, rail[1].b, rail[2].b);
        let along = (j1 - j0).norm();
        let mut out = v3(along.y, -along.x, 0.0);
        if out.dot(j0) < 0.0 {
            out = -out;
        }
        let back = |p: V3| p + out * (CUSHION_WIDTH - (p - j0).dot(out)).max(0.0);
        let poly = [f0, j0, j1, f1, back(f1), back(f0)];
        let mut m = Object3D::mesh(Mesh::new(
            prism(&poly, 0.0, CUSHION_TOP),
            cushion.clone().into(),
        ));
        m.receive_shadow = true;
        scene.add(m);
    }

    // The wooden frame round the cushions.
    let wood = StandardMaterial::new(Color::from_hex(0x5a2f17))
        .with_roughness(0.45)
        .with_metalness(0.0);
    let inner = (hl + CUSHION_WIDTH, hw + CUSHION_WIDTH);
    for sy in [-1.0, 1.0] {
        let y0 = sy * inner.1;
        let y1 = sy * outer.1;
        let poly = [
            v3(-outer.0, y0, 0.0),
            v3(outer.0, y0, 0.0),
            v3(outer.0, y1, 0.0),
            v3(-outer.0, y1, 0.0),
        ];
        scene.add(Object3D::mesh(Mesh::new(
            prism(&poly, 0.0, FRAME_TOP),
            wood.clone().into(),
        )));
    }
    for sx in [-1.0, 1.0] {
        let x0 = sx * inner.0;
        let x1 = sx * outer.0;
        let poly = [
            v3(x0, -inner.1, 0.0),
            v3(x1, -inner.1, 0.0),
            v3(x1, inner.1, 0.0),
            v3(x0, inner.1, 0.0),
        ];
        scene.add(Object3D::mesh(Mesh::new(
            prism(&poly, 0.0, FRAME_TOP),
            wood.clone().into(),
        )));
    }

    // Diamonds on the frame: every eighth of the length, quarter of the width.
    let pearl = StandardMaterial::new(Color::from_hex(0xe8e2cf)).with_roughness(0.3);
    let mid = (inner.0 + outer.0) / 2.0 - 0.02;
    let mid_y = (inner.1 + outer.1) / 2.0 - 0.02;
    let diamond = |scene: &mut Scene, p: V3| {
        let mut d = Object3D::mesh(Mesh::new(
            CylinderGeometry::new(
                0.007,
                0.007,
                0.002,
                16,
                1,
                false,
                0.0,
                std::f32::consts::TAU,
            ),
            pearl.clone().into(),
        ));
        d.position = Vector3::new(p.x as f32, FRAME_TOP + 0.001, -p.y as f32);
        scene.add(d);
    };
    for k in 1..8 {
        if k == 4 {
            continue;
        }
        let x = -hl + t.length * k as f64 / 8.0;
        diamond(scene, v3(x, mid_y, 0.0));
        diamond(scene, v3(x, -mid_y, 0.0));
    }
    for k in 1..4 {
        let y = -hw + t.width * k as f64 / 4.0;
        diamond(scene, v3(mid, y, 0.0));
        diamond(scene, v3(-mid, y, 0.0));
    }

    // Pocket openings: black wells cut through cushion and frame.
    let hole = StandardMaterial::new(Color::from_hex(0x050505)).with_roughness(1.0);
    for k in &t.pockets {
        let (c, r) = (k.centre, k.radius as f32);
        let mut m = Object3D::mesh(Mesh::new(
            CylinderGeometry::new(
                r,
                r,
                FRAME_TOP + 0.003,
                40,
                1,
                false,
                0.0,
                std::f32::consts::TAU,
            ),
            hole.clone().into(),
        ));
        m.position = Vector3::new(c.x as f32, (FRAME_TOP + 0.003) / 2.0, -c.y as f32);
        scene.add(m);
    }

    // Head string and foot spot, faintly.
    let chalk = BasicMaterial {
        transparent: true,
        opacity: 0.25,
        ..BasicMaterial::new(Color::from_hex(0xffffff))
    };
    let mut line = Object3D::mesh(Mesh::new(
        BoxGeometry::new(0.002, 0.0004, t.width as f32),
        chalk.clone().into(),
    ));
    line.position = Vector3::new((-t.length / 4.0) as f32, 0.0002, 0.0);
    scene.add(line);
    let mut spot = Object3D::mesh(Mesh::new(
        CylinderGeometry::new(
            0.006,
            0.006,
            0.0004,
            16,
            1,
            false,
            0.0,
            std::f32::consts::TAU,
        ),
        chalk.into(),
    ));
    spot.position = Vector3::new((t.length / 4.0) as f32, 0.0002, 0.0);
    scene.add(spot);
}

// ---------------------------------------------------------------------------
// Eight-ball

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Group {
    Solids,
    Stripes,
}

impl Group {
    pub fn has(self, n: usize) -> bool {
        match self {
            Group::Solids => (1..=7).contains(&n),
            Group::Stripes => (9..=15).contains(&n),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Group::Solids => "solids",
            Group::Stripes => "stripes",
        }
    }
    pub fn other(self) -> Self {
        match self {
            Group::Solids => Group::Stripes,
            Group::Stripes => Group::Solids,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    /// Ball in hand: the cue ball follows the mouse (behind the head string
    /// for the break).
    Placing {
        kitchen: bool,
    },
    Aiming,
    /// Since when, in the caller's seconds.
    Charging {
        since: f64,
    },
    Rolling,
    Over,
}

pub struct Game {
    pub table: Table,
    pub phase: Phase,
    pub player: usize,
    /// Player 0's group, once the table is no longer open.
    pub groups: Option<Group>,
    pub breaking: bool,
    pub aim: V3,
    pub side: f64,
    pub height: f64,
    pub message: String,
    /// The cue ball's speed and spin as the last shot left the tip.
    pub last: Option<(f64, f64, f64)>,
    pub seed: u64,
}

impl Game {
    pub fn new(seed: u64) -> Self {
        let mut g = Self {
            table: Table::new(Params::default()),
            phase: Phase::Placing { kitchen: true },
            player: 0,
            groups: None,
            breaking: true,
            aim: v3(1.0, 0.0, 0.0),
            side: 0.0,
            height: 0.0,
            message: "Player 1 to break: put the cue ball behind the line".into(),
            last: None,
            seed,
        };
        g.rack();
        g
    }

    pub fn random(&mut self) -> f64 {
        self.seed = self
            .seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn rack(&mut self) {
        let l = self.table.length;
        // Apex on the foot spot; the 8 in the middle, a solid and a stripe in
        // the back corners.
        let order = [1, 9, 2, 10, 8, 3, 11, 4, 12, 5, 13, 6, 14, 15, 7];
        let mut balls = vec![Ball::at(v3(-l / 4.0, 0.0, 0.0)); 16];
        let gap = 2.0 * R + 2e-5;
        let mut i = 0;
        for row in 0..5 {
            for k in 0..=row {
                let jitter = v3(self.random() - 0.5, self.random() - 0.5, 0.0) * 4e-5;
                let p = v3(
                    l / 4.0 + row as f64 * gap * 3f64.sqrt() / 2.0,
                    (k as f64 - row as f64 / 2.0) * gap,
                    0.0,
                );
                balls[order[i]] = Ball::at(p + jitter);
                i += 1;
            }
        }
        self.table.balls = balls;
    }

    pub fn group_of(&self, player: usize) -> Option<Group> {
        self.groups.map(|g| if player == 0 { g } else { g.other() })
    }

    pub fn left(&self, g: Group) -> usize {
        (1..16)
            .filter(|&n| g.has(n) && self.table.balls[n].on_table)
            .count()
    }

    pub fn cue(&self) -> V3 {
        self.table.balls[0].pos
    }

    pub fn shoot(&mut self, power: f64) {
        // Stick speed: 0.3 m/s to 7 m/s (a hard break), finer at the soft end.
        let speed = 0.3 + 6.7 * power * power;
        let stroke = Stroke {
            aim: self.aim,
            speed,
            side: self.side,
            height: self.height,
        };
        self.table.events.clear();
        self.table.shoot(0, &stroke);
        let b = &self.table.balls[0];
        self.last = Some((
            b.vel.len(),
            b.spin.z,
            b.spin.dot(v3(0.0, 0.0, 1.0).cross(self.aim)),
        ));
        self.phase = Phase::Rolling;
        self.message.clear();
    }

    /// Rules, once everything has stopped.
    pub fn settle(&mut self) {
        let events = std::mem::take(&mut self.table.events);
        let first = events.iter().find_map(|e| match *e {
            Event::Balls(0, n) | Event::Balls(n, 0) => Some(n),
            _ => None,
        });
        let potted: Vec<usize> = events
            .iter()
            .filter_map(|e| match *e {
                Event::Pocket(n, _) => Some(n),
                _ => None,
            })
            .collect();
        let me = self.player + 1;
        let mine = self.group_of(self.player);
        // Down before this shot: none left now and none of them potted on it.
        let cleared = mine.is_some_and(|g| self.left(g) == 0 && !potted.iter().any(|&n| g.has(n)));
        let scratch = potted.contains(&0);
        let mut foul = None;
        if scratch {
            foul = Some("scratch".to_string());
        } else if let Some(n) = first {
            match mine {
                Some(_) if cleared && n != 8 => foul = Some(format!("the {n} before the 8")),
                Some(g) if !cleared && !g.has(n) => {
                    foul = Some(format!("hit the {n} first, not one of the {}", g.name()))
                }
                None if n == 8 && !self.breaking => {
                    foul = Some("hit the 8 first on an open table".into())
                }
                _ => {}
            }
        } else {
            foul = Some("no ball hit".into());
        }

        if potted.contains(&8) {
            if self.breaking {
                self.spot_eight();
                self.message = "8 on the break: spotted again. ".into();
            } else {
                let win = cleared && foul.is_none();
                let winner = if win { self.player } else { 1 - self.player };
                self.message = if win {
                    format!("Player {me} sinks the 8 and wins! Press N for a new game")
                } else {
                    format!(
                        "Player {me} loses on the 8{}. Player {} wins! Press N for a new game",
                        foul.map(|f| format!(" ({f})")).unwrap_or_default(),
                        winner + 1
                    )
                };
                self.phase = Phase::Over;
                return;
            }
        } else {
            self.message.clear();
        }

        let objects: Vec<usize> = potted
            .iter()
            .copied()
            .filter(|&n| n != 0 && n != 8)
            .collect();
        if self.groups.is_none()
            && !self.breaking
            && foul.is_none()
            && let Some(&n) = objects.first()
        {
            let g = if Group::Solids.has(n) {
                Group::Solids
            } else {
                Group::Stripes
            };
            self.groups = Some(if self.player == 0 { g } else { g.other() });
            self.message += &format!("Player {me} takes the {}. ", g.name());
        }
        let mine = self.group_of(self.player);
        let scored = match mine {
            Some(g) => objects.iter().any(|&n| g.has(n)),
            None => !objects.is_empty(),
        };
        self.breaking = false;
        if let Some(f) = foul {
            self.player = 1 - self.player;
            self.message += &format!("Foul: {f}. Player {} has ball in hand", self.player + 1);
            if scratch {
                self.table.balls[0] = Ball::at(v3(-self.table.length / 4.0, 0.0, 0.0));
            }
            self.phase = Phase::Placing { kitchen: false };
        } else if scored {
            self.message += &format!("Player {me} shoots again");
            self.phase = Phase::Aiming;
        } else {
            self.player = 1 - self.player;
            self.message += &format!("Player {}'s turn", self.player + 1);
            self.phase = Phase::Aiming;
        }
    }

    pub fn spot_eight(&mut self) {
        let mut p = v3(self.table.length / 4.0, 0.0, 0.0);
        while self.overlaps(8, p) {
            p.x += R * 0.5;
        }
        self.table.balls[8] = Ball::at(p);
    }

    pub fn overlaps(&self, n: usize, p: V3) -> bool {
        self.table
            .balls
            .iter()
            .enumerate()
            .any(|(i, b)| i != n && b.on_table && (b.pos - p).len() < 2.0 * R)
    }

    /// Where the cue ball may go for ball in hand, nearest the pointer.
    pub fn place(&mut self, p: V3, kitchen: bool) {
        let (hl, hw) = (self.table.length / 2.0 - R, self.table.width / 2.0 - R);
        let max_x = if kitchen {
            -self.table.length / 4.0
        } else {
            hl
        };
        let p = v3(p.x.clamp(-hl, max_x), p.y.clamp(-hw, hw), 0.0);
        let b = &mut self.table.balls[0];
        *b = Ball::at(p);
    }

    /// The aiming line: where the cue ball first touches a ball (the ghost
    /// ball) or reaches a cushion, ignoring throw, squirt and the cloth.
    pub fn guide(&self) -> (V3, Option<(usize, V3)>) {
        let c = self.cue();
        let d = self.aim;
        let mut best = f64::MAX;
        let mut hit = None;
        for (n, b) in self.table.balls.iter().enumerate().skip(1) {
            if !b.on_table {
                continue;
            }
            let m = b.pos - c;
            let along = m.dot(d);
            let off2 = m.dot(m) - along * along;
            let r2 = 4.0 * R * R;
            if along <= 0.0 || off2 > r2 {
                continue;
            }
            let t = along - (r2 - off2).sqrt();
            if t < best {
                best = t;
                hit = Some(n);
            }
        }
        let (hl, hw) = (self.table.length / 2.0 - R, self.table.width / 2.0 - R);
        let wall = |p: f64, v: f64, lim: f64| {
            if v.abs() < 1e-12 {
                f64::MAX
            } else {
                ((lim * v.signum()) - p) / v
            }
        };
        let t_wall = wall(c.x, d.x, hl).min(wall(c.y, d.y, hw));
        if t_wall < best {
            return (c + d * t_wall, None);
        }
        let ghost = c + d * best;
        (
            ghost,
            hit.map(|n| (n, (self.table.balls[n].pos - ghost).norm())),
        )
    }
}

// ---------------------------------------------------------------------------

/// A thin bar from `a` to `b` on the bed, for the aiming lines.
pub fn lay_bar(obj: &mut Object3D, a: V3, b: V3) {
    let d = b - a;
    let len = d.len().max(1e-4);
    let mid = (a + b) * 0.5;
    obj.position = Vector3::new(mid.x as f32, 0.0015, -mid.y as f32);
    obj.quaternion =
        Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), d.y.atan2(d.x) as f32);
    obj.scale = Vector3::new(len as f32, 1.0, 1.0);
    obj.visible = true;
}

pub struct Scenery {
    pub balls: Vec<ObjectId>,
    pub cue: ObjectId,
    pub ghost: ObjectId,
    pub lines: [ObjectId; 3],
}

pub fn build_scene(game: &Game) -> (Scene, Scenery) {
    let mut scene = Scene::new();
    scene.background = Color::from_hex(0x101214);
    build_table(&mut scene, &game.table);

    let sphere = SphereGeometry::new(R as f32, 48, 32);
    let balls = (0..16)
        .map(|n| {
            let tex = Arc::new(ball_texture(n));
            let mat = StandardMaterial::new(Color::new(1.0, 1.0, 1.0))
                .with_map(tex)
                .with_roughness(0.12)
                .with_metalness(0.0);
            let mut o = Object3D::mesh(Mesh::new(sphere.clone(), mat.into()));
            o.cast_shadow = true;
            scene.add(o)
        })
        .collect();

    // The cue: maple shaft tapering from a 13 mm tip to the butt.
    let mut cue = Object3D::mesh(Mesh::new(
        CylinderGeometry::new(
            0.0065,
            0.0145,
            1.47,
            32,
            1,
            false,
            0.0,
            std::f32::consts::TAU,
        ),
        StandardMaterial::new(Color::from_hex(0xd9b77e))
            .with_roughness(0.35)
            .into(),
    ));
    cue.cast_shadow = true;
    let cue = scene.add(cue);

    let ghost_mat = BasicMaterial {
        transparent: true,
        opacity: 0.3,
        ..BasicMaterial::new(Color::from_hex(0xffffff))
    };
    let ghost = scene.add(Object3D::mesh(Mesh::new(
        SphereGeometry::new(R as f32, 32, 16),
        ghost_mat.clone().into(),
    )));
    let bar = BoxGeometry::new(1.0, 0.0006, 0.0018);
    let line = |scene: &mut Scene, hex: u32| {
        let m = BasicMaterial {
            transparent: true,
            opacity: 0.55,
            ..BasicMaterial::new(Color::from_hex(hex))
        };
        scene.add(Object3D::mesh(Mesh::new(bar.clone(), m.into())))
    };
    let lines = [
        line(&mut scene, 0xffffff),
        line(&mut scene, 0xffd36b),
        line(&mut scene, 0x9fd8ff),
    ];

    scene.add_light(AmbientLight::new(Color::from_hex(0xffffff), 0.45));
    let mut lamp = DirectionalLight::new(Color::from_hex(0xfff4e0), 2.6)
        .with_direction(Vector3::new(0.12, -1.0, 0.18).normalize());
    lamp.cast_shadow = true;
    lamp.shadow.map_size = 4096;
    lamp.shadow.camera_size = 3.4;
    lamp.shadow.radius = 2.0;
    scene.add(Object3D::light(lamp));

    (
        scene,
        Scenery {
            balls,
            cue,
            ghost,
            lines,
        },
    )
}

pub fn sync_scene(scene: &mut Scene, s: &Scenery, game: &Game, power: Option<f64>) {
    for (n, &id) in s.balls.iter().enumerate() {
        let b = &game.table.balls[n];
        let o = scene.get_mut(id).unwrap();
        o.visible = b.on_table;
        o.position = world(b.pos);
        o.quaternion = world_rotation(b.orient);
    }
    let aiming = matches!(game.phase, Phase::Aiming | Phase::Charging { .. });
    for id in [s.cue, s.ghost].into_iter().chain(s.lines) {
        scene.get_mut(id).unwrap().visible = aiming;
    }
    if !aiming {
        return;
    }
    // The cue, raised 6° off level (the physics treats the stroke as level),
    // touching the cue ball where the tip offset says and drawn back with
    // the power.
    let aim = game.aim;
    let elev = 6f64.to_radians();
    let right = aim.cross(v3(0.0, 0.0, 1.0));
    let off = right * (game.side * R) + v3(0.0, 0.0, game.height * R);
    let depth = (R * R - off.dot(off)).max(0.0).sqrt();
    let contact = game.cue() + off - aim * depth;
    let back = (-aim * elev.cos() + v3(0.0, 0.0, elev.sin())).norm();
    let tip = contact + back * (0.004 + 0.25 * power.unwrap_or(0.0));
    let centre = tip + back * 0.735;
    let cue = scene.get_mut(s.cue).unwrap();
    cue.position = world(centre);
    let dir = world(back) - world(V3::default());
    cue.quaternion = Quaternion::from_unit_vectors(Vector3::new(0.0, 1.0, 0.0), dir.normalize());

    let (ghost, hit) = game.guide();
    let g = scene.get_mut(s.ghost).unwrap();
    g.position = world(ghost);
    g.visible = hit.is_some();
    lay_bar(scene.get_mut(s.lines[0]).unwrap(), game.cue(), ghost);
    if let Some((n, dir)) = hit {
        // Object ball along the line of centres; a stun cue ball off along
        // the tangent line (TP 3.1's 90° rule).
        let ob = game.table.balls[n].pos;
        lay_bar(scene.get_mut(s.lines[1]).unwrap(), ob, ob + dir * 0.3);
        let tangent = aim - dir * aim.dot(dir);
        let t = scene.get_mut(s.lines[2]).unwrap();
        if tangent.len() > 1e-3 {
            lay_bar(t, ghost, ghost + tangent.norm() * 0.2 * tangent.len());
        } else {
            t.visible = false;
        }
    } else {
        scene.get_mut(s.lines[1]).unwrap().visible = false;
        scene.get_mut(s.lines[2]).unwrap().visible = false;
    }
}

/// x, y, width, height, in the overlay's pixels.
pub type Rect = (f32, f32, f32, f32);

/// Where the HUD's controls are, in the overlay's pixels: the cue ball for
/// the tip offset, the power bar to pull, and the two buttons. The HUD draws
/// them here and the pointer is tested against them here.
pub struct Layout {
    /// Centre and radius.
    pub dial: (f32, f32, f32),
    pub bar: Rect,
    pub buttons: [(Key, &'static str, Rect); 2],
}

impl Layout {
    pub fn new((w, h): (u32, u32), ui: f32) -> Self {
        let (w, h) = (w as f32, h as f32);
        let r = 38.0 * ui;
        let dial = (16.0 * ui + r, h - 70.0 * ui - r, r);
        let (bw, margin) = (34.0 * ui, 16.0 * ui);
        let bar_h = (h * 0.4).max(140.0 * ui);
        let bar = (w - margin - bw, h * 0.22, bw, bar_h);
        let (kw, kh) = (104.0 * ui, 32.0 * ui);
        let below = bar.1 + bar_h + 16.0 * ui;
        let button = |i: f32| (w - margin - kw, below + i * (kh + 8.0 * ui), kw, kh);
        Self {
            dial,
            bar,
            buttons: [
                (Key::View, "view", button(0.0)),
                (Key::NewGame, "new game", button(1.0)),
            ],
        }
    }

    pub fn on_dial(&self, (x, y): (f64, f64)) -> bool {
        let (cx, cy, r) = self.dial;
        let (dx, dy) = (x as f32 - cx, y as f32 - cy);
        dx * dx + dy * dy <= r * r
    }

    /// The bar, with some room round it for a finger.
    pub fn on_bar(&self, p: (f64, f64)) -> bool {
        let (x, y, w, h) = self.bar;
        inside(p, (x - w * 0.5, y - w * 0.5, w * 2.0, h + w))
    }

    pub fn button_at(&self, p: (f64, f64)) -> Option<Key> {
        self.buttons
            .iter()
            .find(|(_, _, r)| inside(p, *r))
            .map(|(k, _, _)| *k)
    }

    /// Over any control, where the pointer is not aiming.
    pub fn over(&self, p: (f64, f64)) -> bool {
        self.on_dial(p) || self.on_bar(p) || self.button_at(p).is_some()
    }
}

fn inside((x, y): (f64, f64), (rx, ry, rw, rh): Rect) -> bool {
    let (x, y) = (x as f32, y as f32);
    x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
}

pub fn hud(o: &mut Overlay, game: &Game, power: Option<f64>, ui: f32, touch: bool) {
    o.clear();
    let size = o.size();
    let layout = Layout::new(size, ui);
    let h = size.1 as f32;
    let line = 22.0 * ui;
    let outline = |o: &mut Overlay| {
        o.stroke(Color::new(0.0, 0.0, 0.0));
        o.stroke_weight(3.0 * ui);
    };
    o.text_size(17.0 * ui);
    outline(o);
    let (x, mut y) = (16.0 * ui, 12.0 * ui);
    for p in 0..2 {
        let status = match game.group_of(p) {
            Some(g) => format!("{}, {} left", g.name(), game.left(g)),
            None => "open table".into(),
        };
        let turn = game.player == p && game.phase != Phase::Over;
        o.fill(if turn {
            Color::from_hex(0xffd36b)
        } else {
            Color::from_hex(0xc8c8c8)
        });
        let mark = if turn { "▶ " } else { "   " };
        o.text(x, y, &format!("{mark}Player {}: {status}", p + 1));
        y += line;
    }
    y += 4.0 * ui;
    if !game.message.is_empty() {
        o.fill(Color::from_hex(0xffffff));
        o.text(x, y, &game.message);
        y += line;
    }
    if let Some((v, side, top)) = game.last {
        // Rounded first, so a small negative spin reads 0 rather than -0.
        let (side, top) = (side.round() + 0.0, top.round() + 0.0);
        o.fill(Color::from_hex(0xa8a8a8));
        o.text(
            x,
            y,
            &format!("last shot: cue ball {v:.2} m/s, {top:+.0} rad/s top, {side:+.0} rad/s side"),
        );
    }

    // Tip position on the cue ball, with the miscue limit.
    let (cx, cy, r) = layout.dial;
    o.no_stroke();
    o.fill(Color::from_hex(0xeeeeee));
    o.circle(cx, cy, r);
    o.no_fill();
    o.stroke(Color::from_hex(0xbbbbbb));
    o.stroke_weight(1.0 * ui);
    o.circle(cx, cy, r * MISCUE as f32);
    o.no_stroke();
    o.fill(Color::from_hex(0x1c46b4));
    let (tx, ty) = (cx + r * game.side as f32, cy - r * game.height as f32);
    o.circle(tx, ty, 4.5 * ui);
    o.fill(Color::from_hex(0xffffff));
    outline(o);
    o.text(
        cx + r + 12.0 * ui,
        cy - 9.0 * ui,
        &english(game.side, game.height),
    );

    // The power bar: pulled down like the cue, filling as it goes.
    let aiming = matches!(game.phase, Phase::Aiming | Phase::Charging { .. });
    let (bx, by, bw, bh) = layout.bar;
    o.no_stroke();
    o.fill_alpha(Color::from_hex(0x000000), if aiming { 0.45 } else { 0.2 });
    o.rounded_rect(bx, by, bw, bh, bw * 0.5);
    if let Some(p) = power {
        o.fill(Color::new(1.0, 0.6 * (1.0 - p as f32) + 0.1, 0.1));
        let fill = (bh * p as f32).max(bw);
        o.rounded_rect(bx, by, bw, fill, bw * 0.5);
    }
    o.fill_alpha(Color::from_hex(0xffffff), if aiming { 0.9 } else { 0.35 });
    o.text_size(13.0 * ui);
    o.text_centered(bx + bw * 0.5, by - 22.0 * ui, "pull");
    o.text_centered(bx + bw * 0.5, by + bh + 2.0 * ui, "▼");

    // Buttons, for a screen without keys.
    for (_, label, (kx, ky, kw, kh)) in layout.buttons {
        o.no_stroke();
        o.fill_alpha(Color::from_hex(0x000000), 0.45);
        o.rounded_rect(kx, ky, kw, kh, 8.0 * ui);
        o.fill(Color::from_hex(0xdddddd));
        o.text_centered(kx + kw * 0.5, ky + kh * 0.5 - 9.0 * ui, label);
    }

    o.text_size(15.0 * ui);
    o.fill(Color::from_hex(0x9a9a9a));
    outline(o);
    let hint = if touch {
        "drag: aim · pull the bar: shoot · the ball below: tip · two fingers: orbit and zoom"
    } else {
        "mouse: aim · hold the left button or pull the bar: shoot · arrows or the ball below: tip · right-drag: orbit · scroll: zoom"
    };
    o.text(x, h - 28.0 * ui, hint);
}

pub fn english(side: f64, height: f64) -> String {
    let mut parts = Vec::new();
    if height > 0.01 {
        parts.push(format!("follow {:.0}%", height * 100.0));
    } else if height < -0.01 {
        parts.push(format!("draw {:.0}%", -height * 100.0));
    }
    if side > 0.01 {
        parts.push(format!("right english {:.0}%", side * 100.0));
    } else if side < -0.01 {
        parts.push(format!("left english {:.0}%", -side * 100.0));
    }
    if parts.is_empty() {
        "centre ball".into()
    } else {
        format!("{} of the radius", parts.join(", "))
    }
}

/// Ping-pong from 0 to full in a second and back, while the button is held.
pub fn power_at(since: f64, now: f64) -> f64 {
    let t = (now - since).max(0.0) % 2.0;
    if t < 1.0 {
        t
    } else {
        2.0 - t
    }
}

/// The view over the whole table. On a screen taller than it is wide, it
/// looks down the table's length from the head end instead, so the table
/// fills the screen's height.
pub fn overview(camera: &mut PerspectiveCamera) {
    if camera.aspect < 0.9 {
        let target = Vector3::new(0.25, 0.0, 0.0);
        let dir = Vector3::new(-0.62, 0.78, 0.0).normalize();
        // Far enough that the frame's 1.9 m width fits across.
        let half = (camera.fov * 0.5).tan() * camera.aspect;
        camera.position = target + dir * (1.0 / half).max(2.6);
        camera.target = target;
    } else {
        camera.position = Vector3::new(0.0, 2.3, 1.75);
        camera.target = Vector3::new(0.0, 0.0, 0.05);
    }
    camera.look_at(camera.target);
}

pub fn behind(camera: &mut PerspectiveCamera, game: &Game) {
    let c = game.cue();
    let eye = c - game.aim * 0.85;
    camera.position = world(eye) + Vector3::new(0.0, 0.32, 0.0);
    camera.target = world(c + game.aim * 0.7);
    camera.look_at(camera.target);
}

// ---------------------------------------------------------------------------
// The app: what a window or a canvas drives.

/// The keys the game answers to, whatever the platform calls them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    /// `0`: centre ball.
    Centre,
    /// `V`: behind the cue ball, or over the table.
    View,
    /// `N`: a new game.
    NewGame,
    /// `Escape`: put the cue down without shooting.
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Left,
    Right,
}

/// A pointer: a mouse (one, id 0 is fine) or a finger, by the platform's id.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pointer {
    pub id: i32,
    pub touch: bool,
}

impl Pointer {
    pub const MOUSE: Pointer = Pointer {
        id: 0,
        touch: false,
    };
}

/// What the pointer that went down first is doing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    /// Setting the tip on the cue ball in the corner.
    Dial,
    /// Pulling the power bar, from this height.
    Bar { from: f64 },
    /// On the table: aiming, or carrying the cue ball in hand.
    Table,
}

pub struct App {
    pub game: Game,
    pub scene: Scene,
    scenery: Scenery,
    pub camera: PerspectiveCamera,
    controls: OrbitControls,
    /// The HUD, in device pixels, the size of the surface.
    pub overlay: Overlay,
    /// Device pixels per logical pixel.
    scale: f64,
    follow: bool,
    /// Where the table is pointed at (aim, ball in hand), in device pixels:
    /// the pointer, except over the HUD's controls.
    cursor: (f64, f64),
    /// Where a pointer that is not down was last seen: a hovering mouse, or
    /// a finger about to touch.
    hover: (f64, f64),
    /// The pointers down, and where.
    down: Vec<(i32, (f64, f64))>,
    drag: Option<(i32, Drag)>,
    /// Two fingers: their midpoint and spread when last seen.
    pinch: Option<((f64, f64), f64)>,
    /// The right mouse button orbiting, and where it was.
    orbiting: Option<(f64, f64)>,
    /// The power the bar is pulled to, while it is.
    pulled: Option<f64>,
    /// A finger has been seen: the HUD says how to play by touch.
    touch: bool,
    /// The last frame's time, in the caller's seconds.
    clock: Option<f64>,
    /// Simulation time not yet stepped.
    owed: f64,
}

impl App {
    /// A game on a surface `size` device pixels across.
    pub fn new(seed: u64, size: (u32, u32), scale: f64) -> Self {
        let game = Game::new(seed);
        let (scene, scenery) = build_scene(&game);
        let (w, h) = (size.0.max(1), size.1.max(1));
        let mut camera = PerspectiveCamera::new(42.0, w as f32 / h as f32, 0.02, 30.0);
        overview(&mut camera);
        let mut controls = OrbitControls::new(&camera);
        controls.max_polar_angle = 1.45;
        controls.min_distance = 0.3;
        controls.max_distance = 8.0;
        Self {
            game,
            scene,
            scenery,
            camera,
            controls,
            overlay: Overlay::new(w, h),
            scale,
            follow: false,
            cursor: (0.0, 0.0),
            hover: (0.0, 0.0),
            down: Vec::new(),
            drag: None,
            pinch: None,
            orbiting: None,
            pulled: None,
            touch: false,
            clock: None,
            owed: 0.0,
        }
    }

    /// A screen played by touch: the HUD says how from the start, rather
    /// than once a finger is seen. (The browser asks; a window can't.)
    #[allow(dead_code)]
    pub fn set_touch(&mut self, touch: bool) {
        self.touch = touch;
    }

    pub fn resize(&mut self, size: (u32, u32), scale: f64) {
        let (w, h) = (size.0.max(1), size.1.max(1));
        let portrait = |a: f32| a < 0.9;
        let turned = portrait(self.camera.aspect) != portrait(w as f32 / h as f32);
        self.overlay.resize(w, h);
        self.camera.set_aspect(w as f32 / h as f32);
        self.scale = scale;
        // A phone turned over: the other overview.
        if turned && !self.follow {
            overview(&mut self.camera);
            self.controls.reseed_from_camera(&self.camera);
        }
    }

    fn size(&self) -> (u32, u32) {
        self.overlay.size()
    }

    fn layout(&self) -> Layout {
        Layout::new(self.size(), self.scale as f32)
    }

    pub fn key(&mut self, key: Key) {
        let game = &mut self.game;
        let step = 0.05;
        match key {
            Key::Up => game.height += step,
            Key::Down => game.height -= step,
            Key::Right => game.side += step,
            Key::Left => game.side -= step,
            Key::Centre => (game.side, game.height) = (0.0, 0.0),
            Key::View => {
                self.follow = !self.follow;
                if !self.follow {
                    overview(&mut self.camera);
                    self.controls.reseed_from_camera(&self.camera);
                }
            }
            Key::NewGame => {
                let seed = game.seed;
                *game = Game::new(seed);
                self.pulled = None;
                self.drag = None;
            }
            Key::Cancel => self.put_cue_down(),
        }
        self.clamp_tip();
    }

    fn put_cue_down(&mut self) {
        if let Phase::Charging { .. } = self.game.phase {
            self.game.phase = Phase::Aiming;
        }
        self.pulled = None;
    }

    /// Keep the tip inside the miscue limit (TP A.30), in twentieths.
    fn clamp_tip(&mut self) {
        let game = &mut self.game;
        let off = (game.side * game.side + game.height * game.height).sqrt();
        if off > MISCUE {
            game.side *= MISCUE / off;
            game.height *= MISCUE / off;
        }
        game.side = (game.side * 20.0).round() / 20.0;
        game.height = (game.height * 20.0).round() / 20.0;
    }

    fn set_tip(&mut self, (x, y): (f64, f64)) {
        let (cx, cy, r) = self.layout().dial;
        self.game.side = (x as f32 - cx) as f64 / r as f64;
        self.game.height = (cy - y as f32) as f64 / r as f64;
        self.clamp_tip();
    }

    /// Where the cursor meets the plane of the balls' centres.
    fn pointer_on_table(&self) -> Option<V3> {
        let (w, h) = self.size();
        let ndc = Vector2::new(
            (2.0 * self.cursor.0 / w as f64 - 1.0) as f32,
            (1.0 - 2.0 * self.cursor.1 / h as f64) as f32,
        );
        let mut ray = Raycaster::new(
            Vector3::ZERO,
            Vector3::new(0.0, 0.0, -1.0),
            0.0,
            f32::INFINITY,
        );
        ray.set_from_camera(ndc, &self.camera);
        let (o, d) = (ray.ray.origin, ray.ray.direction);
        if d.y.abs() < 1e-6 {
            return None;
        }
        let t = (R as f32 - o.y) / d.y;
        (t > 0.0).then(|| table_point(o + d * t))
    }

    fn aim_at_pointer(&mut self) {
        if self.follow {
            return;
        }
        if let Some(p) = self.pointer_on_table() {
            let d = (p - self.game.cue()).flat();
            // Too close to the cue ball to aim by: keep the last aim.
            if d.len() > 2.0 * R {
                self.game.aim = d.norm();
            }
        }
    }

    /// Whether the cursor follows this pointer at `at`: a hovering mouse or
    /// the finger on the table, and not over the HUD's controls.
    fn steers(&self, p: Pointer, at: (f64, f64)) -> bool {
        if self.pinch.is_some() || self.orbiting.is_some() {
            return false;
        }
        match self.drag {
            Some((id, Drag::Table)) => id == p.id,
            Some(_) => false,
            None => !p.touch && !self.layout().over(at),
        }
    }

    fn orbit(&mut self, dx: f32, dy: f32, wheel: f32) {
        if self.follow {
            return;
        }
        let (w, h) = self.size();
        self.controls.update(
            PointerEvent {
                dx,
                dy,
                wheel,
                rotating: dx != 0.0 || dy != 0.0,
                ..Default::default()
            },
            &mut self.camera,
            (w as f32, h as f32),
        );
    }

    /// The two fingers' midpoint and spread.
    fn two_fingers(&self) -> Option<((f64, f64), f64)> {
        let [(_, a), (_, b), ..] = self.down[..] else {
            return None;
        };
        let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        Some((mid, (a.0 - b.0).hypot(a.1 - b.1)))
    }

    /// A pointer moved to `(x, y)`, device pixels from the top left.
    pub fn pointer_move(&mut self, p: Pointer, x: f64, y: f64) {
        if p.touch {
            self.touch = true;
        }
        let before = self
            .down
            .iter()
            .find(|(id, _)| *id == p.id)
            .map(|(_, at)| *at);
        match self.down.iter_mut().find(|(id, _)| *id == p.id) {
            Some(entry) => entry.1 = (x, y),
            None => self.hover = (x, y),
        }
        // Two fingers: the midpoint orbits, the spread zooms.
        if let (Some((mid0, spread0)), Some((mid, spread))) = (self.pinch, self.two_fingers()) {
            self.pinch = Some((mid, spread));
            self.orbit(
                (mid.0 - mid0.0) as f32,
                (mid.1 - mid0.1) as f32,
                (spread - spread0) as f32 * 1.5,
            );
            return;
        }
        if let Some((lx, ly)) = self.orbiting {
            self.orbiting = Some((x, y));
            self.orbit((x - lx) as f32, (y - ly) as f32, 0.0);
            return;
        }
        match self.drag {
            Some((id, Drag::Dial)) if id == p.id => self.set_tip((x, y)),
            Some((id, Drag::Bar { from })) if id == p.id => {
                let bar_h = self.layout().bar.3 as f64;
                self.pulled = Some(((y - from) / bar_h).clamp(0.0, 1.0));
            }
            _ => {}
        }
        if self.steers(p, (x, y)) {
            // From behind the ball, sideways motion turns the aim: the view
            // follows the aim, so the pointer can't.
            if self.follow && self.game.phase == Phase::Aiming {
                let dx = x - before.unwrap_or(self.cursor).0;
                if !p.touch || before.is_some() {
                    self.game.aim = self.game.aim.rotate(-dx * 0.0015 / self.scale);
                }
            }
            self.cursor = (x, y);
        }
    }

    pub fn pointer_down(&mut self, p: Pointer, button: Button, now: f64) {
        if p.touch {
            self.touch = true;
        }
        if button == Button::Right {
            self.orbiting = Some(self.hover);
            return;
        }
        let at = match self.down.iter().find(|(id, _)| *id == p.id) {
            Some((_, at)) => *at,
            None => self.hover,
        };
        self.down.retain(|(id, _)| *id != p.id);
        self.down.push((p.id, at));
        // A second finger: whatever the first was doing stops, and the two
        // orbit and zoom.
        if self.down.len() >= 2 {
            if let Some((_, Drag::Bar { .. })) = self.drag {
                self.put_cue_down();
            }
            self.drag = None;
            self.pinch = self.two_fingers();
            return;
        }
        let layout = self.layout();
        if layout.on_dial(at) {
            self.drag = Some((p.id, Drag::Dial));
            self.set_tip(at);
        } else if let Some(key) = layout.button_at(at) {
            self.key(key);
        } else if layout.on_bar(at) {
            if self.game.phase == Phase::Aiming {
                self.game.phase = Phase::Charging { since: now };
                self.pulled = Some(0.0);
                self.drag = Some((p.id, Drag::Bar { from: at.1 }));
            }
        } else {
            self.drag = Some((p.id, Drag::Table));
            self.cursor = at;
            // A mouse button held on the table charges the shot; a finger
            // only aims, and the bar shoots.
            if !p.touch && self.game.phase == Phase::Aiming {
                self.aim_at_pointer();
                self.game.phase = Phase::Charging { since: now };
            }
        }
    }

    pub fn pointer_up(&mut self, p: Pointer, button: Button, now: f64) {
        if button == Button::Right {
            self.orbiting = None;
            return;
        }
        self.down.retain(|(id, _)| *id != p.id);
        if self.pinch.is_some() {
            if self.down.len() < 2 {
                self.pinch = None;
            }
            return;
        }
        let Some((id, drag)) = self.drag else {
            return;
        };
        if id != p.id {
            return;
        }
        self.drag = None;
        let game = &mut self.game;
        match (drag, game.phase) {
            (Drag::Bar { .. }, Phase::Charging { .. }) => match self.pulled.take() {
                Some(power) if power > 0.02 => game.shoot(power),
                _ => game.phase = Phase::Aiming,
            },
            (Drag::Table, Phase::Charging { since }) => game.shoot(power_at(since, now)),
            (Drag::Table, Phase::Placing { .. }) => {
                if game.overlaps(0, game.cue()) {
                    game.message = "Not on top of another ball".into();
                } else {
                    game.message.clear();
                    game.phase = Phase::Aiming;
                }
            }
            _ => {}
        }
    }

    /// The pointer went away without being let go (a call came in, the
    /// browser took the gesture): nothing it was doing happens.
    pub fn pointer_cancel(&mut self, p: Pointer) {
        self.down.retain(|(id, _)| *id != p.id);
        if self.down.len() < 2 {
            self.pinch = None;
        }
        if self.drag.is_some_and(|(id, _)| id == p.id) {
            self.drag = None;
            self.put_cue_down();
        }
    }

    /// Scrolled by `pixels`, positive to zoom in.
    pub fn wheel(&mut self, pixels: f32) {
        self.orbit(0.0, 0.0, pixels);
    }

    /// Advance to `now` (seconds, any origin) and get the scene and the HUD
    /// ready to draw.
    pub fn frame(&mut self, now: f64) {
        let dt = self.clock.map_or(0.0, |c| (now - c).clamp(0.0, 0.05));
        self.clock = Some(now);
        match self.game.phase {
            Phase::Placing { kitchen } => {
                // A finger carries the ball only while it is down on it.
                let carried = !self.touch || matches!(self.drag, Some((_, Drag::Table)));
                if carried
                    && self.orbiting.is_none()
                    && let Some(p) = self.pointer_on_table()
                {
                    self.game.place(p, kitchen);
                }
            }
            Phase::Aiming => self.aim_at_pointer(),
            Phase::Rolling => {
                self.owed += dt;
                while self.owed >= DT {
                    self.owed -= DT;
                    self.game.table.step();
                    if !self.game.table.moving() {
                        self.owed = 0.0;
                        self.game.settle();
                        break;
                    }
                }
            }
            _ => {}
        }
        if self.follow {
            if matches!(self.game.phase, Phase::Aiming | Phase::Charging { .. }) {
                behind(&mut self.camera, &self.game);
            } else if matches!(self.game.phase, Phase::Placing { .. }) {
                overview(&mut self.camera);
            }
        }
        let power = match self.game.phase {
            Phase::Charging { since } => Some(self.pulled.unwrap_or(power_at(since, now))),
            _ => None,
        };
        sync_scene(&mut self.scene, &self.scenery, &self.game, power);
        hud(
            &mut self.overlay,
            &self.game,
            power,
            self.scale as f32,
            self.touch,
        );
    }
}

#[cfg(test)]
mod rules {
    use super::*;

    /// A shot as `settle` sees it: these events, these balls gone.
    fn shot(game: &mut Game, first: Option<usize>, potted: &[usize]) {
        game.table.events = first.map(|n| Event::Balls(0, n)).into_iter().collect();
        for &n in potted {
            game.table.balls[n].on_table = false;
            game.table.events.push(Event::Pocket(n, 0));
        }
        game.settle();
    }

    fn after_break() -> Game {
        let mut g = Game::new(1);
        shot(&mut g, Some(1), &[]);
        g
    }

    #[test]
    fn dry_break_passes_the_table() {
        let g = after_break();
        assert_eq!((g.player, g.groups, g.breaking), (1, None, false));
        assert_eq!(g.phase, Phase::Aiming);
    }

    #[test]
    fn first_ball_potted_on_an_open_table_sets_the_groups() {
        let mut g = after_break();
        shot(&mut g, Some(11), &[11]);
        assert_eq!(g.group_of(1), Some(Group::Stripes));
        assert_eq!(g.group_of(0), Some(Group::Solids));
        assert_eq!(g.player, 1, "potted one, shoots again");
    }

    #[test]
    fn scratch_and_wrong_ball_first_are_fouls() {
        let mut g = after_break();
        shot(&mut g, Some(3), &[3, 0]);
        assert_eq!(g.groups, None, "no groups from a foul");
        assert_eq!((g.player, g.phase), (0, Phase::Placing { kitchen: false }));
        assert!(g.table.balls[0].on_table);

        let mut g = after_break();
        g.groups = Some(Group::Solids); // player 2 has stripes
        shot(&mut g, Some(2), &[]);
        assert_eq!((g.player, g.phase), (0, Phase::Placing { kitchen: false }));

        let mut g = after_break();
        shot(&mut g, None, &[]);
        assert!(g.message.contains("no ball hit"), "{}", g.message);
    }

    #[test]
    fn eight_wins_only_after_the_group() {
        let mut g = after_break();
        g.groups = Some(Group::Solids);
        shot(&mut g, Some(8), &[8]);
        assert_eq!(g.phase, Phase::Over);
        assert!(g.message.contains("Player 1 wins"), "{}", g.message);

        let mut g = after_break();
        g.groups = Some(Group::Solids); // player 2: stripes
        for b in &mut g.table.balls[9..16] {
            b.on_table = false;
        }
        shot(&mut g, Some(8), &[8]);
        assert!(
            g.message.contains("Player 2 sinks the 8 and wins"),
            "{}",
            g.message
        );

        // The last stripe and the 8 on one shot: the 8 came too early.
        let mut g = after_break();
        g.groups = Some(Group::Solids);
        for b in &mut g.table.balls[9..15] {
            b.on_table = false;
        }
        shot(&mut g, Some(15), &[15, 8]);
        assert!(g.message.contains("Player 1 wins"), "{}", g.message);
    }

    /// A click on the cue ball in the corner sets the tip there, kept
    /// inside the miscue limit, without picking up the cue.
    #[test]
    fn clicking_the_dial_sets_the_tip() {
        let mut app = App::new(1, (1280, 800), 1.0);
        let (cx, cy, r) = app.layout().dial;
        app.game.phase = Phase::Aiming;
        let mouse = Pointer::MOUSE;
        app.pointer_move(mouse, (cx + 0.2 * r) as f64, (cy + 0.3 * r) as f64);
        app.pointer_down(mouse, Button::Left, 0.0);
        assert_eq!((app.game.side, app.game.height), (0.2, -0.3));
        assert_eq!(app.game.phase, Phase::Aiming);
        // Dragged off the edge: held at the miscue limit.
        app.pointer_move(mouse, (cx + r) as f64, cy as f64);
        app.pointer_up(mouse, Button::Left, 0.0);
        assert_eq!((app.game.side, app.game.height), (MISCUE, 0.0));
    }

    fn finger(id: i32) -> Pointer {
        Pointer { id, touch: true }
    }

    fn touch(app: &mut App, f: Pointer, at: (f64, f64), now: f64) {
        app.pointer_move(f, at.0, at.1);
        app.pointer_down(f, Button::Left, now);
    }

    /// By touch: a finger on the table aims and does not shoot; pulling the
    /// bar down does, as hard as it was pulled.
    #[test]
    fn a_finger_aims_and_the_bar_shoots() {
        let mut app = App::new(1, (1170, 2532), 3.0);
        app.game.phase = Phase::Aiming;
        let f = finger(7);
        touch(&mut app, f, (585.0, 900.0), 0.0);
        app.frame(0.0);
        app.pointer_up(f, Button::Left, 0.5);
        assert_eq!(
            app.game.phase,
            Phase::Aiming,
            "a tap on the table only aims"
        );

        let (bx, by, bw, bh) = app.layout().bar;
        let top = ((bx + bw * 0.5) as f64, (by + 4.0) as f64);
        touch(&mut app, f, top, 1.0);
        assert!(matches!(app.game.phase, Phase::Charging { .. }));
        app.pointer_move(f, top.0, top.1 + 0.5 * bh as f64);
        app.frame(1.2);
        app.pointer_up(f, Button::Left, 1.4);
        assert_eq!(app.game.phase, Phase::Rolling);
        let (v, _, _) = app.game.last.unwrap();
        // Half the bar: stick at 0.3 + 6.7 × 0.25 m/s, the ball faster.
        assert!(v > 2.0 && v < 3.0, "{v}");

        // Barely pulled: the cue goes back down.
        let mut app = App::new(1, (1170, 2532), 3.0);
        app.game.phase = Phase::Aiming;
        touch(&mut app, f, top, 0.0);
        app.pointer_up(f, Button::Left, 0.1);
        assert_eq!(app.game.phase, Phase::Aiming);
    }

    /// A second finger stops a pull on the bar, and the two orbit the view.
    #[test]
    fn two_fingers_orbit_instead() {
        let mut app = App::new(1, (1170, 2532), 3.0);
        app.game.phase = Phase::Aiming;
        let (bx, by, bw, _) = app.layout().bar;
        touch(
            &mut app,
            finger(1),
            ((bx + bw * 0.5) as f64, by as f64 + 4.0),
            0.0,
        );
        touch(&mut app, finger(2), (300.0, 1200.0), 0.0);
        assert_eq!(app.game.phase, Phase::Aiming);
        let eye = app.camera.position;
        app.pointer_move(finger(2), 500.0, 1300.0);
        assert!(
            app.camera.position.distance_to(eye) > 1e-3,
            "the view moved"
        );
        app.pointer_up(finger(1), Button::Left, 0.1);
        app.pointer_up(finger(2), Button::Left, 0.1);
        assert_eq!(app.game.phase, Phase::Aiming, "nothing shot");
    }

    /// In hand, a finger carries the cue ball and lifting it puts it down.
    #[test]
    fn a_finger_places_the_ball_in_hand() {
        let mut app = App::new(1, (1170, 2532), 3.0);
        let before = app.game.cue();
        let f = finger(3);
        touch(&mut app, f, (400.0, 1900.0), 0.0);
        app.frame(0.0);
        app.pointer_up(f, Button::Left, 0.1);
        assert_eq!(app.game.phase, Phase::Aiming);
        assert_ne!(app.game.cue(), before);
    }

    #[test]
    fn eight_on_the_break_is_spotted() {
        let mut g = Game::new(1);
        shot(&mut g, Some(1), &[8, 4]);
        assert!(g.table.balls[8].on_table);
        assert_eq!(g.player, 0, "potted the 4 as well");
    }
}
