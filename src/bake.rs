//! Textures baked from meshes: what a detailed mesh looks like, written into
//! the UVs of a plain one.
//!
//! A [`Baker`] knows which texel of a picture each place on a mesh with UVs
//! wears. [`Baker::project`] finds, for each of those places, the place on
//! another mesh — usually one with far more triangles — straight out or in
//! from it, and the [`Projection`] writes maps of that mesh: its normals in
//! the plain mesh's tangent space, how much of the sky each place sees, how
//! it curves, how far off it is, its colours. With the `raytrace` feature
//! [`Baker::light`] writes the light that falls on the mesh in a scene, every
//! bounce of it, as three.js's `lightMap`.
//!
//! ```
//! use threers::bake::{BakeOptions, Baker};
//! use threers::SphereGeometry;
//!
//! let low = SphereGeometry::new(1.0, 12, 8);
//! let high = SphereGeometry::new(1.0, 96, 64);
//! let baker = Baker::new(&low, &BakeOptions::new(64, 64))?;
//! let onto = baker.project(&high)?;
//! let normals = onto.normals().to_texture();
//! let shade = onto.ambient_occlusion(32, None).to_texture();
//! assert_eq!((normals.width, shade.height), (64, 64));
//! # Ok::<(), threers::bake::BakeError>(())
//! ```
//!
//! Everything is in the meshes' own space, which the two must share.

use crate::brush::{Surface, Touch};
use crate::core::BufferGeometry;
use crate::math::Vector3;
use crate::textures::{Texture, TextureFormat};

/// Why a mesh cannot be baked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BakeError(pub String);

impl std::fmt::Display for BakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BakeError {}

fn fail<T>(m: impl Into<String>) -> Result<T, BakeError> {
    Err(BakeError(m.into()))
}

/// The picture to bake into, and how far to look for the other mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct BakeOptions {
    pub width: u32,
    pub height: u32,
    /// How far beside a part of the mesh its texels go on, so that a smooth
    /// look at a seam reads no empty ones. Default 4.
    pub margin: u32,
    /// How far out and in from the plain mesh the other may be. `None`, the
    /// default, is a twentieth of the plain mesh's size.
    pub distance: Option<f32>,
    /// The attribute the texels are laid out by. Default `uv`.
    pub uv: String,
    /// Whether the picture's first row is the top of the UVs, as
    /// [`Texture::flip_y`] has it. Default `true`.
    pub flip_y: bool,
}

impl BakeOptions {
    pub fn new(width: u32, height: u32) -> BakeOptions {
        BakeOptions {
            width,
            height,
            margin: 4,
            distance: None,
            uv: "uv".into(),
            flip_y: true,
        }
    }

    pub fn margin(mut self, texels: u32) -> BakeOptions {
        self.margin = texels;
        self
    }

    pub fn distance(mut self, distance: f32) -> BakeOptions {
        self.distance = Some(distance);
        self
    }

    pub fn uv(mut self, attribute: impl Into<String>) -> BakeOptions {
        self.uv = attribute.into();
        self
    }
}

/// A place on the plain mesh that a texel's middle is on.
#[derive(Debug, Clone, Copy)]
struct Place {
    texel: u32,
    at: Vector3,
    normal: Vector3,
    tangent: Vector3,
    /// Which way the bitangent goes: `normal × tangent` times this.
    sign: f32,
}

/// A mesh with UVs and the texels it wears.
#[derive(Debug, Clone)]
pub struct Baker {
    options: BakeOptions,
    distance: f32,
    places: Vec<Place>,
}

