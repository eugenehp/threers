//! Baking: geometry frozen so it need not be made again — a Bake node's
//! input kept (the nodes before it then never run), a simulation's frames
//! kept for playback — in memory, as bytes, or in files.
//!
//! The byte format is this crate's own (little-endian, versioned, every
//! component and attribute): `encode` and `decode` round-trip a geometry
//! exactly, instances and sparse volumes included.

use std::sync::Arc;

use super::geometry::{
    Attributes, Column, Curves, Datum, DatumKind, Geometry, Instances, Mesh, PointCloud,
};
use super::volume::Volume;
use crate::math::{Matrix4, Vector3};

const MAGIC: &[u8; 4] = b"GNB2";
/// The first format, before volumes had a kind: still read.
const MAGIC_V1: &[u8; 4] = b"GNB1";
const FRAMES_MAGIC: &[u8; 4] = b"GNF1";

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    fn str(&mut self, s: &str) {
        self.len(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }
    fn vec3s(&mut self, v: &[Vector3]) {
        self.len(v.len());
        for p in v {
            self.f32(p.x);
            self.f32(p.y);
            self.f32(p.z);
        }
    }
    fn u32s(&mut self, v: &[u32]) {
        self.len(v.len());
        for &x in v {
            self.u32(x);
        }
    }
    fn column(&mut self, c: &Column) {
        match c {
            Column::Float(v) => {
                self.u8(0);
                self.len(v.len());
                v.iter().for_each(|&x| self.f32(x));
            }
            Column::Int(v) => {
                self.u8(1);
                self.len(v.len());
                v.iter().for_each(|&x| self.u32(x as u32));
            }
            Column::Bool(v) => {
                self.u8(2);
                self.len(v.len());
                v.iter().for_each(|&x| self.u8(x as u8));
            }
            Column::Vector(v) => {
                self.u8(3);
                self.vec3s(v);
            }
            Column::Color(v) => {
                self.u8(4);
                self.len(v.len());
                v.iter().flatten().for_each(|&x| self.f32(x));
            }
            Column::Rotation(v) => {
                self.u8(5);
                self.len(v.len());
                v.iter()
                    .for_each(|q| [q.x, q.y, q.z, q.w].into_iter().for_each(|x| self.f32(x)));
            }
            Column::Data(kind, v) => {
                self.u8(6);
                self.u8(match kind {
                    DatumKind::Str => 0,
                    DatumKind::Matrix3 => 1,
                    DatumKind::Matrix4 => 2,
                    DatumKind::Floats => 3,
                    DatumKind::Ints => 4,
                    DatumKind::Vectors => 5,
                    DatumKind::Strs => 6,
                });
                self.len(v.len());
                for d in v.iter() {
                    match d {
                        Datum::Str(s) => self.str(s),
                        Datum::Matrix3(m) => m.iter().for_each(|&x| self.f32(x)),
                        Datum::Matrix4(m) => m.iter().for_each(|&x| self.f32(x)),
                        Datum::Floats(a) => {
                            self.len(a.len());
                            a.iter().for_each(|&x| self.f32(x));
                        }
                        Datum::Ints(a) => {
                            self.len(a.len());
                            a.iter().for_each(|&x| self.u32(x as u32));
                        }
                        Datum::Vectors(a) => self.vec3s(a),
                        Datum::Strs(a) => {
                            self.len(a.len());
                            a.iter().for_each(|s| self.str(s));
                        }
                    }
                }
            }
        }
    }
    fn attributes(&mut self, a: &Attributes) {
        self.len(a.len());
        for (k, c) in a {
            self.str(k);
            self.column(c);
        }
    }
    fn geometry(&mut self, g: &Geometry) {
        let flags = g.mesh.is_some() as u8
            | (g.points.is_some() as u8) << 1
            | (g.curves.is_some() as u8) << 2
            | (g.instances.is_some() as u8) << 3
            | (g.volume.is_some() as u8) << 4
            | (!g.detail.is_empty() as u8) << 5;
        self.u8(flags);
        if let Some(m) = &g.mesh {
            self.vec3s(&m.positions);
            self.u32s(&m.face_offsets);
            self.u32s(&m.corner_verts);
            self.u32s(&m.loose_edges.iter().flatten().copied().collect::<Vec<_>>());
            self.attributes(&m.point_attributes);
            self.attributes(&m.face_attributes);
            self.attributes(&m.corner_attributes);
        }
        if let Some(p) = &g.points {
            self.vec3s(&p.positions);
            self.attributes(&p.attributes);
        }
        if let Some(c) = &g.curves {
            self.vec3s(&c.positions);
            self.u32s(&c.curve_offsets);
            self.len(c.cyclic.len());
            c.cyclic.iter().for_each(|&b| self.u8(b as u8));
            self.attributes(&c.point_attributes);
            self.attributes(&c.curve_attributes);
        }
        if let Some(i) = &g.instances {
            self.len(i.references.len());
            for r in &i.references {
                self.geometry(r);
            }
            self.u32s(&i.reference_index);
            self.len(i.transforms.len());
            for t in &i.transforms {
                t.elements.iter().for_each(|&x| self.f32(x));
            }
            self.attributes(&i.attributes);
        }
        if let Some(v) = &g.volume {
            self.vec3s(&[v.origin]);
            self.f32(v.voxel_size);
            self.u8(match v.kind {
                super::volume::GridKind::Density => 0,
                super::volume::GridKind::Sdf => 1,
            });
            self.f32(v.background);
            let mut keys: Vec<&[i64; 3]> = v.blocks.keys().collect();
            keys.sort();
            self.len(keys.len());
            for k in keys {
                k.iter().for_each(|&x| self.i64(x));
                v.blocks[k].iter().for_each(|&x| self.f32(x));
            }
        }
        if !g.detail.is_empty() {
            self.attributes(&g.detail);
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    version: u8,
}

type R<T> = Result<T, String>;

impl Reader<'_> {
    fn take(&mut self, n: usize) -> R<&[u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.b.len())
            .ok_or("the bake ends early")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> R<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> R<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// A count of items of `size` bytes each, checked against what is left
    /// so a corrupt count cannot ask for a huge allocation.
    fn len(&mut self, size: usize) -> R<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(size.max(1)) > self.b.len() - self.at {
            return Err(format!("a count of {n} runs past the bake's end"));
        }
        Ok(n)
    }
    fn str(&mut self) -> R<String> {
        let n = self.len(1)?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|e| e.to_string())
    }
    fn vec3s(&mut self) -> R<Vec<Vector3>> {
        let n = self.len(12)?;
        (0..n)
            .map(|_| Ok(Vector3::new(self.f32()?, self.f32()?, self.f32()?)))
            .collect()
    }
    fn u32s(&mut self) -> R<Vec<u32>> {
        let n = self.len(4)?;
        (0..n).map(|_| self.u32()).collect()
    }
    fn column(&mut self) -> R<Column> {
        Ok(match self.u8()? {
            0 => {
                let n = self.len(4)?;
                Column::Float((0..n).map(|_| self.f32()).collect::<R<_>>()?)
            }
            1 => {
                let n = self.len(4)?;
                Column::Int(
                    (0..n)
                        .map(|_| self.u32().map(|x| x as i32))
                        .collect::<R<_>>()?,
                )
            }
            2 => {
                let n = self.len(1)?;
                Column::Bool(
                    (0..n)
                        .map(|_| self.u8().map(|x| x != 0))
                        .collect::<R<_>>()?,
                )
            }
            3 => Column::Vector(self.vec3s()?.into()),
            4 => {
                let n = self.len(16)?;
                Column::Color(
                    (0..n)
                        .map(|_| Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?]))
                        .collect::<R<_>>()?,
                )
            }
            5 => {
                let n = self.len(16)?;
                Column::Rotation(
                    (0..n)
                        .map(|_| {
                            Ok(crate::math::Quaternion {
                                x: self.f32()?,
                                y: self.f32()?,
                                z: self.f32()?,
                                w: self.f32()?,
                            })
                        })
                        .collect::<R<_>>()?,
                )
            }
            6 => {
                let kind = match self.u8()? {
                    0 => DatumKind::Str,
                    1 => DatumKind::Matrix3,
                    2 => DatumKind::Matrix4,
                    3 => DatumKind::Floats,
                    4 => DatumKind::Ints,
                    5 => DatumKind::Vectors,
                    6 => DatumKind::Strs,
                    k => return Err(format!("unknown kind of data column {k}")),
                };
                let n = self.len(4)?;
                let mut values = Vec::with_capacity(n);
                for _ in 0..n {
                    values.push(match kind {
                        DatumKind::Str => Datum::Str(Arc::from(self.str()?)),
                        DatumKind::Matrix3 => {
                            let mut m = [0.0; 9];
                            for x in &mut m {
                                *x = self.f32()?;
                            }
                            Datum::Matrix3(m)
                        }
                        DatumKind::Matrix4 => {
                            let mut m = [0.0; 16];
                            for x in &mut m {
                                *x = self.f32()?;
                            }
                            Datum::Matrix4(m)
                        }
                        DatumKind::Floats => {
                            let n = self.len(4)?;
                            Datum::Floats((0..n).map(|_| self.f32()).collect::<R<_>>()?)
                        }
                        DatumKind::Ints => {
                            let n = self.len(4)?;
                            Datum::Ints(
                                (0..n)
                                    .map(|_| self.u32().map(|x| x as i32))
                                    .collect::<R<_>>()?,
                            )
                        }
                        DatumKind::Vectors => Datum::Vectors(self.vec3s()?.into()),
                        DatumKind::Strs => {
                            let n = self.len(4)?;
                            Datum::Strs(
                                (0..n)
                                    .map(|_| self.str().map(|s| Arc::from(s)))
                                    .collect::<R<_>>()?,
                            )
                        }
                    });
                }
                Column::Data(kind, values.into())
            }
            t => return Err(format!("unknown column type {t}")),
        })
    }
    fn attributes(&mut self) -> R<Attributes> {
        let n = self.len(6)?;
        let mut a = Attributes::new();
        for _ in 0..n {
            let k = self.str()?;
            a.insert(k, self.column()?);
        }
        Ok(a)
    }
    fn geometry(&mut self, depth: usize) -> R<Geometry> {
        if depth > 64 {
            return Err("instances nested too deep".into());
        }
        let flags = self.u8()?;
        let mut g = Geometry::default();
        if flags & 1 != 0 {
            let positions = self.vec3s()?;
            let face_offsets = self.u32s()?;
            let corner_verts = self.u32s()?;
            let loose: Vec<u32> = self.u32s()?;
            let mesh = Mesh {
                positions: positions.into(),
                face_offsets: face_offsets.into(),
                corner_verts: corner_verts.into(),
                loose_edges: loose
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| [c[0], c[1]])
                    .collect(),
                point_attributes: self.attributes()?,
                face_attributes: self.attributes()?,
                corner_attributes: self.attributes()?,
            };
            check_mesh(&mesh)?;
            g.mesh = Some(mesh);
        }
        if flags & 2 != 0 {
            g.points = Some(PointCloud {
                positions: self.vec3s()?.into(),
                attributes: self.attributes()?,
            });
        }
        if flags & 4 != 0 {
            let positions = self.vec3s()?;
            let curve_offsets = self.u32s()?;
            let n = self.len(1)?;
            let cyclic = (0..n)
                .map(|_| self.u8().map(|b| b != 0))
                .collect::<R<_>>()?;
            let curves = Curves {
                positions: positions.into(),
                curve_offsets: curve_offsets.into(),
                cyclic,
                point_attributes: self.attributes()?,
                curve_attributes: self.attributes()?,
            };
            if curves.curve_offsets.windows(2).any(|w| w[0] > w[1])
                || curves
                    .curve_offsets
                    .last()
                    .is_some_and(|&e| e as usize > curves.positions.len())
            {
                return Err("curve offsets out of order".into());
            }
            g.curves = Some(curves);
        }
        if flags & 8 != 0 {
            let n = self.len(1)?;
            let references = (0..n)
                .map(|_| self.geometry(depth + 1).map(Arc::new))
                .collect::<R<Vec<_>>>()?;
            let reference_index = self.u32s()?;
            if reference_index
                .iter()
                .any(|&r| r as usize >= references.len())
            {
                return Err("an instance of a reference that is not there".into());
            }
            let t = self.len(64)?;
            let transforms = (0..t)
                .map(|_| {
                    let mut e = [0.0f32; 16];
                    for x in &mut e {
                        *x = self.f32()?;
                    }
                    Ok(Matrix4 { elements: e })
                })
                .collect::<R<_>>()?;
            g.instances = Some(Instances {
                references,
                reference_index: reference_index.into(),
                transforms,
                attributes: self.attributes()?,
            });
        }
        if flags & 16 != 0 {
            let origin = self
                .vec3s()?
                .first()
                .copied()
                .ok_or("a volume without an origin")?;
            let mut v = Volume::new(origin, self.f32()?)?;
            if self.version >= 2 {
                v.kind = match self.u8()? {
                    0 => super::volume::GridKind::Density,
                    1 => super::volume::GridKind::Sdf,
                    k => return Err(format!("unknown grid kind {k}")),
                };
                v.background = self.f32()?;
            }
            let n = self.len(24 + 4 * 512)?;
            for _ in 0..n {
                let key = [self.i64()?, self.i64()?, self.i64()?];
                let mut block = Box::new([0.0f32; 512]);
                for x in block.iter_mut() {
                    *x = self.f32()?;
                }
                v.blocks.insert(key, block);
            }
            g.volume = Some(v);
        }
        if flags & 32 != 0 {
            g.detail = self.attributes()?;
            // One value each, or it is not the geometry's.
            g.detail.retain(|_, c| c.len() == 1);
        }
        Ok(g)
    }
}

