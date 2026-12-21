//! Scattering copies of something over a surface — moss on a rock, pebbles on
//! a beach, grass on terrain — as Maya's MASH or XGen instancing do.
//!
//! [`scatter_points`] picks points uniformly by area over a geometry's
//! triangles, keeps or rejects each by a density mask, the slope and a
//! minimum spacing, and gives each a random orientation and scale.
//! [`scatter_matrices`] turns those into instance transforms, and
//! [`scatter_instanced_mesh`] into an [`InstancedMesh`] ready to add to a
//! scene: one draw for every copy.
//!
//! ```
//! use threers::geometries::{scatter_matrices, PlaneGeometry, ScatterOptions};
//! use threers::math::Matrix4;
//! let ground = PlaneGeometry::new(10.0, 10.0);
//! let rocks = scatter_matrices(&ground, Matrix4::identity(), &ScatterOptions {
//!     count: 200,
//!     min_spacing: 0.3,
//!     ..Default::default()
//! });
//! assert_eq!(rocks.len(), 200);
//! ```

use crate::core::{BufferGeometry, InstancedMesh};
use crate::materials::Material;
use crate::math::{Matrix3, Matrix4, Quaternion, Vector2, Vector3};
use crate::textures::{CpuTexture, Texture};
use std::collections::HashMap;
use std::sync::Arc;

/// How [`scatter_points`] places copies.
#[derive(Debug, Clone)]
pub struct ScatterOptions {
    /// How many points to place. Fewer come back when the mask, the slope
    /// limit or the spacing leave too little room — see `max_attempts`.
    pub count: usize,
    /// The same seed and options give the same points.
    pub seed: u64,
    /// A texture read at each candidate's UV: its red channel (after sRGB
    /// decoding, for a colour texture) is the chance a point there is kept,
    /// so black is bare and white fully covered.
    pub density_map: Option<Arc<Texture>>,
    /// Up for every copy: 0 stands it along `up`, 1 along the surface normal,
    /// and between the two blends — 0.5 is a tree that leans with a hillside
    /// without growing out of it at right angles.
    pub align_to_normal: f32,
    /// World up, for `align_to_normal` below 1 and for `max_slope`.
    pub up: Vector3,
    /// The largest random turn about the copy's own up, in radians. `TAU`
    /// (the default) is any heading.
    pub yaw: f32,
    /// The largest random lean away from the copy's up, in radians.
    pub tilt: f32,
    /// The range a uniform scale is drawn from.
    pub scale: (f32, f32),
    /// Only surfaces at most this far from `up` get copies, in radians: `PI`
    /// (the default) is every surface, `0.5` only fairly level ground.
    pub max_slope: f32,
    /// The least distance between two points. 0 lets them touch or overlap.
    pub min_spacing: f32,
    /// Candidates tried per point asked for before giving up on the rest.
    pub max_attempts: usize,
    /// Interpolate the geometry's `normal` attribute rather than use each
    /// face's own normal, so copies on a curved surface follow the curve.
    pub smooth_normals: bool,
}

impl Default for ScatterOptions {
    fn default() -> Self {
        Self {
            count: 100,
            seed: 1,
            density_map: None,
            align_to_normal: 1.0,
            up: Vector3::UP,
            yaw: std::f32::consts::TAU,
            tilt: 0.0,
            scale: (1.0, 1.0),
            max_slope: std::f32::consts::PI,
            min_spacing: 0.0,
            max_attempts: 30,
            smooth_normals: true,
        }
    }
}

/// One scattered copy, in the coordinates the surface was given in.
#[derive(Debug, Clone, Copy)]
pub struct ScatterPoint {
    pub position: Vector3,
    /// The surface's unit normal there.
    pub normal: Vector3,
    pub uv: Vector2,
    /// The copy's orientation: its local +Y is its up.
    pub rotation: Quaternion,
    pub scale: f32,
}

impl ScatterPoint {
    /// The copy's transform.
    pub fn matrix(&self) -> Matrix4 {
        Matrix4::compose(
            self.position,
            self.rotation,
            Vector3::new(self.scale, self.scale, self.scale),
        )
    }
}

/// A small, fast, seedable generator (SplitMix64) — scattering wants
/// reproducible points, not cryptographic ones.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The surface's triangles as corner indices, with a running area for
/// picking one in proportion to its size.
struct Surface<'a> {
    positions: &'a [f32],
    normals: Option<&'a [f32]>,
    uvs: Option<&'a [f32]>,
    triangles: Vec<[usize; 3]>,
    cumulative: Vec<f32>,
}