impl Baker {
    /// For a mesh with positions and the UVs the options name. Its normals
    /// are its `normal` attribute, or smooth ones worked out where it has
    /// none; its tangents its `tangent` attribute, or worked out from the
    /// UVs as three.js's `computeTangents` does.
    pub fn new(low: &BufferGeometry, options: &BakeOptions) -> Result<Baker, BakeError> {
        let (w, h) = (options.width as usize, options.height as usize);
        if w == 0 || h == 0 {
            return fail("the picture has no size");
        }
        let Some(points) = low.positions() else {
            return fail("the mesh has no positions");
        };
        let points: Vec<Vector3> = points.collect();
        let Some(uv) = low.get_attribute(&options.uv).filter(|a| a.item_size == 2) else {
            return fail(format!("the mesh has no `{}` to bake by", options.uv));
        };
        if uv.count() < points.len() {
            return fail("the mesh has fewer UVs than positions");
        }
        let uv_of = |i: u32| [uv.array[i as usize * 2], uv.array[i as usize * 2 + 1]];
        let normals = normals_of(low, &points);
        let tangents = tangents_of(low, &points, &normals, &uv_of);
        let (mut lo, mut hi) = (points[0], points[0]);
        for p in &points {
            (lo, hi) = (lo.min(*p), hi.max(*p));
        }
        let distance = options
            .distance
            .unwrap_or((hi - lo).length() * 0.05)
            .max(1e-12);

        // Which place each texel has; those a triangle only touches give way
        // to those one covers.
        let mut of = vec![u32::MAX; w * h];
        let mut covered = vec![false; w * h];
        let mut places: Vec<Place> = Vec::new();
        for t in 0..low.triangle_count() {
            let tri = low.triangle(t);
            if tri.iter().any(|&i| i as usize >= points.len()) {
                continue;
            }
            let c = tri.map(|i| {
                let [u, v] = uv_of(i);
                let v = if options.flip_y { 1.0 - v } else { v };
                [u * w as f32, v * h as f32]
            });
            texels(c, w, h, |i, s, inside| {
                if covered[i] || (!inside && of[i] != u32::MAX) {
                    return;
                }
                covered[i] = inside;
                let mix = |f: &dyn Fn(u32) -> Vector3| {
                    f(tri[0]) * s[0] + f(tri[1]) * s[1] + f(tri[2]) * s[2]
                };
                let normal = mix(&|i| normals[i as usize]).normalize();
                let along = mix(&|i| tangents[i as usize].0);
                let tangent = (along - normal * normal.dot(along)).normalize();
                let place = Place {
                    texel: i as u32,
                    at: mix(&|i| points[i as usize]),
                    normal,
                    tangent,
                    sign: tangents[tri[0] as usize].1,
                };
                if of[i] == u32::MAX {
                    of[i] = places.len() as u32;
                    places.push(place);
                } else {
                    places[of[i] as usize] = place;
                }
            });
        }
        if places.is_empty() {
            return fail("the mesh's UVs cover no texel");
        }
        Ok(Baker {
            options: options.clone(),
            distance,
            places,
        })
    }

    pub fn width(&self) -> u32 {
        self.options.width
    }

    pub fn height(&self) -> u32 {
        self.options.height
    }

    /// How many texels the mesh wears.
    pub fn covered(&self) -> usize {
        self.places.len()
    }

    /// Finds the place on `high` for each texel: the first that a ray meets
    /// from [`distance`](BakeOptions::distance) outside the plain mesh going
    /// in, no further than as far inside. `high` may be the plain mesh
    /// itself, for maps of it alone.
    pub fn project<'a>(&'a self, high: &'a BufferGeometry) -> Result<Projection<'a>, BakeError> {
        let surface = Surface::new(high).map_err(|e| BakeError(e.0))?;
        let hits = self
            .places
            .iter()
            .map(|p| {
                let from = p.at + p.normal * self.distance;
                surface
                    .cast(from, p.normal * -1.0)
                    .filter(|t| t.at.distance_to(from) <= self.distance * 2.0)
            })
            .collect();
        let points: Vec<Vector3> = high.positions().into_iter().flatten().collect();
        let normals = normals_of(high, &points);
        Ok(Projection {
            baker: self,
            geometry: high,
            surface,
            hits,
            normals,
        })
    }

    /// The plain mesh's own places, as a map: x, y and z of each texel.
    pub fn positions(&self) -> Baked {
        self.write([0.0; 4], |p| Some([p.at.x, p.at.y, p.at.z, 1.0]))
    }