/// A decoded mesh's indices must be in range, or later nodes would panic.
fn check_mesh(m: &Mesh) -> R<()> {
    let n = m.positions.len() as u32;
    if m.face_offsets.windows(2).any(|w| w[0] > w[1])
        || m.face_offsets
            .last()
            .is_some_and(|&e| e as usize > m.corner_verts.len())
    {
        return Err("face offsets out of order".into());
    }
    if m.corner_verts
        .iter()
        .chain(m.loose_edges.iter().flatten())
        .any(|&v| v >= n)
    {
        return Err("a corner of a point that is not there".into());
    }
    let sizes = [
        (&m.point_attributes, m.positions.len()),
        (&m.face_attributes, m.faces_len()),
        (&m.corner_attributes, m.corner_verts.len()),
    ];
    for (attrs, len) in sizes {
        if attrs.values().any(|c| c.len() != len) {
            return Err("an attribute the wrong length".into());
        }
    }
    Ok(())
}

/// A geometry as bytes.
pub fn encode(g: &Geometry) -> Vec<u8> {
    let mut w = Writer(MAGIC.to_vec());
    w.geometry(g);
    w.0
}

/// A geometry from [`encode`]'s bytes; corrupt or truncated bytes are an
/// error, never a panic.
pub fn decode(bytes: &[u8]) -> Result<Geometry, String> {
    let version = match bytes.get(..4) {
        Some(m) if m == MAGIC.as_slice() => 2,
        Some(m) if m == MAGIC_V1.as_slice() => 1,
        _ => return Err("not a geometry bake".into()),
    };
    let mut r = Reader {
        b: bytes,
        at: 4,
        version,
    };
    let g = r.geometry(0)?;
    if r.at != bytes.len() {
        return Err("bytes left over after the geometry".into());
    }
    Ok(g)
}