impl<'a> Surface<'a> {
    fn new(geometry: &'a BufferGeometry, transform: &Matrix4) -> Option<Self> {
        let p = geometry
            .get_attribute("position")
            .filter(|a| a.item_size >= 3)?;
        let normals = geometry
            .get_attribute("normal")
            .filter(|a| a.item_size == 3 && a.count() == p.count())
            .map(|a| &a.array[..]);
        let uvs = geometry
            .get_attribute("uv")
            .filter(|a| a.item_size == 2 && a.count() == p.count())
            .map(|a| &a.array[..]);
        let count = p.count();
        let index: Vec<usize> = match &geometry.index {
            Some(ix) => ix
                .iter()
                .map(|&i| i as usize)
                .filter(|&i| i < count)
                .collect(),
            None => (0..count).collect(),
        };
        let at = |i: usize| -> Vector3 {
            let b = i * p.item_size;
            Vector3::new(p.array[b], p.array[b + 1], p.array[b + 2]).apply_matrix4(transform)
        };
        let mut triangles = Vec::with_capacity(index.len() / 3);
        let mut cumulative = Vec::with_capacity(index.len() / 3);
        let mut total = 0.0;
        for t in index.as_chunks::<3>().0 {
            let [a, b, c] = [at(t[0]), at(t[1]), at(t[2])];
            let area = (b - a).cross(c - a).length() * 0.5;
            if area > 0.0 {
                total += area;
                triangles.push(*t);
                cumulative.push(total);
            }
        }
        (!triangles.is_empty()).then_some(Self {
            positions: &p.array,
            normals,
            uvs,
            triangles,
            cumulative,
        })
    }
}

/// Points scattered over `geometry`, transformed by `transform` first — the
/// surface object's world matrix, to scatter in world space. See
/// [`ScatterOptions`]. Empty for a geometry with no triangles.
pub fn scatter_points(
    geometry: &BufferGeometry,
    transform: Matrix4,
    options: &ScatterOptions,
) -> Vec<ScatterPoint> {
    let Some(surface) = Surface::new(geometry, &transform) else {
        return Vec::new();
    };
    let p_size = geometry
        .get_attribute("position")
        .map_or(3, |a| a.item_size);
    let normal_matrix = Matrix3::normal_matrix(&transform);
    let mask = options
        .density_map
        .as_ref()
        .and_then(|t| CpuTexture::from_texture(t));
    let up = if options.up.length_sq() > 0.0 {
        options.up.normalize()
    } else {
        Vector3::UP
    };
    let cos_max_slope = options.max_slope.cos();
    let total = *surface.cumulative.last().unwrap();
    let mut rng = Rng(options.seed);
    let spacing = options.min_spacing.max(0.0);
    let mut grid: HashMap<(i32, i32, i32), Vec<Vector3>> = HashMap::new();
    let cell = |p: Vector3| -> (i32, i32, i32) {
        (
            (p.x / spacing).floor() as i32,
            (p.y / spacing).floor() as i32,
            (p.z / spacing).floor() as i32,
        )
    };

    let mut out = Vec::with_capacity(options.count);
    let attempts = options.count.saturating_mul(options.max_attempts.max(1));
    for _ in 0..attempts {
        if out.len() >= options.count {
            break;
        }
        let x = rng.next() * total;
        let ti = surface
            .cumulative
            .partition_point(|&c| c < x)
            .min(surface.triangles.len() - 1);
        let t = surface.triangles[ti];
        let (mut u, mut v) = (rng.next(), rng.next());
        if u + v > 1.0 {
            u = 1.0 - u;
            v = 1.0 - v;
        }
        let w = [1.0 - u - v, u, v];
        let corner = |arr: &[f32], i: usize, size: usize| -> [f32; 3] {
            let b = i * size;
            [arr[b], arr[b + 1], if size > 2 { arr[b + 2] } else { 0.0 }]
        };
        let lerp = |arr: &[f32], size: usize| -> [f32; 3] {
            let mut r = [0.0; 3];
            for (k, &i) in t.iter().enumerate() {
                let c = corner(arr, i, size);
                for j in 0..3 {
                    r[j] += c[j] * w[k];
                }
            }
            r
        };
        let local = lerp(surface.positions, p_size);
        let position = Vector3::new(local[0], local[1], local[2]).apply_matrix4(&transform);
        let face = {
            let pt = |i: usize| {
                let c = corner(surface.positions, i, p_size);
                Vector3::new(c[0], c[1], c[2]).apply_matrix4(&transform)
            };
            let [a, b, c] = [pt(t[0]), pt(t[1]), pt(t[2])];
            (b - a).cross(c - a).normalize()
        };
        let normal = match surface.normals {
            Some(n) if options.smooth_normals => {
                let n = lerp(n, 3);
                let e = &normal_matrix.elements;
                let n = Vector3::new(
                    e[0] * n[0] + e[3] * n[1] + e[6] * n[2],
                    e[1] * n[0] + e[4] * n[1] + e[7] * n[2],
                    e[2] * n[0] + e[5] * n[1] + e[8] * n[2],
                );
                if n.length_sq() > 1e-12 {
                    n.normalize()
                } else {
                    face
                }
            }
            _ => face,
        };
        let uv = surface.uvs.map_or(Vector2::new(0.0, 0.0), |a| {
            let r = lerp(a, 2);
            Vector2::new(r[0], r[1])
        });

        if normal.dot(up) < cos_max_slope {
            continue;
        }
        if let Some(mask) = &mask
            && rng.next() >= mask.sample(uv)[0]
        {
            continue;
        }
        if spacing > 0.0 {
            let (cx, cy, cz) = cell(position);
            let near = (-1..=1).flat_map(|dx| {
                (-1..=1).flat_map(move |dy| (-1..=1).map(move |dz| (cx + dx, cy + dy, cz + dz)))
            });
            let crowded = near
                .filter_map(|k| grid.get(&k))
                .flatten()
                .any(|q| (*q - position).length_sq() < spacing * spacing);
            if crowded {
                continue;
            }
            grid.entry((cx, cy, cz)).or_default().push(position);
        }

        // Up: `up` blended toward the normal, then a random lean and heading.
        let blend = options.align_to_normal.clamp(0.0, 1.0);
        let mut axis = up * (1.0 - blend) + normal * blend;
        if axis.length_sq() < 1e-12 {
            axis = normal;
        }
        let axis = axis.normalize();
        let mut rotation = Quaternion::from_unit_vectors(Vector3::UP, axis);
        if options.tilt > 0.0 {
            // A lean about a random horizontal axis of the copy.
            let a = rng.next() * std::f32::consts::TAU;
            let lean = Quaternion::from_axis_angle(
                Vector3::new(a.cos(), 0.0, a.sin()),
                rng.next() * options.tilt,
            );
            rotation = rotation.multiply(lean);
        }
        let yaw = Quaternion::from_axis_angle(Vector3::UP, rng.next() * options.yaw);
        rotation = rotation.multiply(yaw);
        let (lo, hi) = options.scale;
        let scale = lo + (hi - lo) * rng.next();
        out.push(ScatterPoint {
            position,
            normal,
            uv,
            rotation,
            scale,
        });
    }
    out
}