    /// A map from what `each` gives for the places, with the margin round
    /// them and `fill` for the rest.
    fn write(&self, fill: [f32; 4], mut each: impl FnMut(&Place) -> Option<[f32; 4]>) -> Baked {
        let (w, h) = (self.options.width as usize, self.options.height as usize);
        let mut data = vec![fill; w * h];
        let mut covered = vec![false; w * h];
        for p in &self.places {
            if let Some(value) = each(p) {
                data[p.texel as usize] = value;
                covered[p.texel as usize] = true;
            }
        }
        let mut known = covered.clone();
        let mut rim: Vec<usize> = (0..w * h).filter(|&i| known[i]).collect();
        for _ in 0..self.options.margin {
            let mut next = Vec::new();
            for i in rim {
                let (x, y) = (i % w, i / w);
                let round = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < w).then(|| i + 1),
                    (y > 0).then(|| i - w),
                    (y + 1 < h).then(|| i + w),
                ];
                for j in round.into_iter().flatten() {
                    if !known[j] {
                        known[j] = true;
                        data[j] = data[i];
                        next.push(j);
                    }
                }
            }
            rim = next;
        }
        Baked {
            width: self.options.width,
            height: self.options.height,
            data,
            covered,
        }
    }
}

/// Where each texel of a [`Baker`] is on another mesh.
#[derive(Debug, Clone)]
pub struct Projection<'a> {
    baker: &'a Baker,
    geometry: &'a BufferGeometry,
    surface: Surface,
    hits: Vec<Option<Touch>>,
    /// Of each vertex of the geometry.
    normals: Vec<Vector3>,
}

