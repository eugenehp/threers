//! Writing an archive: the Ogawa container from the leaves up, and the
//! objects and properties Alembic's schemas expect in it.
//!
//! Everything is written a sample a frame against one steady time sampling;
//! a property whose samples are all the same keeps one, and one that
//! settles keeps only those that change, as Alembic's own writer does.

use std::collections::HashMap;

use super::{CurveBasis, CurveType, Curves, Pod, Points, PolyMesh, XformOp};
use crate::math::Matrix4;

/// What an object holds, a sample a frame. One sample alone holds still.
#[derive(Debug, Clone, PartialEq)]
pub enum OutShape {
    Mesh(Vec<PolyMesh>),
    Curves(Vec<Curves>),
    Points(Vec<Points>),
}

/// A transform, what it holds, and what is under it.
///
/// Written as Alembic's applications write one: an `Xform` called `name`,
/// with the shape under it as an object of the shape's own name (`name`
/// with `Shape` after it where the shape has none).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OutObject {
    pub name: String,
    /// The operations that make its transform, a list a frame; one list
    /// alone holds still, and none is no transform at all. Every frame's
    /// list must be of the same operations in the same order.
    pub transform: Vec<Vec<XformOp>>,
    /// Whether its parent's transform applies above it.
    pub inherits: bool,
    pub shape: Option<OutShape>,
    pub children: Vec<OutObject>,
}

impl OutObject {
    /// An object that does not move, holding nothing.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            inherits: true,
            ..Self::default()
        }
    }

    /// Where it is: one matrix, or one a frame.
    pub fn with_matrices(mut self, matrices: &[Matrix4]) -> Self {
        self.transform = matrices.iter().map(|m| vec![XformOp::from(*m)]).collect();
        self
    }

    /// Where it is, as operations: one list, or one a frame.
    pub fn with_ops(mut self, frames: Vec<Vec<XformOp>>) -> Self {
        self.transform = frames;
        self
    }

    pub fn with_shape(mut self, shape: OutShape) -> Self {
        self.shape = Some(shape);
        self
    }

    pub fn with_child(mut self, child: OutObject) -> Self {
        self.children.push(child);
        self
    }
}

/// An archive to write.
#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveWriter {
    pub frames_per_second: f64,
    /// When the first sample is, in seconds.
    pub start_time: f64,
    /// The name of what wrote it, for the archive's metadata.
    pub application: String,
    pub objects: Vec<OutObject>,
}

impl ArchiveWriter {
    pub fn new(frames_per_second: f64) -> Self {
        Self {
            frames_per_second,
            start_time: 0.0,
            application: "threers".into(),
            objects: Vec::new(),
        }
    }

    pub fn with_object(mut self, object: OutObject) -> Self {
        self.objects.push(object);
        self
    }

    /// The archive's bytes. An error names an object whose frames do not
    /// agree on its transform's operations, or whose name another beside
    /// it has.
    pub fn write(&self) -> Result<Vec<u8>, String> {
        let mut out = Out::new();
        let children = self
            .objects
            .iter()
            .map(|o| xform_object(&mut out, o))
            .collect::<Result<Vec<_>, _>>()?;
        check_names(children.iter().map(|c| c.name.as_str()))?;
        let top = out.object(&[], &children);

        let fps = if self.frames_per_second > 0.0 {
            self.frames_per_second
        } else {
            24.0
        };
        let metadata = format!(
            "FramesPerTimeUnit={fps:.6};_ai_AlembicVersion=Alembic 1.8.3 (threers);_ai_Application={}",
            self.application.replace([';', '='], " ")
        );
        // Two time samplings: the one that holds still, and a frame each
        // `1 / fps` from the start. Each says the most samples on it.
        let mut times = Vec::new();
        for (max, per_cycle, start) in [
            (1u32, 1.0, 0.0),
            (out.most_samples.max(1), 1.0 / fps, self.start_time),
        ] {
            times.extend_from_slice(&max.to_le_bytes());
            times.extend_from_slice(&f64::to_le_bytes(per_cycle));
            times.extend_from_slice(&1u32.to_le_bytes());
            times.extend_from_slice(&f64::to_le_bytes(start));
        }
        let root = [
            out.data(&0i32.to_le_bytes()),
            // The library version a reader is told wrote it: 1.8.3.
            out.data(&10803i32.to_le_bytes()),
            top,
            out.data(metadata.as_bytes()),
            out.data(&times),
            // No indexed metadata: every header carries its own.
            out.data(&[]),
        ];
        let at = out.group(&root);
        out.buf[8..16].copy_from_slice(&at.to_le_bytes());
        Ok(out.buf)
    }
}