/// A simulation baked frame by frame, for playback.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BakedFrames {
    /// The time step the frames were baked at.
    pub dt: f32,
    pub frames: Vec<Geometry>,
}

impl BakedFrames {
    /// Frame `i`, held at the last one past the end.
    pub fn frame(&self, i: usize) -> Option<&Geometry> {
        self.frames.get(i.min(self.frames.len().checked_sub(1)?))
    }

    /// The frame at `time` seconds.
    pub fn at_time(&self, time: f32) -> Option<&Geometry> {
        self.frame((time / self.dt.max(1e-9)).floor().max(0.0) as usize)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(FRAMES_MAGIC.to_vec());
        w.f32(self.dt);
        w.len(self.frames.len());
        for f in &self.frames {
            let bytes = encode(f);
            w.len(bytes.len());
            w.0.extend_from_slice(&bytes);
        }
        w.0
    }

    pub fn decode(bytes: &[u8]) -> Result<BakedFrames, String> {
        if bytes.get(..4) != Some(FRAMES_MAGIC.as_slice()) {
            return Err("not a simulation bake".into());
        }
        let mut r = Reader {
            b: bytes,
            at: 4,
            version: 2,
        };
        let dt = r.f32()?;
        let n = r.len(4)?;
        let mut frames = Vec::with_capacity(n);
        for _ in 0..n {
            let len = r.len(1)?;
            frames.push(decode(r.take(len)?)?);
        }
        Ok(BakedFrames { dt, frames })
    }
}

impl super::tree::Simulator {
    /// `frames` steps of `dt` baked: every frame's result kept, for
    /// playback without simulating again.
    pub fn bake(&mut self, frames: usize, dt: f32) -> Result<BakedFrames, String> {
        let mut out = BakedFrames {
            dt,
            frames: Vec::with_capacity(frames),
        };
        for _ in 0..frames {
            out.frames.push(self.step(dt)?);
        }
        Ok(out)
    }
}