impl Projection<'_> {
    /// How many texels found the other mesh.
    pub fn found(&self) -> usize {
        self.hits.iter().flatten().count()
    }

    fn each(&self, fill: [f32; 4], mut f: impl FnMut(&Place, &Touch) -> [f32; 4]) -> Baked {
        let mut hits = self.hits.iter();
        self.baker
            .write(fill, |p| hits.next().unwrap().as_ref().map(|t| f(p, t)))
    }

    /// A vertex value of the other mesh at a touch.
    fn mix<T>(&self, touch: &Touch, f: impl Fn(usize) -> T) -> [(T, f32); 3] {
        let tri = self.geometry.triangle(touch.triangle);
        [0, 1, 2].map(|k| (f(tri[k] as usize), touch.shares[k]))
    }

    fn normal_at(&self, touch: &Touch) -> Vector3 {
        let sum = self
            .mix(touch, |i| self.normals[i])
            .iter()
            .fold(Vector3::ZERO, |s, (n, w)| s + *n * *w);
        if sum.length_sq() > 0.0 {
            sum.normalize()
        } else {
            touch.normal
        }
    }

    /// The other mesh's normals in the plain mesh's tangent space, as a
    /// `normalMap`: x along the tangent, y along the bitangent, z along the
    /// normal, each from −1…1 to 0…1. Texels off the mesh are straight out.
    pub fn normals(&self) -> Baked {
        self.each([0.5, 0.5, 1.0, 1.0], |p, t| {
            let n = self.normal_at(t);
            let across = p.normal.cross(p.tangent) * p.sign;
            let v = Vector3::new(n.dot(p.tangent), n.dot(across), n.dot(p.normal)).normalize();
            [v.x * 0.5 + 0.5, v.y * 0.5 + 0.5, v.z * 0.5 + 0.5, 1.0]
        })
    }

    /// The other mesh's normals in the meshes' own space, from −1…1 to 0…1:
    /// three.js's `ObjectSpaceNormalMap`.
    pub fn object_normals(&self) -> Baked {
        self.each([0.5, 0.5, 1.0, 1.0], |_, t| {
            let n = self.normal_at(t);
            [n.x * 0.5 + 0.5, n.y * 0.5 + 0.5, n.z * 0.5 + 0.5, 1.0]
        })
    }

    /// How much of the sky each place sees, from 0 (none) to 1 (all of it):
    /// an `aoMap`. `rays` leave each place, more of them near straight out,
    /// and those that meet the other mesh within `reach` are shadowed.
    /// `None` reaches any distance.
    pub fn ambient_occlusion(&self, rays: u32, reach: Option<f32>) -> Baked {
        let rays = rays.max(1);
        let reach = reach.unwrap_or(f32::INFINITY);
        let lift = self.baker.distance * 1e-3;
        let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
        self.each([1.0; 4], |p, t| {
            let n = self.normal_at(t);
            // Out of whichever side the plain mesh looks from.
            let n = if n.dot(p.normal) < 0.0 { n * -1.0 } else { n };
            let (a, b) = frame(n);
            let from = t.at + n * lift;
            let turn = hash(p.texel) * std::f32::consts::TAU;
            let mut open = 0u32;
            for r in 0..rays {
                let far = ((r as f32 + 0.5) / rays as f32).sqrt();
                let angle = golden * r as f32 + turn;
                let up = (1.0 - far * far).max(0.0).sqrt();
                let way = a * (far * angle.cos()) + b * (far * angle.sin()) + n * up;
                let hit = self.surface.cast(from, way);
                if hit.is_none_or(|h| h.at.distance_to(from) > reach) {
                    open += 1;
                }
            }
            let v = open as f32 / rays as f32;
            [v, v, v, 1.0]
        })
    }

    /// How the other mesh curves at each place: one over the radius of the
    /// ball it is like there, above zero where it bulges and below where it
    /// is hollow, in every channel. [`Baked::remapped`] brings a range of it
    /// to 0…1 for a picture.
    pub fn curvature(&self) -> Baked {
        let s = &self.surface;
        let curve: Vec<f32> = (0..s.points.len())
            .map(|i| {
                let near = s.neighbours(i as u32);
                let sum: f32 = near
                    .iter()
                    .map(|&j| {
                        let way = s.points[j as usize] - s.points[i];
                        (s.normals[j as usize] - s.normals[i]).dot(way) / way.length_sq().max(1e-30)
                    })
                    .sum();
                sum / near.len().max(1) as f32
            })
            .collect();
        self.each([0.0, 0.0, 0.0, 1.0], |_, t| {
            let v: f32 = self
                .mix(t, |i| curve[s.of[i] as usize])
                .iter()
                .map(|(c, w)| c * w)
                .sum();
            [v, v, v, 1.0]
        })
    }

    /// How far the other mesh is from the plain one along its normal, above
    /// zero outside it: what a `displacementMap` puts back.
    pub fn height(&self) -> Baked {
        self.each([0.0, 0.0, 0.0, 1.0], |p, t| {
            let v = (t.at - p.at).dot(p.normal);
            [v, v, v, 1.0]
        })
    }

    /// An attribute of the other mesh, such as its `color`: up to four
    /// values a texel, with 1 for a fourth it has not.
    pub fn attribute(&self, name: &str) -> Result<Baked, BakeError> {
        let Some(a) = self.geometry.get_attribute(name) else {
            return fail(format!("the mesh has no `{name}`"));
        };
        let size = a.item_size.min(4);
        Ok(self.each([0.0, 0.0, 0.0, 1.0], |_, t| {
            let mut out = [0.0, 0.0, 0.0, 1.0];
            out[..size].fill(0.0);
            for (i, share) in self.mix(t, |i| i) {
                for (k, o) in out[..size].iter_mut().enumerate() {
                    *o += a.array.get(i * a.item_size + k).copied().unwrap_or(0.0) * share;
                }
            }
            out
        }))
    }

    /// A picture the other mesh wears by its `uv`, read smoothly, as the
    /// plain mesh would wear it: one mesh's texture moved to another's UVs.
    /// Its values are kept as they are stored, so a picture in sRGB stays in
    /// sRGB.
    pub fn texture(&self, picture: &Texture) -> Result<Baked, BakeError> {
        let Some(rgba) = picture.to_rgba8() else {
            return fail("the picture's texels cannot be read");
        };
        let Some(uv) = self
            .geometry
            .get_attribute("uv")
            .filter(|a| a.item_size == 2)
        else {
            return fail("the mesh has no UVs to read the picture by");
        };
        let (w, h) = (picture.width as usize, picture.height as usize);
        if w == 0 || h == 0 || rgba.len() < w * h * 4 {
            return fail("the picture has no texels");
        }
        let texel = |x: usize, y: usize| {
            let p = &rgba[(y.min(h - 1) * w + x.min(w - 1)) * 4..][..4];
            [0, 1, 2, 3].map(|k| f32::from(p[k]) / 255.0)
        };
        Ok(self.each([0.0, 0.0, 0.0, 1.0], |_, t| {
            let (mut u, mut v) = (0.0, 0.0);
            for (i, share) in self.mix(t, |i| i) {
                u += uv.array[i * 2] * share;
                v += uv.array[i * 2 + 1] * share;
            }
            let v = if picture.flip_y { 1.0 - v } else { v };
            let (x, y) = ((u * w as f32 - 0.5).max(0.0), (v * h as f32 - 0.5).max(0.0));
            let (x0, y0) = (x.floor() as usize, y.floor() as usize);
            let (fx, fy) = (x - x0 as f32, y - y0 as f32);
            let (a, b, c, d) = (
                texel(x0, y0),
                texel(x0 + 1, y0),
                texel(x0, y0 + 1),
                texel(x0 + 1, y0 + 1),
            );
            [0, 1, 2, 3].map(|k| {
                (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy
            })
        }))
    }
}