fn check_names<'n>(names: impl Iterator<Item = &'n str>) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for n in names {
        if n.is_empty() || n.contains('/') {
            return Err(format!("object name {n:?}: empty, or has a slash"));
        }
        if !seen.insert(n) {
            return Err(format!("two objects called {n:?} side by side"));
        }
    }
    Ok(())
}

const DATA: u64 = 1 << 63;

/// A written object: its name, metadata, and where its group is.
struct Written {
    name: String,
    metadata: String,
    at: u64,
}

/// A property to write.
enum Prop {
    Compound {
        name: &'static str,
        metadata: String,
        props: Vec<Prop>,
    },
    /// `samples` are each a value's (scalar) or all the values' (array)
    /// bytes, a frame each.
    Samples {
        name: &'static str,
        metadata: String,
        array: bool,
        pod: Pod,
        extent: u8,
        samples: Vec<Vec<u8>>,
    },
}

fn scalar(name: &'static str, metadata: &str, pod: Pod, extent: u8, samples: Vec<Vec<u8>>) -> Prop {
    Prop::Samples {
        name,
        metadata: metadata.into(),
        array: false,
        pod,
        extent,
        samples,
    }
}

fn array(name: &'static str, metadata: &str, pod: Pod, extent: u8, samples: Vec<Vec<u8>>) -> Prop {
    Prop::Samples {
        name,
        metadata: metadata.into(),
        array: true,
        pod,
        extent,
        samples,
    }
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn i32s(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn f64s(v: &[f64]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The box round points, as the six doubles of a `.selfBnds` sample.
fn bounds(points: &[f32]) -> Vec<u8> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in points.as_chunks::<3>().0 {
        for c in 0..3 {
            lo[c] = lo[c].min(p[c] as f64);
            hi[c] = hi[c].max(p[c] as f64);
        }
    }
    if points.len() < 3 {
        (lo, hi) = ([0.0; 3], [0.0; 3]);
    }
    f64s(&[lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]])
}

/// A geometry parameter's metadata.
fn param_meta(scope: &str, extent: usize, interpretation: &str) -> String {
    let meaning = if interpretation.is_empty() {
        String::new()
    } else {
        format!("interpretation={interpretation};")
    };
    format!(
        "arrayExtent=1;geoScope={scope};{meaning}isGeomParam=true;podExtent={extent};podName=float32_t"
    )
}

const GEOM_BASE: &str = "schemaBaseType=AbcGeom_GeomBase_v1";

/// The `.geom` compound of a shape and the schema its object names.
fn shape_props(shape: &OutShape) -> (&'static str, Vec<Prop>) {
    // What every sample of `f` gives, keeping a property out when no sample
    // has any of it.
    fn each<T>(samples: &[T], f: impl Fn(&T) -> Vec<u8>) -> Option<Vec<Vec<u8>>> {
        let all: Vec<Vec<u8>> = samples.iter().map(f).collect();
        all.iter().any(|s| !s.is_empty()).then_some(all)
    }
    let mut props = Vec::new();
    match shape {
        OutShape::Mesh(samples) => {
            let schema = if samples.iter().any(|m| m.subdivision) {
                "AbcGeom_SubD_v1"
            } else {
                "AbcGeom_PolyMesh_v1"
            };
            props.push(scalar(
                ".selfBnds",
                "interpretation=box",
                Pod::F64,
                6,
                samples.iter().map(|m| bounds(&m.points)).collect(),
            ));
            props.push(array(
                "P",
                "geoScope=vtx;interpretation=point",
                Pod::F32,
                3,
                samples.iter().map(|m| f32s(&m.points)).collect(),
            ));
            props.push(array(
                ".faceIndices",
                "",
                Pod::I32,
                1,
                samples.iter().map(|m| i32s(&m.face_indices)).collect(),
            ));
            props.push(array(
                ".faceCounts",
                "",
                Pod::I32,
                1,
                samples.iter().map(|m| i32s(&m.face_counts)).collect(),
            ));
            if let Some(uv) = each(samples, |m| f32s(&m.uvs)) {
                props.push(array(
                    "uv",
                    &param_meta("fvr", 2, "vector"),
                    Pod::F32,
                    2,
                    uv,
                ));
            }
            if schema == "AbcGeom_PolyMesh_v1"
                && let Some(n) = each(samples, |m| f32s(&m.normals))
            {
                props.push(array("N", &param_meta("fvr", 3, "normal"), Pod::F32, 3, n));
            }
            if let Some(v) = each(samples, |m| f32s(&m.velocities)) {
                props.push(array(
                    ".velocities",
                    "geoScope=vtx;interpretation=vector",
                    Pod::F32,
                    3,
                    v,
                ));
            }
            (schema, props)
        }
        OutShape::Curves(samples) => {
            props.push(scalar(
                ".selfBnds",
                "interpretation=box",
                Pod::F64,
                6,
                samples.iter().map(|c| bounds(&c.points)).collect(),
            ));
            props.push(array(
                "P",
                "geoScope=vtx;interpretation=point",
                Pod::F32,
                3,
                samples.iter().map(|c| f32s(&c.points)).collect(),
            ));
            props.push(array(
                "nVertices",
                "",
                Pod::I32,
                1,
                samples.iter().map(|c| i32s(&c.counts)).collect(),
            ));
            let shape = |c: &Curves| {
                let basis = match c.basis {
                    CurveBasis::None => 0u8,
                    CurveBasis::Bezier => 1,
                    CurveBasis::BSpline => 2,
                    CurveBasis::CatmullRom => 3,
                    CurveBasis::Hermite => 4,
                    CurveBasis::Power => 5,
                };
                let kind = match c.kind {
                    CurveType::Cubic => 0u8,
                    CurveType::Linear => 1,
                    CurveType::VariableOrder => 2,
                };
                vec![kind, u8::from(c.periodic), basis, basis]
            };
            props.push(scalar(
                "curveBasisAndType",
                "",
                Pod::U8,
                4,
                samples.iter().map(shape).collect(),
            ));
            if let Some(w) = each(samples, |c| f32s(&c.widths)) {
                props.push(array("width", &param_meta("vtx", 1, ""), Pod::F32, 1, w));
            }
            if let Some(v) = each(samples, |c| f32s(&c.velocities)) {
                props.push(array(
                    ".velocities",
                    "geoScope=vtx;interpretation=vector",
                    Pod::F32,
                    3,
                    v,
                ));
            }
            if let Some(o) = each(samples, |c| c.orders.clone()) {
                props.push(array(".orders", "", Pod::U8, 1, o));
            }
            if let Some(k) = each(samples, |c| f32s(&c.knots)) {
                props.push(array(".knots", "", Pod::F32, 1, k));
            }
            ("AbcGeom_Curve_v2", props)
        }
        OutShape::Points(samples) => {
            props.push(scalar(
                ".selfBnds",
                "interpretation=box",
                Pod::F64,
                6,
                samples.iter().map(|p| bounds(&p.points)).collect(),
            ));
            props.push(array(
                "P",
                "geoScope=var;interpretation=point",
                Pod::F32,
                3,
                samples.iter().map(|p| f32s(&p.points)).collect(),
            ));
            // Every point has an id; without any given they are numbered.
            let ids = |p: &Points| -> Vec<u8> {
                let n = p.points.len() / 3;
                if p.ids.len() == n {
                    p.ids.iter().flat_map(|i| i.to_le_bytes()).collect()
                } else {
                    (0..n as u64).flat_map(|i| i.to_le_bytes()).collect()
                }
            };
            props.push(array(
                ".pointIds",
                "",
                Pod::U64,
                1,
                samples.iter().map(ids).collect(),
            ));
            if let Some(v) = each(samples, |p| f32s(&p.velocities)) {
                props.push(array(
                    ".velocities",
                    "geoScope=var;interpretation=vector",
                    Pod::F32,
                    3,
                    v,
                ));
            }
            if let Some(w) = each(samples, |p| f32s(&p.widths)) {
                props.push(array(".widths", &param_meta("var", 1, ""), Pod::F32, 1, w));
            }
            ("AbcGeom_Points_v1", props)
        }
    }
}

/// An `Xform` object, its shape and its children, written; what its parent
/// needs to name it.
fn xform_object(out: &mut Out, object: &OutObject) -> Result<Written, String> {
    let mut children = Vec::new();
    if let Some(shape) = &object.shape {
        let given = match shape {
            OutShape::Mesh(s) => s.first().map(|m| m.name.clone()),
            OutShape::Curves(s) => s.first().map(|c| c.name.clone()),
            OutShape::Points(s) => s.first().map(|p| p.name.clone()),
        };
        let Some(given) = given else {
            return Err(format!("{}: a shape with no samples", object.name));
        };
        let name = if given.is_empty() {
            format!("{}Shape", object.name)
        } else {
            given
        };
        let (schema, props) = shape_props(shape);
        let geom = Prop::Compound {
            name: ".geom",
            metadata: format!("schema={schema};{GEOM_BASE}"),
            props,
        };
        children.push(Written {
            name,
            metadata: format!("schema={schema};{GEOM_BASE};schemaObjTitle={schema}:.geom"),
            at: out.object(&[geom], &[]),
        });
    }
    for child in &object.children {
        children.push(xform_object(out, child)?);
    }
    check_names(children.iter().map(|c| c.name.as_str()))?;

    // The transform: which operations (once), and their numbers a frame.
    let mut props = vec![scalar(
        ".inherits",
        "",
        Pod::Bool,
        1,
        vec![vec![u8::from(object.inherits)]],
    )];
    if let Some(first) = object.transform.first() {
        let codes: Vec<u8> = first.iter().map(|op| op.code().0 << 4).collect();
        let mut frames = Vec::with_capacity(object.transform.len());
        for ops in &object.transform {
            if ops.len() != first.len() || ops.iter().zip(first).any(|(a, b)| a.code() != b.code())
            {
                return Err(format!(
                    "{}: its frames are not all of the same operations",
                    object.name
                ));
            }
            frames.push(ops.iter().flat_map(XformOp::values).collect::<Vec<f64>>());
        }
        let channels = frames[0].len();
        if channels > 255 {
            return Err(format!(
                "{}: over 255 numbers in its transform",
                object.name
            ));
        }
        if channels > 0 {
            // Which numbers ever change.
            let animated: Vec<u32> = (0..channels)
                .filter(|&c| frames.iter().any(|f| f[c] != frames[0][c]))
                .map(|c| c as u32)
                .collect();
            props.push(scalar(".ops", "", Pod::U8, codes.len() as u8, vec![codes]));
            props.push(scalar(
                ".vals",
                "",
                Pod::F64,
                channels as u8,
                frames.iter().map(|f| f64s(f)).collect(),
            ));
            props.push(scalar(
                "isNotConstantIdentity",
                "",
                Pod::Bool,
                1,
                vec![vec![1]],
            ));
            props.push(array(
                ".animChans",
                "",
                Pod::U32,
                1,
                vec![animated.iter().flat_map(|c| c.to_le_bytes()).collect()],
            ));
        }
    }
    let xform = Prop::Compound {
        name: ".xform",
        metadata: "schema=AbcGeom_Xform_v3".into(),
        props,
    };
    Ok(Written {
        name: object.name.clone(),
        metadata: "schema=AbcGeom_Xform_v3;schemaObjTitle=AbcGeom_Xform_v3:.xform".into(),
        at: out.object(&[xform], &children),
    })
}

/// The file as it grows: children before the groups that point at them.
struct Out {
    buf: Vec<u8>,
    /// Data blocks already written, by their bytes: a sample that repeats is
    /// stored once.
    written: HashMap<Vec<u8>, u64>,
    /// The most samples any property has.
    most_samples: u32,
}

impl Out {
    fn new() -> Self {
        // "Ogawa", the byte that says the file was finished, the version,
        // and room for where the root group is.
        let mut buf = b"Ogawa\xff\x00\x01".to_vec();
        buf.extend_from_slice(&[0; 8]);
        Self {
            buf,
            written: HashMap::new(),
            most_samples: 0,
        }
    }

    /// A data block, as a reference to it.
    fn data(&mut self, bytes: &[u8]) -> u64 {
        if bytes.is_empty() {
            return DATA;
        }
        if let Some(&at) = self.written.get(bytes) {
            return at;
        }
        let at = self.buf.len() as u64 | DATA;
        self.buf
            .extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.buf.extend_from_slice(bytes);
        self.written.insert(bytes.to_vec(), at);
        at
    }

    /// A group of references, as a reference to it.
    fn group(&mut self, children: &[u64]) -> u64 {
        if children.is_empty() {
            return 0;
        }
        let at = self.buf.len() as u64;
        self.buf
            .extend_from_slice(&(children.len() as u64).to_le_bytes());
        for c in children {
            self.buf.extend_from_slice(&c.to_le_bytes());
        }
        at
    }

    /// A sample: the key of its bytes, then the bytes.
    fn sample(&mut self, bytes: &[u8]) -> u64 {
        if bytes.is_empty() {
            return DATA;
        }
        let mut block = murmur3_x64_128(bytes).to_vec();
        block.extend_from_slice(bytes);
        self.data(&block)
    }

    /// A compound property's group: each property, then their headers.
    fn compound(&mut self, props: &[Prop]) -> u64 {
        let mut children = Vec::with_capacity(props.len() + 1);
        let mut headers = Vec::new();
        for p in props {
            match p {
                Prop::Compound {
                    name,
                    metadata,
                    props,
                } => {
                    children.push(self.compound(props));
                    header(&mut headers, 0, &[], name, metadata);
                }
                Prop::Samples {
                    name,
                    metadata,
                    array,
                    pod,
                    extent,
                    samples,
                } => {
                    let n = samples.len() as u32;
                    self.most_samples = self.most_samples.max(n);
                    // The first sample that is not the first again, and the
                    // last that is not the one before it: only sample zero
                    // and those between are kept.
                    let changed = |i: usize| samples[i] != samples[i - 1];
                    let first = (1..samples.len()).find(|&i| changed(i));
                    let last = (1..samples.len()).rev().find(|&i| changed(i));
                    let (first, last) = match (first, last) {
                        (Some(a), Some(b)) => (a as u32, b as u32),
                        _ => (0, 0),
                    };
                    let kept: Vec<usize> = if first == 0 {
                        vec![0]
                    } else {
                        std::iter::once(0)
                            .chain(first as usize..=last as usize)
                            .collect()
                    };
                    let mut refs = Vec::new();
                    for i in kept {
                        refs.push(self.sample(&samples[i]));
                        if *array {
                            // Dimensions: none written, a list's length
                            // being what its bytes come to.
                            refs.push(DATA);
                        }
                    }
                    children.push(self.group(&refs));
                    let mut info = if *array { 2u32 } else { 1 };
                    info |= pod.code() << 4;
                    info |= u32::from(*extent) << 12;
                    let mut numbers = vec![n];
                    if (first, last) == (0, 0) {
                        info |= 0x800;
                    } else if first != 1 || last != n - 1 {
                        info |= 0x200;
                        numbers.extend([first, last]);
                    }
                    // Anything with more than one sample is a frame each on
                    // the second time sampling.
                    if n > 1 {
                        info |= 0x100;
                        numbers.push(1);
                    }
                    // Every sample of an array here is of one size or the
                    // list is said not to be.
                    if *array && samples.iter().all(|s| s.len() == samples[0].len()) {
                        info |= 0x400;
                    }
                    header(&mut headers, info, &numbers, name, metadata);
                }
            }
        }
        children.push(self.data(&headers));
        // A compound with nothing in it is still a group, of its (empty)
        // headers.
        self.group(&children)
    }

    /// An object's group: its properties, its children, and their names.
    fn object(&mut self, props: &[Prop], children: &[Written]) -> u64 {
        let mut refs = vec![self.compound(props)];
        let mut headers = Vec::new();
        for c in children {
            refs.push(c.at);
            headers.extend_from_slice(&(c.name.len() as u32).to_le_bytes());
            headers.extend_from_slice(c.name.as_bytes());
            if c.metadata.is_empty() {
                headers.push(0);
            } else {
                headers.push(0xff);
                headers.extend_from_slice(&(c.metadata.len() as u32).to_le_bytes());
                headers.extend_from_slice(c.metadata.as_bytes());
            }
        }
        // Two hashes end the block: of the properties and of the children.
        // Nothing reads them to read the file; they tell two objects apart
        // without reading either.
        let hash = murmur3_x64_128(&headers);
        let own = murmur3_x64_128(
            &refs
                .iter()
                .flat_map(|r| r.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        headers.extend_from_slice(&own);
        headers.extend_from_slice(&hash);
        // Never shared with another object's: two with no children would
        // otherwise be one block, which is right, but keep them apart so an
        // object is its own.
        let at = self.buf.len() as u64 | DATA;
        self.buf
            .extend_from_slice(&(headers.len() as u64).to_le_bytes());
        self.buf.extend_from_slice(&headers);
        refs.push(at);
        self.group(&refs)
    }
}

/// One property header: the packed word, the numbers its flags call for,
/// the name and the metadata, each integer as wide as the largest needs.
fn header(out: &mut Vec<u8>, info: u32, numbers: &[u32], name: &str, metadata: &str) {
    let most = numbers
        .iter()
        .copied()
        .chain([name.len() as u32, metadata.len() as u32])
        .max()
        .unwrap_or(0);
    let hint = match most {
        0..=0xff => 0u32,
        0x100..=0xffff => 1,
        _ => 2,
    };
    let put = |out: &mut Vec<u8>, v: u32| match hint {
        0 => out.push(v as u8),
        1 => out.extend_from_slice(&(v as u16).to_le_bytes()),
        _ => out.extend_from_slice(&v.to_le_bytes()),
    };
    // Metadata inline (index 0xff), or index 0 for none.
    let index = if metadata.is_empty() { 0u32 } else { 0xff };
    out.extend_from_slice(&(info | hint << 2 | index << 20).to_le_bytes());
    for &n in numbers {
        put(out, n);
    }
    put(out, name.len() as u32);
    out.extend_from_slice(name.as_bytes());
    if !metadata.is_empty() {
        put(out, metadata.len() as u32);
        out.extend_from_slice(metadata.as_bytes());
    }
}

/// MurmurHash3's 128-bit x64 form, seed 0: the key Alembic puts before each
/// sample.
fn murmur3_x64_128(data: &[u8]) -> [u8; 16] {
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;
    let mix = |mut k: u64| {
        k ^= k >> 33;
        k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
        k ^= k >> 33;
        k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        k ^ (k >> 33)
    };
    let (mut h1, mut h2) = (0u64, 0u64);
    let (blocks, tail) = data.as_chunks::<16>();
    for b in blocks {
        let k1 = u64::from_le_bytes(b[..8].try_into().unwrap());
        let k2 = u64::from_le_bytes(b[8..].try_into().unwrap());
        h1 ^= k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 = h1
            .rotate_left(27)
            .wrapping_add(h2)
            .wrapping_mul(5)
            .wrapping_add(0x52dc_e729);
        h2 ^= k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 = h2
            .rotate_left(31)
            .wrapping_add(h1)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5ab5);
    }
    let mut pad = [0u8; 16];
    pad[..tail.len()].copy_from_slice(tail);
    let k1 = u64::from_le_bytes(pad[..8].try_into().unwrap());
    let k2 = u64::from_le_bytes(pad[8..].try_into().unwrap());
    if tail.len() > 8 {
        h2 ^= k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
    }
    if !tail.is_empty() {
        h1 ^= k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
    }
    h1 ^= data.len() as u64;
    h2 ^= data.len() as u64;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = mix(h1);
    h2 = mix(h2);
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&h1.to_le_bytes());
    out[8..].copy_from_slice(&h2.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference implementation's values.
    #[test]
    fn murmur3_matches_the_reference() {
        let hex = |d: &[u8]| {
            let h = murmur3_x64_128(d);
            let (a, b) = (
                u64::from_le_bytes(h[..8].try_into().unwrap()),
                u64::from_le_bytes(h[8..].try_into().unwrap()),
            );
            format!("{a:016x}{b:016x}")
        };
        assert_eq!(hex(b""), "00000000000000000000000000000000");
        assert_eq!(hex(b"hello"), "cbd8a7b341bd9b025b1e906a48ae1d19");
        assert_eq!(
            hex(b"The quick brown fox jumps over the lazy dog"),
            "e34bbc7bbc071b6c7a433ca9c49a9347"
        );
    }
}