/// [`scatter_points`] as instance transforms.
pub fn scatter_matrices(
    geometry: &BufferGeometry,
    transform: Matrix4,
    options: &ScatterOptions,
) -> Vec<Matrix4> {
    scatter_points(geometry, transform, options)
        .iter()
        .map(ScatterPoint::matrix)
        .collect()
}

/// An [`InstancedMesh`] of `instance` drawn with `material`, one copy per
/// point scattered over `surface` (transformed by `surface_transform`). Add it
/// at the origin with no transform of its own: the copies are placed where
/// the surface is.
pub fn scatter_instanced_mesh(
    surface: &BufferGeometry,
    surface_transform: Matrix4,
    instance: BufferGeometry,
    material: Material,
    options: &ScatterOptions,
) -> InstancedMesh {
    let matrices = scatter_matrices(surface, surface_transform, options);
    let mut mesh = InstancedMesh::new(instance, material, matrices.len());
    for (i, m) in matrices.into_iter().enumerate() {
        mesh.set_matrix_at(i, m);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::{PlaneGeometry, SphereGeometry};
    use crate::textures::TextureFormat;

    /// A plane in XY, as `PlaneGeometry` builds it, turned to lie in XZ.
    fn ground() -> (BufferGeometry, Matrix4) {
        let m = Matrix4::from_quaternion(Quaternion::from_axis_angle(
            Vector3::new(1.0, 0.0, 0.0),
            -std::f32::consts::FRAC_PI_2,
        ));
        (PlaneGeometry::new(10.0, 10.0), m)
    }

    #[test]
    fn points_lie_on_the_surface_and_are_spread_by_area() {
        let (g, m) = ground();
        let pts = scatter_points(
            &g,
            m,
            &ScatterOptions {
                count: 4000,
                ..Default::default()
            },
        );
        assert_eq!(pts.len(), 4000);
        let mut quadrants = [0usize; 4];
        for p in &pts {
            assert!(
                p.position.y.abs() < 1e-4,
                "off the ground: {:?}",
                p.position
            );
            assert!(p.position.x.abs() <= 5.0 + 1e-4 && p.position.z.abs() <= 5.0 + 1e-4);
            assert!((p.normal - Vector3::UP).length() < 1e-4);
            quadrants[(p.position.x > 0.0) as usize * 2 + (p.position.z > 0.0) as usize] += 1;
        }
        for q in quadrants {
            assert!(
                (q as f32 / 1000.0 - 1.0).abs() < 0.1,
                "quadrants {quadrants:?} are uneven"
            );
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_points_and_another_does_not() {
        let (g, m) = ground();
        let a = scatter_matrices(
            &g,
            m,
            &ScatterOptions {
                count: 50,
                seed: 7,
                ..Default::default()
            },
        );
        let b = scatter_matrices(
            &g,
            m,
            &ScatterOptions {
                count: 50,
                seed: 7,
                ..Default::default()
            },
        );
        let c = scatter_matrices(
            &g,
            m,
            &ScatterOptions {
                count: 50,
                seed: 8,
                ..Default::default()
            },
        );
        assert!(a.iter().zip(&b).all(|(x, y)| x.elements == y.elements));
        assert!(a.iter().zip(&c).any(|(x, y)| x.elements != y.elements));
    }

    #[test]
    fn min_spacing_is_kept_between_every_pair() {
        let (g, m) = ground();
        let pts = scatter_points(
            &g,
            m,
            &ScatterOptions {
                count: 300,
                min_spacing: 0.4,
                ..Default::default()
            },
        );
        assert_eq!(pts.len(), 300);
        for (i, a) in pts.iter().enumerate() {
            for b in &pts[i + 1..] {
                assert!((a.position - b.position).length() >= 0.4 - 1e-5);
            }
        }
        // More than fit gives back fewer, rather than running forever.
        let crowded = scatter_points(
            &g,
            m,
            &ScatterOptions {
                count: 10_000,
                min_spacing: 1.0,
                ..Default::default()
            },
        );
        assert!(
            crowded.len() < 200,
            "{} points 1 apart on 100 m²",
            crowded.len()
        );
    }

    #[test]
    fn the_density_map_decides_where_copies_go() {
        // Left half white, right half black: a plane's U runs along X.
        let s = 16u32;
        let data: Vec<u8> = (0..s * s)
            .flat_map(|i| {
                let v = if i % s < s / 2 { 255 } else { 0 };
                [v, v, v, 255]
            })
            .collect();
        let mask = Arc::new(Texture::new(s, s, TextureFormat::Rgba8Unorm, data));
        let (g, m) = ground();
        let pts = scatter_points(
            &g,
            m,
            &ScatterOptions {
                count: 500,
                density_map: Some(mask),
                ..Default::default()
            },
        );
        assert_eq!(pts.len(), 500);
        assert!(
            pts.iter().all(|p| p.uv.x < 0.5 + 1.0 / s as f32),
            "a copy on the black half"
        );
    }

    #[test]
    fn copies_stand_on_the_normal_or_on_up_as_asked() {
        let sphere = SphereGeometry::new(1.0, 32, 16);
        let on_normal = scatter_points(&sphere, Matrix4::identity(), &ScatterOptions::default());
        for p in &on_normal {
            let copy_up = Vector3::UP.apply_quaternion(p.rotation);
            assert!((copy_up - p.normal).length() < 1e-3);
            // A unit sphere's smooth normal is its position.
            assert!((p.normal - p.position.normalize()).length() < 0.02);
        }
        let upright = scatter_points(
            &sphere,
            Matrix4::identity(),
            &ScatterOptions {
                align_to_normal: 0.0,
                ..Default::default()
            },
        );
        for p in &upright {
            assert!((Vector3::UP.apply_quaternion(p.rotation) - Vector3::UP).length() < 1e-3);
        }
    }

    #[test]
    fn max_slope_keeps_copies_off_steep_ground() {
        let sphere = SphereGeometry::new(1.0, 32, 16);
        let pts = scatter_points(
            &sphere,
            Matrix4::identity(),
            &ScatterOptions {
                count: 300,
                max_slope: 0.5,
                ..Default::default()
            },
        );
        assert_eq!(pts.len(), 300);
        assert!(pts
            .iter()
            .all(|p| p.normal.dot(Vector3::UP) >= 0.5f32.cos() - 1e-4));
    }
}