#[cfg(feature = "raytrace")]
impl Baker {
    /// The light that falls on the mesh where it stands in a scene, as
    /// three.js's `lightMap`: every light, the environment, glowing surfaces
    /// and all that they bounce, with shadows. `object` is the mesh this
    /// baker was made for; `paths` leave each texel.
    ///
    /// The values are not bounded by one: keep them in a float picture
    /// ([`Baked::to_texture_f32`]). Set it as a material's `light_map` and
    /// take the lights it holds out of the scene, or they count twice.
    pub fn light(
        &self,
        scene: &mut crate::Scene,
        object: crate::core::ObjectId,
        paths: u32,
        settings: &crate::raytrace::RaytraceSettings,
    ) -> Result<Baked, BakeError> {
        use crate::raytrace::{
            cookie_tint, cosine_hemisphere, sample_analytic, Integrator, Onb, RaytraceScene, Rng,
            Scratch,
        };
        scene.update_world();
        let Some(world) = scene.get(object).map(|o| o.matrix_world) else {
            return fail("the scene has no such object");
        };
        let back = world.invert();
        let turn = |n: Vector3| {
            let e = &back.elements;
            Vector3::new(
                e[0] * n.x + e[1] * n.y + e[2] * n.z,
                e[4] * n.x + e[5] * n.y + e[6] * n.z,
                e[8] * n.x + e[9] * n.y + e[10] * n.z,
            )
            .normalize()
        };
        let rt = RaytraceScene::build(scene, settings);
        let integrator = Integrator::new(&rt, settings);
        let lift = integrator.epsilon();
        let paths = paths.max(1);
        let gather = |p: &Place, scratch: &mut Scratch| {
            let n = turn(p.normal);
            let at = p.at.apply_matrix4(&world) + n * lift;
            let onb = Onb::new(n);
            let mut rng = Rng::new(u64::from(p.texel), settings.seed ^ 0x6c69_6768_746d_6170);
            let mut sum = Vector3::ZERO;
            for _ in 0..paths {
                let (u1, u2) = rng.next_2d();
                let way = onb.to_world(cosine_hemisphere(u1, u2));
                let l = integrator.trace_probe(at, way, &mut rng, scratch);
                if l.x.is_finite() && l.y.is_finite() && l.z.is_finite() {
                    // Rays by the cosine: each stands for π of it.
                    sum = sum + l * std::f32::consts::PI;
                }
                for light in &rt.lights {
                    let Some(s) = sample_analytic(light, at, &mut rng) else {
                        continue;
                    };
                    let cos = s.direction.dot(n);
                    if cos <= 0.0 || rt.occluded(at, s.direction, lift, s.distance - lift) {
                        continue;
                    }
                    let tint = cookie_tint(light, &rt.cookies, at);
                    let w = Vector3::new(
                        s.weight.x * tint.x,
                        s.weight.y * tint.y,
                        s.weight.z * tint.z,
                    );
                    if w.x.is_finite() && w.y.is_finite() && w.z.is_finite() {
                        sum = sum + w * cos;
                    }
                }
            }
            sum * (1.0 / paths as f32)
        };
        let light: Vec<Vector3>;
        #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
        {
            use rayon::prelude::*;
            light = self
                .places
                .par_iter()
                .map_init(Scratch::default, |s, p| gather(p, s))
                .collect();
        }
        #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
        {
            let mut s = Scratch::default();
            light = self.places.iter().map(|p| gather(p, &mut s)).collect();
        }
        let mut light = light.into_iter();
        Ok(self.write([0.0, 0.0, 0.0, 1.0], |_| {
            let l = light.next().unwrap();
            Some([l.x, l.y, l.z, 1.0])
        }))
    }
}

/// A baked map: four values a texel, rows as the picture has them.
#[derive(Debug, Clone, PartialEq)]
pub struct Baked {
    pub width: u32,
    pub height: u32,
    pub data: Vec<[f32; 4]>,
    /// The texels that are on the mesh and found what was baked; the others
    /// hold the margin or the fill.
    pub covered: Vec<bool>,
}

impl Baked {
    pub fn get(&self, x: u32, y: u32) -> [f32; 4] {
        self.data[(y * self.width + x) as usize]
    }

    /// The same with `lo`…`hi` of its first three values brought to 0…1.
    pub fn remapped(&self, lo: f32, hi: f32) -> Baked {
        let wide = (hi - lo).abs().max(f32::MIN_POSITIVE).copysign(hi - lo);
        let mut out = self.clone();
        for p in &mut out.data {
            for v in &mut p[..3] {
                *v = ((*v - lo) / wide).clamp(0.0, 1.0);
            }
        }
        out
    }

    /// The least and greatest of the first three values on the mesh.
    pub fn range(&self) -> (f32, f32) {
        let on = self.data.iter().zip(&self.covered).filter(|p| *p.1);
        on.flat_map(|p| &p.0[..3])
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(*v), hi.max(*v))
            })
    }

    fn bytes(&self, curve: impl Fn(f32) -> u8) -> Vec<u8> {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.data
            .iter()
            .flat_map(|p| [curve(p[0]), curve(p[1]), curve(p[2]), byte(p[3])])
            .collect()
    }

    /// A picture of eight bits a channel with the values as they are, from
    /// 0…1: for normals, occlusion, and whatever is not a colour.
    pub fn to_texture(&self) -> Texture {
        let data = self.bytes(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        Texture::new(self.width, self.height, TextureFormat::Rgba8Unorm, data)
    }

    /// A picture of eight bits a channel in sRGB, for colours that are linear
    /// here.
    pub fn to_texture_srgb(&self) -> Texture {
        let data = self.bytes(|v| crate::math::srgb::linear_to_srgb(v.clamp(0.0, 1.0)));
        Texture::new(self.width, self.height, TextureFormat::Rgba8UnormSrgb, data)
    }

    /// A picture of half floats, for values past one: light.
    pub fn to_texture_f32(&self) -> Texture {
        let flat: Vec<f32> = self.data.iter().flatten().copied().collect();
        Texture::from_f32(self.width, self.height, TextureFormat::Rgba16Float, &flat)
    }
}

/// A number from 0 to 1 that is the same for the same texel.
fn hash(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / 16_777_216.0
}

/// Two directions square to `n` and to each other.
fn frame(n: Vector3) -> (Vector3, Vector3) {
    let other = if n.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let a = n.cross(other).normalize();
    (a, n.cross(a))
}

/// A mesh's normals a vertex: its own, or smooth ones across its welded
/// points.
fn normals_of(geometry: &BufferGeometry, points: &[Vector3]) -> Vec<Vector3> {
    if let Some(n) = geometry
        .get_attribute("normal")
        .filter(|a| a.item_size == 3 && a.count() >= points.len())
    {
        return (0..points.len())
            .map(|i| Vector3::new(n.array[i * 3], n.array[i * 3 + 1], n.array[i * 3 + 2]))
            .collect();
    }
    let places: Vec<[f32; 3]> = points.iter().map(|p| p.to_array()).collect();
    let (of, first) = crate::utils::weld::weld(&places);
    let mut sums = vec![Vector3::ZERO; first.len()];
    for t in 0..geometry.triangle_count() {
        let tri = geometry.triangle(t);
        if tri.iter().any(|&i| i as usize >= points.len()) {
            continue;
        }
        let [a, b, c] = tri.map(|i| points[i as usize]);
        let n = (b - a).cross(c - a);
        for i in tri {
            let s = &mut sums[of[i as usize] as usize];
            *s = *s + n;
        }
    }
    of.iter().map(|&i| sums[i as usize].normalize()).collect()
}

/// A mesh's tangents a vertex and the way of their bitangents: its own, or
/// from its UVs.
fn tangents_of(
    geometry: &BufferGeometry,
    points: &[Vector3],
    normals: &[Vector3],
    uv: &dyn Fn(u32) -> [f32; 2],
) -> Vec<(Vector3, f32)> {
    if let Some(t) = geometry
        .get_attribute("tangent")
        .filter(|a| a.item_size == 4 && a.count() >= points.len())
    {
        return (0..points.len())
            .map(|i| {
                let v = &t.array[i * 4..][..4];
                (Vector3::new(v[0], v[1], v[2]), v[3])
            })
            .collect();
    }
    let mut along = vec![Vector3::ZERO; points.len()];
    let mut across = vec![Vector3::ZERO; points.len()];
    for t in 0..geometry.triangle_count() {
        let tri = geometry.triangle(t);
        if tri.iter().any(|&i| i as usize >= points.len()) {
            continue;
        }
        let [a, b, c] = tri.map(|i| points[i as usize]);
        let [ua, ub, uc] = tri.map(uv);
        let (e1, e2) = (b - a, c - a);
        let (s1, s2) = (
            [ub[0] - ua[0], ub[1] - ua[1]],
            [uc[0] - ua[0], uc[1] - ua[1]],
        );
        let r = 1.0 / (s1[0] * s2[1] - s2[0] * s1[1]);
        if !r.is_finite() {
            continue;
        }
        let s = (e1 * s2[1] - e2 * s1[1]) * r;
        let d = (e2 * s1[0] - e1 * s2[0]) * r;
        for i in tri {
            along[i as usize] = along[i as usize] + s;
            across[i as usize] = across[i as usize] + d;
        }
    }
    (0..points.len())
        .map(|i| {
            let n = normals[i];
            let t = along[i] - n * n.dot(along[i]);
            let t = if t.length_sq() > 0.0 {
                t.normalize()
            } else {
                frame(n).0
            };
            let sign = if n.cross(t).dot(across[i]) < 0.0 {
                -1.0
            } else {
                1.0
            };
            (t, sign)
        })
        .collect()
}

/// The texels a triangle reaches, with the shares of its corners there and
/// whether it covers the texel's middle or only comes within half a texel.
fn texels(c: [[f32; 2]; 3], w: usize, h: usize, mut each: impl FnMut(usize, [f32; 3], bool)) {
    let [a, b, d] = c;
    let cross = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    let area = cross(a, b, d);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    let of = |k: usize, f: fn(f32, f32) -> f32| f(f(a[k], b[k]), d[k]);
    let lo = [0, 1].map(|k| (of(k, f32::min) - 0.5).floor().max(0.0) as usize);
    let hi =
        [(0, w), (1, h)].map(|(k, n)| ((of(k, f32::max) + 0.5).ceil().max(0.0) as usize).min(n));
    let long = |p: [f32; 2], q: [f32; 2]| (q[0] - p[0]).hypot(q[1] - p[1]);
    let over = [long(b, d), long(d, a), long(a, b)].map(|l| 0.5 * l / area.abs());
    for y in lo[1]..hi[1] {
        for x in lo[0]..hi[0] {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let s = [cross(b, d, p), cross(d, a, p), cross(a, b, p)].map(|s| s / area);
            if (0..3).all(|k| s[k] >= -over[k]) {
                let inside = s.iter().all(|s| *s >= 0.0);
                let s = s.map(|s| s.max(0.0));
                let sum = s[0] + s[1] + s[2];
                each(y * w + x, s.map(|s| s / sum), inside);
            }
        }
    }
}

#[cfg(test)]
mod tests;
