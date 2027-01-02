//! openNURBS's archive: a header, then a tree of chunks, each a type code
//! and a length. Whatever is not known, or goes wrong inside a chunk, ends
//! with it: the next is where the length says.

use super::brep::{RhinoBrep, RhinoEdge, RhinoFace, RhinoLoop, RhinoTrim};
use super::shape::{spline, RhinoCurve, RhinoSurface};
use super::{
    fail, RhinoBlock, RhinoError, RhinoFile, RhinoGeometry, RhinoHatch, RhinoId, RhinoLayer,
    RhinoMaterial, RhinoNote, RhinoObject, RhinoSubD, Written,
};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::loaders::deflate::inflate_zlib;
use crate::math::{Color, Matrix4};
use crate::nurbs::{v3, NurbsCurve, V3, V4};
use std::collections::BTreeMap;

type Read<T> = Result<T, RhinoError>;

const SHORT: u32 = 0x8000_0000;
const CRC: u32 = 0x8000;
const MATERIALS: u32 = 0x1000_0010;
const LAYERS: u32 = 0x1000_0011;
const OBJECTS: u32 = 0x1000_0013;
const SETTINGS: u32 = 0x1000_0015;
const BLOCKS: u32 = 0x1000_0021;
const MATERIAL: u32 = 0x2000_8040;
const LAYER: u32 = 0x2000_8050;
const OBJECT: u32 = 0x2000_8070;
const BLOCK: u32 = 0x2000_8076;
const PATTERNS: u32 = 0x1000_0022;
const PATTERN: u32 = 0x2000_8077;
const UNITS: u32 = 0x2000_8031;
const ATTRIBUTES: u32 = 0x0200_8072;
const CLASS: u32 = 0x0002_7ffa;
const CLASS_ID: u32 = 0x0002_fffb;
const CLASS_DATA: u32 = 0x0002_fffc;

/// How deep one curve may hold another.
const DEEPEST: u32 = 16;

/// A class id as it is stored, from how it is written.
const fn id(a: u32, b: u16, c: u16, d: [u8; 8]) -> RhinoId {
    let (a, b, c) = (a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes());
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6],
        d[7],
    ]
}

/// The tail most of the classes share.
const T: [u8; 8] = [0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22, 0xf0];
const POINT: RhinoId = id(
    0xc310_1a1d,
    0xf157,
    0x11d3,
    [0xbf, 0xe7, 0, 0x10, 0x83, 1, 0x22, 0xf0],
);
const CLOUD: RhinoId = id(
    0x2488_f347,
    0xf8fa,
    0x11d3,
    [0xbf, 0xec, 0, 0x10, 0x83, 1, 0x22, 0xf0],
);
const LINE: RhinoId = id(0x4ed7_d4db, 0xe947, 0x11d3, T);
const ARC: RhinoId = id(
    0xcf33_be2a,
    0x09b4,
    0x11d4,
    [0xbf, 0xfb, 0, 0x10, 0x83, 1, 0x22, 0xf0],
);
const POLYLINE: RhinoId = id(0x4ed7_d4e6, 0xe947, 0x11d3, T);
const POLYCURVE: RhinoId = id(0x4ed7_d4e0, 0xe947, 0x11d3, T);
const NURBS_CURVE: RhinoId = id(0x4ed7_d4dd, 0xe947, 0x11d3, T);
const NURBS_SURFACE: RhinoId = id(0x4ed7_d4de, 0xe947, 0x11d3, T);
const PLANE: RhinoId = id(0x4ed7_d4df, 0xe947, 0x11d3, T);
const REVOLUTION: RhinoId = id(
    0xa162_20d3,
    0x163b,
    0x11d4,
    [0x80, 0, 0, 0x10, 0x83, 1, 0x22, 0xf0],
);
const SUM: RhinoId = id(
    0xc4cd_5359,
    0x446d,
    0x4690,
    [0x9f, 0xf5, 0x29, 0x05, 0x97, 0x32, 0x47, 0x2b],
);
const BREP: RhinoId = id(
    0x60b5_dbc5,
    0xe660,
    0x11d3,
    [0xbf, 0xe4, 0, 0x10, 0x83, 1, 0x22, 0xf0],
);
const MESH: RhinoId = id(0x4ed7_d4e4, 0xe947, 0x11d3, T);
const EXTRUSION: RhinoId = id(
    0x36f5_3175,
    0x72b8,
    0x4d47,
    [0xbf, 0x1f, 0xb4, 0xe6, 0xfc, 0x24, 0xf4, 0xb9],
);
const REFERENCE: RhinoId = id(
    0xf9cf_b638,
    0xb9d4,
    0x4340,
    [0x87, 0xe3, 0xc5, 0x6e, 0x78, 0x65, 0xd9, 0x6a],
);
const SUBD: RhinoId = id(
    0xf09b_a4d9,
    0x455b,
    0x42c3,
    [0xba, 0x3b, 0xe6, 0xcc, 0xac, 0xef, 0x85, 0x3b],
);

/// The two ways that most of the rest of them are written.
const fn note(a: u32, b: u16, c: u16, d: u64) -> RhinoId {
    id(a, b, c, d.to_be_bytes())
}
const DOT: RhinoId = note(0x7419_8302, 0xcdf4, 0x4f95, 0x9609_6d68_4f22_ab37);
const DOT_2: RhinoId = note(0x8bd9_4e19, 0x59e1, 0x11d4, 0x8018_0010_8301_22f0);
const HATCH: RhinoId = note(0x0559_733b, 0x5332, 0x49d1, 0xa936_0532_ac76_ade5);
/// Text, leaders and dimensions as they are since version 6.
const NOTES: [(RhinoId, Written); 7] = [
    (
        note(0x5737_6349, 0x62a9, 0x4a16, 0xb411_a46b_cd54_4790),
        Written::Text,
    ),
    (
        note(0x945b_f594, 0x6ff9, 0x4f5c, 0xbfc0_b3af_528f_29d2),
        Written::Leader,
    ),
    (
        note(0xe550_882b, 0xf44d, 0x4154, 0xa1ef_6e50_cbbb_f543),
        Written::Linear,
    ),
    (
        note(0xd417_786b, 0xf6cd, 0x4f12, 0x9e1f_063f_414d_beb6),
        Written::Angular,
    ),
    (
        note(0xfc74_9c2f, 0x4c00, 0x41fd, 0x9840_26d9_4f04_7ad3),
        Written::Radial,
    ),
    (
        note(0x0312_4828, 0x4c9b, 0x4d28, 0x9a82_664d_dde7_a14f),
        Written::Ordinate,
    ),
    (
        note(0xd467_67ba, 0x7e8f, 0x4d9d, 0x9a92_6605_0219_a5b9),
        Written::Center,
    ),
];
/// And as they were before.
const NOTES_5: [(RhinoId, Written); 6] = [
    (
        note(0x46f7_5541, 0xf46b, 0x48be, 0xaa7e_b353_bbe0_68a7),
        Written::Text,
    ),
    (
        note(0x1492_2b7a, 0x5b65, 0x4f11, 0x8345_d415_a963_7129),
        Written::Leader,
    ),
    (
        note(0xbd57_f33b, 0xa1b2, 0x46e9, 0x9c6e_af09_d30f_fdde),
        Written::Linear,
    ),
    (
        note(0x841b_c40b, 0xa971, 0x4a8e, 0x94e5_bba2_6d67_348e),
        Written::Angular,
    ),
    (
        note(0xb2b6_83fc, 0x7964, 0x4e96, 0xb1f9_9b35_6a76_b08b),
        Written::Radial,
    ),
    (
        note(0xc828_8d69, 0x5bd8, 0x4f50, 0x9baf_525a_0086_b0c3),
        Written::Ordinate,
    ),
];

/// Rhino's own names for the same classes, which the files it saves have:
/// what openNURBS calls them now.
fn known_as(class: RhinoId) -> RhinoId {
    const D: [u8; 8] = [0xbf, 0xfe, 0, 0x10, 0x83, 1, 0x22, 0xf0];
    const E: [u8; 8] = [0x80, 0x0e, 0, 0x10, 0x83, 1, 0x22, 0xf0];
    const ALSO: [(RhinoId, RhinoId); 8] = [
        (id(0x5eaf_1119, 0x0b51, 0x11d4, D), NURBS_CURVE),
        (id(0x4760_c817, 0x0be3, 0x11d4, D), NURBS_SURFACE),
        (
            id(
                0xef63_8317,
                0x154b,
                0x11d4,
                [0x80, 0, 0, 0x10, 0x83, 1, 0x22, 0xf0],
            ),
            POLYCURVE,
        ),
        (
            id(
                0x0a84_01b6,
                0x4d34,
                0x4b99,
                [0x86, 0x15, 0x1b, 0x4e, 0x72, 0x3d, 0xc4, 0xe5],
            ),
            REVOLUTION,
        ),
        (
            id(
                0x665f_6331,
                0x2a66,
                0x4cce,
                [0x81, 0xd0, 0xb5, 0xee, 0xbd, 0x9b, 0x54, 0x17],
            ),
            SUM,
        ),
        (
            id(
                0xf06f_c243,
                0xa32a,
                0x4608,
                [0x9d, 0xd8, 0xa7, 0xd2, 0xc4, 0xce, 0x2a, 0x36],
            ),
            BREP,
        ),
        (id(0x0705_fdef, 0x3e2a, 0x11d4, E), BREP),
        (id(0x2d4c_fedb, 0x3e2a, 0x11d4, E), BREP),
    ];
    let found = ALSO.iter().find(|a| a.0 == class);
    found.map_or(class, |a| a.1)
}

/// Bytes, read from the front.
#[derive(Clone, Copy)]
struct Bytes<'a> {
    b: &'a [u8],
    /// Whether lengths are 8 bytes, as they are from version 5.
    wide: bool,
}

struct Chunk<'a> {
    code: u32,
    body: Bytes<'a>,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Read<&'a [u8]> {
        if n > self.b.len() {
            return fail("a record ends too soon");
        }
        let (a, b) = self.b.split_at(n);
        self.b = b;
        Ok(a)
    }

    fn array<const N: usize>(&mut self) -> Read<[u8; N]> {
        let mut a = [0; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    fn u8(&mut self) -> Read<u8> {
        Ok(self.array::<1>()?[0])
    }
    fn i32(&mut self) -> Read<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Read<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn f64(&mut self) -> Read<f64> {
        let x = f64::from_le_bytes(self.array()?);
        if !x.is_finite() {
            return fail("a number that is not finite");
        }
        Ok(x)
    }
    fn point(&mut self) -> Read<V3> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }
    fn span(&mut self) -> Read<(f64, f64)> {
        Ok((self.f64()?, self.f64()?))
    }
    /// A parameter span, which must rise.
    fn domain(&mut self) -> Read<(f64, f64)> {
        let d = self.span()?;
        if d.0 >= d.1 {
            return fail("an empty domain");
        }
        Ok(d)
    }

    /// How many records of at least `each` bytes follow.
    fn count(&mut self, each: usize) -> Read<usize> {
        let n = self.i32()?;
        if n < 0 || n as usize > self.b.len() / each.max(1) {
            return fail("a count of more than there is");
        }
        Ok(n as usize)
    }

    fn doubles(&mut self) -> Read<Vec<f64>> {
        let n = self.count(8)?;
        (0..n).map(|_| self.f64()).collect()
    }

    fn points(&mut self) -> Read<Vec<V3>> {
        let n = self.count(24)?;
        (0..n).map(|_| self.point()).collect()
    }

    /// Indices, −1 being none.
    fn index(&mut self) -> Read<Option<usize>> {
        Ok(usize::try_from(self.i32()?).ok())
    }

    fn indices(&mut self) -> Read<Vec<usize>> {
        let n = self.count(4)?;
        (0..n)
            .map(|_| self.index()?.ok_or(RhinoError("a negative index".into())))
            .collect()
    }

    fn text(&mut self) -> Read<String> {
        let n = self.count(2)?;
        let units: Vec<u16> = self
            .take(2 * n)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&u| u != 0)
            .collect();
        Ok(String::from_utf16_lossy(&units))
    }

    /// Red, green, blue; openNURBS's fourth is how clear it is.
    fn color(&mut self) -> Read<[u8; 3]> {
        let [r, g, b, _] = self.array()?;
        Ok([r, g, b])
    }

    fn chunk(&mut self) -> Read<Chunk<'a>> {
        let code = self.u32()?;
        let value = if self.wide {
            i64::from_le_bytes(self.array()?)
        } else {
            self.i32()? as i64
        };
        let mut body = Bytes { b: &[], ..*self };
        if code & SHORT == 0 {
            let n = usize::try_from(value).map_err(|_| RhinoError("a negative length".into()))?;
            body.b = self.take(n)?;
            // The checksum at its end is not looked at.
            if code & CRC != 0 {
                body.b = &body.b[..n.saturating_sub(4)];
            }
        }
        Ok(Chunk { code, body })
    }

    /// The body of a chunk that must be next, with its version.
    fn versioned(&mut self) -> Read<(i32, Bytes<'a>)> {
        let c = self.chunk()?;
        if c.code & !0xff != 0x4000_8000 {
            return fail("a part is not where it should be");
        }
        let mut body = c.body;
        let (major, minor) = (body.i32()?, body.i32()?);
        if major != 1 {
            return fail("a part of a later version");
        }
        Ok((minor, body))
    }

    /// Every chunk until there are no more whole ones.
    fn chunks(mut self) -> impl Iterator<Item = Chunk<'a>> {
        std::iter::from_fn(move || self.chunk().ok())
    }

    /// An object: its class and its data.
    fn object(&mut self) -> Read<(RhinoId, Bytes<'a>)> {
        let c = self.chunk()?;
        if c.code != CLASS {
            return fail("an object is not where it should be");
        }
        let (mut class, mut data) = (None, None);
        for c in c.body.chunks() {
            match c.code {
                CLASS_ID => class = Some({ c.body }.array()?),
                CLASS_DATA => data = Some(c.body),
                _ => {}
            }
        }
        match (class, data) {
            (Some(c), Some(d)) => Ok((known_as(c), d)),
            _ => fail("an object without its data"),
        }
    }

    /// openNURBS's compressed buffer; empty where there is none.
    fn packed(&mut self) -> Read<Vec<u8>> {
        let size = self.u32()? as usize;
        if size == 0 {
            return Ok(Vec::new());
        }
        self.u32()?;
        match self.u8()? {
            0 => Ok(self.take(size)?.to_vec()),
            1 => {
                // Deflate makes at most 1032 bytes of one.
                let packed = self.chunk()?.body.b;
                if size / 1040 > packed.len() {
                    return fail("a compressed part of an impossible size");
                }
                let out = inflate_zlib(packed)
                    .map_err(|e| RhinoError(format!("a compressed part: {e:?}")))?;
                if out.len() != size {
                    return fail("a compressed part of another size than it says");
                }
                Ok(out)
            }
            _ => fail("an unknown compression"),
        }
    }
}

fn metres(unit: i32) -> Option<f64> {
    Some(match unit {
        1 => 1e-6,
        2 => 1e-3,
        3 => 1e-2,
        4 => 1.0,
        5 => 1e3,
        6 => 2.54e-8,
        7 => 2.54e-5,
        8 => 0.0254,
        9 => 0.3048,
        10 => 1609.344,
        12 => 1e-10,
        13 => 1e-9,
        14 => 0.1,
        15 => 10.0,
        16 => 100.0,
        17 => 1e6,
        18 => 1e9,
        19 => 0.9144,
        20 => 0.0254 / 72.0,
        21 => 0.0254 / 6.0,
        22 => 1852.0,
        23 => 149_597_870_700.0,
        24 => 9.460_730_472_580_8e15,
        25 => 3.085_677_581_491_367e16,
        _ => return None,
    })
}

impl RhinoFile {
    /// Reads a file's bytes.
    pub fn parse(bytes: &[u8]) -> Result<RhinoFile, RhinoError> {
        let Some(rest) = bytes
            .strip_prefix(b"3D Geometry File Format ")
            .filter(|r| r.len() >= 8)
        else {
            return fail("this is not a Rhino file");
        };
        let stated = std::str::from_utf8(&rest[..8])
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(0);
        // From version 5 on it is ten times what it is called.
        let version = if stated >= 50 { stated / 10 } else { stated };
        if !(2..=8).contains(&version) {
            return fail(format!("a file of version {version}: 2 to 8 are read"));
        }
        let mut file = RhinoFile {
            version,
            ..RhinoFile::default()
        };
        let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
        let mut skip = |why: String| *skipped.entry(why).or_insert(0) += 1;
        let all = Bytes {
            b: &rest[8..],
            wide: stated >= 50,
        };
        // Tables name each other's records by place, so one that cannot be
        // read keeps its place.
        for table in all.chunks() {
            for mut record in table.body.chunks() {
                match (table.code, record.code) {
                    (SETTINGS, UNITS) => file.metres_per_unit = units(record.body).ok().flatten(),
                    (LAYERS, LAYER) => {
                        let l = record.body.object().and_then(|(_, d)| layer(d));
                        file.layers.push(l.unwrap_or_else(|e| {
                            skip(format!("a layer: {e}"));
                            RhinoLayer {
                                name: String::new(),
                                id: [0; 16],
                                parent: [0; 16],
                                color: [0; 3],
                                visible: true,
                                material: None,
                            }
                        }));
                    }
                    (MATERIALS, MATERIAL) => {
                        let m = record.body.object().and_then(|(_, d)| material(d));
                        file.materials.push(m.unwrap_or_else(|e| {
                            skip(format!("a material: {e}"));
                            RhinoMaterial {
                                name: String::new(),
                                diffuse: [255; 3],
                                transparency: 0.0,
                            }
                        }));
                    }
                    (BLOCKS, BLOCK) => match record.body.object().and_then(|(_, d)| block(d)) {
                        Ok(b) => file.blocks.push(b),
                        Err(e) => skip(format!("a block: {e}")),
                    },
                    (OBJECTS, OBJECT) => match object(record.body, version) {
                        Ok(o) => file.objects.push(o),
                        Err(e) => skip(e.0),
                    },
                    (PATTERNS, PATTERN) => {
                        let p = record.body.object().and_then(|(_, d)| pattern(d));
                        file.patterns.push(p.unwrap_or_default());
                    }
                    _ => {}
                }
            }
        }
        file.skipped = skipped.into_iter().collect();
        Ok(file)
    }
}

fn units(mut b: Bytes) -> Read<Option<f64>> {
    let version = b.i32()?;
    let unit = b.i32()?;
    if unit != 11 || version < 102 {
        return Ok(metres(unit));
    }
    b.take(24 + 8)?;
    Ok(Some(b.f64()?).filter(|m| *m > 0.0))
}

fn layer(mut b: Bytes) -> Read<RhinoLayer> {
    let minor = b.u8()? & 15;
    let mode = b.i32()?;
    b.take(8)?;
    let material = b.index()?;
    b.take(4)?;
    let color = b.color()?;
    // A line style no version uses.
    b.take(20)?;
    let mut l = RhinoLayer {
        name: b.text()?,
        id: [0; 16],
        parent: [0; 16],
        color,
        visible: mode != 1,
        material,
    };
    if minor >= 1 {
        l.visible = b.u8()? != 0;
    }
    if minor >= 5 {
        // Line type, plot colour and weight, locked.
        b.take(4 + 4 + 8 + 1)?;
        l.id = b.array()?;
    }
    if minor >= 6 {
        l.parent = b.array()?;
    }
    Ok(l)
}

/// What a named record of version 6 on begins with.
fn component(b: &mut Bytes) -> Read<String> {
    let (_, mut c) = b.versioned()?;
    let has = c.u32()?;
    if has & 1 != 0 {
        c.take(16)?;
    }
    if has & 2 != 0 {
        c.take(16)?;
    }
    if has & 4 != 0 {
        c.take(4)?;
    }
    if has & 8 != 0 {
        return c.text();
    }
    Ok(String::new())
}

fn material(mut b: Bytes) -> Read<RhinoMaterial> {
    if b.b.first().is_some_and(|v| v >> 4 == 1) {
        // Up to version 3: ambient, diffuse, two more colours and shine. The
        // name is a long way on, past the textures.
        b.take(1 + 4)?;
        let diffuse = b.color()?;
        b.take(8 + 8)?;
        return Ok(RhinoMaterial {
            name: String::new(),
            diffuse,
            transparency: b.f64()?.clamp(0.0, 1.0),
        });
    }
    // Version 6 on begins with a chunk at once, before it with a version.
    let old = b.b.first() == Some(&0x20);
    if old {
        b.u8()?;
    }
    let (_, mut b) = b.versioned()?;
    let name = if old {
        b.take(16 + 4)?;
        b.text()?
    } else {
        component(&mut b)?
    };
    // The plug-in it is from, then ambient.
    b.take(16 + 4)?;
    let diffuse = b.color()?;
    // Four more colours; refraction, reflectivity and shine.
    b.take(16 + 24)?;
    Ok(RhinoMaterial {
        name,
        diffuse,
        transparency: b.f64()?.clamp(0.0, 1.0),
    })
}

fn block(mut b: Bytes) -> Read<RhinoBlock> {
    let ids = |b: &mut Bytes| -> Read<Vec<RhinoId>> {
        let n = b.count(16)?;
        (0..n).map(|_| b.array()).collect()
    };
    if b.b.first() == Some(&0x00) {
        let (_, mut b) = b.versioned()?;
        // Its id, parent, place and name, each if the byte before says so.
        let mut c = b.chunk()?.body;
        c.take(8 + 1)?;
        let mut id = [0; 16];
        if c.u8()? != 0 {
            id = c.array()?;
        }
        if c.u8()? != 0 {
            c.take(16)?;
        }
        if c.u8()? != 0 {
            c.take(4)?;
        }
        let name = if c.u8()? != 0 {
            c.text()?
        } else {
            String::new()
        };
        // What kind, its units, three texts and a box.
        b.i32()?;
        b.chunk()?;
        for _ in 0..3 {
            b.text()?;
        }
        b.take(48)?;
        let objects = if b.u8()? != 0 {
            ids(&mut b)?
        } else {
            Vec::new()
        };
        return Ok(RhinoBlock { id, name, objects });
    }
    if b.u8()? >> 4 != 1 {
        return fail("of another version");
    }
    let id = b.array()?;
    let objects = ids(&mut b)?;
    let name = b.text()?;
    Ok(RhinoBlock { id, name, objects })
}

fn object(record: Bytes, version: u32) -> Read<RhinoObject> {
    let mut o = RhinoObject {
        id: [0; 16],
        name: String::new(),
        layer: None,
        color: None,
        material: None,
        visible: true,
        in_block: false,
        geometry: RhinoGeometry::Points(Vec::new()),
    };
    let mut found = false;
    let mut rest = record;
    while let Ok(c) = { rest }.chunk() {
        match c.code {
            CLASS => {
                let (class, data) = rest.object()?;
                o.geometry = geometry(class, data, version)?;
                found = true;
                continue;
            }
            // One that cannot be read leaves the object its shape.
            ATTRIBUTES => {
                let _ = attributes(c.body, &mut o);
            }
            _ => {}
        }
        rest.chunk()?;
    }
    if found {
        Ok(o)
    } else {
        fail("an object without a shape")
    }
}

fn attributes(mut b: Bytes, o: &mut RhinoObject) -> Read<()> {
    let version = b.u8()?;
    o.id = b.array()?;
    o.layer = b.index()?;
    let (mut material, mut material_from) = (None, 0);
    let (mut color, mut color_from) = (None, 0);
    let mut mode = 0;
    if version >> 4 == 1 {
        material = b.index()?;
        color = Some(b.color()?);
        b.take(20 + 4)?;
        mode = b.u8()?;
        color_from = b.u8()?;
        b.u8()?;
        material_from = b.u8()?;
        o.name = b.text()?;
    } else {
        // Whatever is not as it would be by default, by number, rising.
        loop {
            match b.u8()? {
                0 => break,
                1 => o.name = b.text()?,
                2 => {
                    b.text()?;
                }
                3 | 10 => {
                    b.take(4)?;
                }
                4 => material = b.index()?,
                5 => {
                    b.chunk()?;
                }
                6 => color = Some(b.color()?),
                7 => {
                    b.take(4)?;
                }
                8 => {
                    b.take(8)?;
                }
                9 | 14 | 15 | 17 => {
                    b.take(1)?;
                }
                11 => o.visible = b.u8()? != 0,
                12 => mode = b.u8()?,
                13 => color_from = b.u8()?,
                16 => material_from = b.u8()?,
                // Groups, spaces and what later versions add: nothing after
                // them is needed.
                _ => break,
            }
        }
    }
    o.visible &= mode & 15 != 1;
    o.in_block = mode & 15 == 3;
    o.color = color.filter(|_| color_from == 1);
    o.material = material.filter(|_| material_from == 1);
    Ok(())
}

fn geometry(class: RhinoId, mut b: Bytes, version: u32) -> Read<RhinoGeometry> {
    if let Some(c) = curve(class, b, 0)? {
        return Ok(RhinoGeometry::Curve(c));
    }
    if let Some(s) = surface(class, b)? {
        return Ok(RhinoGeometry::Surface(s));
    }
    Ok(match class {
        POINT => {
            b.u8()?;
            RhinoGeometry::Points(vec![b.point()?])
        }
        CLOUD => {
            b.u8()?;
            RhinoGeometry::Points(b.points()?)
        }
        BREP => RhinoGeometry::Brep(brep(b)?),
        MESH => RhinoGeometry::Mesh(mesh(b)?),
        EXTRUSION => RhinoGeometry::Brep(extrusion(b)?),
        REFERENCE => {
            b.u8()?;
            let block = b.array()?;
            let mut m = Matrix4::identity();
            for row in 0..4 {
                for column in 0..4 {
                    m.elements[column * 4 + row] = b.f64()? as f32;
                }
            }
            RhinoGeometry::Block {
                block,
                transform: m,
            }
        }
        SUBD => RhinoGeometry::SubD(subd(b, version)?),
        HATCH => RhinoGeometry::Hatch(hatch(b)?),
        DOT | DOT_2 => {
            b.u8()?;
            let at = b.point()?;
            if class == DOT {
                b.i32()?;
            }
            RhinoGeometry::Dot {
                at,
                text: b.text()?,
            }
        }
        _ if NOTES.iter().any(|n| n.0 == class) => {
            let of = NOTES.iter().find(|n| n.0 == class);
            RhinoGeometry::Note(written(b, of.map_or(Written::Text, |n| n.1))?)
        }
        _ if NOTES_5.iter().any(|n| n.0 == class) => {
            let of = NOTES_5.iter().find(|n| n.0 == class);
            RhinoGeometry::Note(written_5(b, of.map_or(Written::Text, |n| n.1))?)
        }
        _ => {
            // As ids are written.
            let hex = |r: &[usize]| -> String {
                r.iter().map(|&i| format!("{:02x}", class[i])).collect()
            };
            return fail(format!(
                "class {}-{}-{}-{}-{}",
                hex(&[3, 2, 1, 0]),
                hex(&[5, 4]),
                hex(&[7, 6]),
                hex(&[8, 9]),
                hex(&[10, 11, 12, 13, 14, 15])
            ));
        }
    })
}

/// Rhino leaves out a knot at either end, which no point depends on.
fn knots(b: &mut Bytes, order: usize, n: usize) -> Read<Vec<f64>> {
    let k = b.doubles()?;
    if k.len() != n + order - 2 {
        return fail("a spline with the wrong number of knots");
    }
    let mut out = vec![k[0]];
    out.extend(&k);
    out.push(k[k.len() - 1]);
    Ok(out)
}

/// Control points, `w` with them and in them.
fn control(b: &mut Bytes, dim: usize, rational: bool) -> Read<Vec<V4>> {
    let size = dim + rational as usize;
    let n = b.count(8 * size)?;
    (0..n)
        .map(|_| {
            let mut h = [0.0, 0.0, 0.0, 1.0];
            for k in h.iter_mut().take(dim) {
                *k = b.f64()?;
            }
            if rational {
                h[3] = b.f64()?;
            }
            Ok(h)
        })
        .collect()
}

fn shape(b: &mut Bytes) -> Read<(usize, bool)> {
    let (dim, rational) = (b.i32()?, b.i32()?);
    if !(1..=3).contains(&dim) {
        return fail("a spline neither flat nor in space");
    }
    Ok((dim as usize, rational != 0))
}

fn order(b: &mut Bytes) -> Read<usize> {
    let o = b.i32()?;
    if !(2..=64).contains(&o) {
        return fail("a spline of no usable degree");
    }
    Ok(o as usize)
}

/// A curve, or `None` where the class is no curve's.
fn curve(class: RhinoId, mut b: Bytes, depth: u32) -> Read<Option<RhinoCurve>> {
    let known = [LINE, ARC, POLYLINE, POLYCURVE, NURBS_CURVE];
    if !known.contains(&class) {
        return Ok(None);
    }
    b.u8()?;
    let made = match class {
        LINE => RhinoCurve::Line {
            from: b.point()?,
            to: b.point()?,
            domain: b.domain()?,
        },
        ARC => {
            let (center, x, y) = plane(&mut b)?;
            let radius = b.f64()?;
            b.take(72)?;
            let angle = b.span()?;
            if radius <= 0.0 {
                return fail("an arc of no radius");
            }
            RhinoCurve::Arc {
                center,
                x,
                y,
                radius,
                angle,
                domain: b.domain()?,
            }
        }
        POLYLINE => {
            let (points, params) = (b.points()?, b.doubles()?);
            if points.len() < 2 || points.len() != params.len() || !rising(&params) {
                return fail("a polyline without its parameters");
            }
            RhinoCurve::Polyline { points, params }
        }
        POLYCURVE => {
            if depth >= DEEPEST {
                return fail("curves within curves without end");
            }
            let n = b.count(1)?;
            b.take(8)?;
            // A box comes first, except in version 2.
            let mut plain = b;
            let params = match plain.doubles() {
                Ok(t) if t.len() == n + 1 => {
                    b = plain;
                    t
                }
                _ => {
                    b.take(48)?;
                    b.doubles()?
                }
            };
            if n == 0 || params.len() != n + 1 || !rising(&params) {
                return fail("a joined curve without its parameters");
            }
            let mut pieces = Vec::with_capacity(n);
            for _ in 0..n {
                let (class, data) = b.object()?;
                let Some(c) = curve(class, data, depth + 1)? else {
                    return fail("a joined curve of something else");
                };
                pieces.push(c);
            }
            RhinoCurve::Joined { pieces, params }
        }
        _ => {
            let (dim, rational) = shape(&mut b)?;
            let order = order(&mut b)?;
            let n = b.count(1)?;
            // Two unused numbers and a box.
            b.take(8 + 48)?;
            let knots = knots(&mut b, order, n)?;
            let cw = control(&mut b, dim, rational)?;
            RhinoCurve::Nurbs(
                NurbsCurve::from_homogeneous(order - 1, knots, cw)
                    .map_err(|e| RhinoError(format!("a spline: {e:?}")))?,
            )
        }
    };
    Ok(Some(made))
}

fn rising(t: &[f64]) -> bool {
    t.windows(2).all(|w| w[0] < w[1])
}

/// A frame: its origin and two ways. Its normal and equation follow.
fn plane(b: &mut Bytes) -> Read<(V3, V3, V3)> {
    let (o, x, y) = (b.point()?, b.point()?, b.point()?);
    b.take(24 + 32)?;
    Ok((o, x, y))
}

fn whole_curve(b: &mut Bytes) -> Read<RhinoCurve> {
    let (class, data) = b.object()?;
    curve(class, data, 0)?.ok_or(RhinoError("a curve of an unknown class".into()))
}

fn surface(class: RhinoId, mut b: Bytes) -> Read<Option<RhinoSurface>> {
    Ok(Some(match class {
        PLANE => {
            let minor = b.u8()? & 15;
            let (origin, x, y) = plane(&mut b)?;
            let domains = [b.domain()?, b.domain()?];
            let extents = if minor >= 1 {
                [b.domain()?, b.domain()?]
            } else {
                domains
            };
            RhinoSurface::Plane {
                origin,
                x,
                y,
                domains,
                extents,
            }
        }
        REVOLUTION => {
            let major = b.u8()? >> 4;
            let (from, to) = (b.point()?, b.point()?);
            let angle = b.domain()?;
            let turn = if major >= 2 { b.domain()? } else { angle };
            b.take(48)?;
            let swapped = b.i32()? != 0;
            if b.u8()? == 0 {
                return fail("a turned surface without its curve");
            }
            let Some(axis) = v3::normalize(v3::sub(to, from)) else {
                return fail("a turned surface without an axis");
            };
            RhinoSurface::Revolution {
                from,
                axis,
                angle,
                turn,
                curve: Box::new(whole_curve(&mut b)?),
                swapped,
            }
        }
        SUM => {
            b.u8()?;
            let base = b.point()?;
            b.take(48)?;
            RhinoSurface::Sum {
                base,
                a: Box::new(whole_curve(&mut b)?),
                b: Box::new(whole_curve(&mut b)?),
            }
        }
        NURBS_SURFACE => {
            b.u8()?;
            let (dim, rational) = shape(&mut b)?;
            let (ou, ov) = (order(&mut b)?, order(&mut b)?);
            let (nu, nv) = (b.count(1)?, b.count(1)?);
            b.take(8 + 48)?;
            let ku = knots(&mut b, ou, nu)?;
            let kv = knots(&mut b, ov, nv)?;
            let cw = control(&mut b, dim, rational)?;
            RhinoSurface::Nurbs(Box::new(spline([ou - 1, ov - 1], [ku, kv], [nu, nv], cw)?))
        }
        _ => return Ok(None),
    }))
}

/// A list in a chunk of its own, each read by `f`.
fn list<'a, T>(b: &mut Bytes<'a>, f: impl Fn(&mut Bytes<'a>) -> Read<T>) -> Read<Vec<T>> {
    let mut c = b.chunk()?.body;
    if c.u8()? >> 4 != 1 {
        return fail("a list of another version");
    }
    let n = c.count(4)?;
    (0..n).map(|_| f(&mut c)).collect()
}

fn brep(mut b: Bytes) -> Read<RhinoBrep> {
    if b.u8()? >> 4 != 3 {
        return fail("a B-rep of version 1");
    }
    // Each is there or not; what is not leaves its number unused.
    let curves = |b: &mut Bytes| {
        list(b, |b| match b.i32()? {
            0 => Ok(None),
            _ => whole_curve(b).map(Some),
        })
    };
    let made = RhinoBrep {
        trim_curves: curves(&mut b)?,
        curves: curves(&mut b)?,
        surfaces: list(&mut b, |b| match b.i32()? {
            0 => Ok(None),
            _ => {
                let (class, data) = b.object()?;
                surface(class, data)?
                    .ok_or(RhinoError("a surface of an unknown class".into()))
                    .map(Some)
            }
        })?,
        vertices: list(&mut b, |b| {
            b.i32()?;
            let p = b.point()?;
            b.indices()?;
            b.take(8)?;
            Ok(p)
        })?,
        edges: list(&mut b, |b| {
            b.i32()?;
            let e = RhinoEdge {
                curve: b.index()?,
                reversed: b.i32()? != 0,
                range: b.span()?,
                from: b.index()?,
                to: b.index()?,
            };
            b.indices()?;
            b.take(8 + 16)?;
            Ok(e)
        })?,
        trims: list(&mut b, |b| {
            b.i32()?;
            let curve = b.index()?;
            let range = b.span()?;
            let edge = b.index()?;
            let from = b.index()?;
            b.i32()?;
            let backwards = b.i32()? != 0;
            let kind = b.i32()?;
            // Isoparametric, its loop, two tolerances, its own domain.
            b.take(8 + 16 + 16)?;
            let reversed = b.u8()? != 0;
            b.take(7 + 24 + 16)?;
            Ok(RhinoTrim {
                curve,
                range,
                reversed,
                edge,
                backwards,
                from,
                singular: kind == 4,
            })
        })?,
        loops: list(&mut b, |b| {
            b.i32()?;
            let trims = b.indices()?;
            let kind = b.i32()?;
            b.i32()?;
            Ok(RhinoLoop {
                trims,
                outer: kind == 1,
            })
        })?,
        faces: list(&mut b, |b| {
            b.i32()?;
            let loops = b.indices()?;
            let f = RhinoFace {
                loops,
                surface: b.index()?,
                reversed: b.i32()? != 0,
            };
            b.i32()?;
            Ok(f)
        })?,
    };
    made.check()?;
    Ok(made)
}

fn extrusion(mut b: Bytes) -> Read<RhinoBrep> {
    let (minor, mut b) = b.versioned()?;
    let profile = whole_curve(&mut b)?;
    let (from, to) = (b.point()?, b.point()?);
    let t = b.span()?;
    let up = b.point()?;
    let mitred = [b.u8()? != 0, b.u8()? != 0];
    b.take(48)?;
    b.take(16 + 1)?;
    let count = b.i32()?;
    let caps = if minor >= 1 {
        [b.u8()? != 0, b.u8()? != 0]
    } else {
        [true; 2]
    };
    if mitred != [false; 2] {
        return fail("an extrusion with mitred ends");
    }
    let along = |s: f64| [0, 1, 2].map(|k| from[k] + (to[k] - from[k]) * s);
    let contours = match (count, profile) {
        (1, p) => vec![p],
        (n, RhinoCurve::Joined { pieces, .. }) if n as usize == pieces.len() => pieces,
        _ => return fail("an extrusion without its outlines"),
    };
    RhinoBrep::extruded(&contours, along(t.0), along(t.1), up, caps)
}

/// The name of a hatch pattern.
fn pattern(mut b: Bytes) -> Read<String> {
    if b.b.first() == Some(&0) {
        let (_, mut b) = b.versioned()?;
        return component(&mut b);
    }
    b.u8()?;
    b.take(8)?;
    b.text()
}

fn hatch(mut b: Bytes) -> Read<RhinoHatch> {
    b.u8()?;
    let (origin, x, y) = plane(&mut b)?;
    let (scale, rotation) = (b.f64()?, b.f64()?);
    let pattern = b.index()?;
    let mut loops = Vec::new();
    for _ in 0..b.count(6)? {
        b.u8()?;
        let inner = b.i32()? == 1;
        loops.push((inner, whole_curve(&mut b)?));
    }
    Ok(RhinoHatch {
        origin,
        x,
        y,
        pattern,
        scale,
        rotation,
        loops,
    })
}

/// Text, a leader or a dimension of version 6 and later.
fn written(mut b: Bytes, kind: Written) -> Read<RhinoNote> {
    let (_, mut b) = b.versioned()?;
    let dimension = !matches!(kind, Written::Text | Written::Leader);
    let mut inner = b;
    if dimension {
        inner = b.versioned()?.1;
    }
    let mut note = inner.versioned()?.1;
    let mut text = note.versioned()?.1;
    let mut words = unstyled(&text.text()?);
    // Which style, by its id.
    note.take(16)?;
    let (origin, x, y) = plane(&mut note)?;
    let on = |p: [f64; 2]| [0, 1, 2].map(|k| origin[k] + x[k] * p[0] + y[k] * p[1]);
    if dimension {
        // What it says instead of its size, `<>` being that.
        let own = inner.text()?;
        if !own.is_empty() {
            words = unstyled(&own);
        }
    }
    let flat = |b: &mut Bytes, n: usize| -> Read<Vec<V3>> {
        (0..n).map(|_| Ok(on([b.f64()?, b.f64()?]))).collect()
    };
    let points = match kind {
        Written::Text | Written::Center => Vec::new(),
        Written::Leader => {
            let n = inner.count(16)?;
            flat(&mut inner, n)?
        }
        Written::Linear | Written::Radial => {
            let mut all = vec![origin];
            all.extend(flat(&mut b, 2)?);
            all
        }
        Written::Angular => {
            b.take(32 + 16)?;
            let mut all = vec![origin];
            all.extend(flat(&mut b, 1)?);
            all
        }
        Written::Ordinate => {
            b.take(4)?;
            let mut all = vec![origin];
            all.extend(flat(&mut b, 2)?);
            all
        }
    };
    Ok(RhinoNote {
        kind,
        text: words,
        origin,
        x,
        y,
        height: None,
        points,
    })
}

/// And as versions 3 to 5 have them.
fn written_5(mut b: Bytes, kind: Written) -> Read<RhinoNote> {
    // Since version 5 in a chunk of their own, some in two.
    for _ in 0..2 {
        if b.b.get(..4).is_some_and(|c| c[1..] == [0x80, 0, 0x40]) {
            b = b.versioned()?.1;
        }
    }
    if b.b.first().is_some_and(|v| v >> 4 == 1) {
        b.u8()?;
    }
    b.take(8)?;
    let (origin, x, y) = plane(&mut b)?;
    let n = b.count(16)?;
    let mut points = Vec::new();
    for _ in 0..n {
        let (u, v) = (b.f64()?, b.f64()?);
        points.push([0, 1, 2].map(|k| origin[k] + x[k] * u + y[k] * v));
    }
    let text = b.text()?;
    b.take(8)?;
    let height = Some(b.f64()?);
    Ok(RhinoNote {
        kind,
        text: unstyled(&text),
        origin,
        x,
        y,
        height,
        points,
    })
}

/// Text without its marks: what is in rich text, or it as it is.
fn unstyled(s: &str) -> String {
    if !s.starts_with("{\\rtf") {
        return s.replace("\r\n", "\n");
    }
    let mut out = String::new();
    // Within a list of fonts or colours nothing is text.
    let (mut deep, mut quiet) = (0, usize::MAX);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' => deep += 1,
            '}' => {
                deep -= 1;
                if deep < quiet {
                    quiet = usize::MAX;
                }
                if deep == 0 {
                    break;
                }
            }
            '\\' => {
                let Some(&c) = it.peek() else { break };
                if !c.is_ascii_alphabetic() {
                    it.next();
                    match c {
                        '\'' => {
                            let hex: String = it.by_ref().take(2).collect();
                            if let Ok(b) = u8::from_str_radix(&hex, 16)
                                && deep < quiet
                            {
                                out.push(b.into());
                            }
                        }
                        '*' => quiet = quiet.min(deep),
                        '\\' | '{' | '}' if deep < quiet => out.push(c),
                        '~' if deep < quiet => out.push(' '),
                        _ => {}
                    }
                    continue;
                }
                let mut word = String::new();
                while let Some(c) = it.next_if(|c| c.is_ascii_alphabetic()) {
                    word.push(c);
                }
                let mut number = String::new();
                while let Some(c) = it.next_if(|c| c.is_ascii_digit() || *c == '-') {
                    number.push(c);
                }
                it.next_if_eq(&' ');
                match word.as_str() {
                    "fonttbl" | "colortbl" | "stylesheet" | "info" => quiet = quiet.min(deep),
                    "par" | "line" if deep < quiet => out.push('\n'),
                    "tab" if deep < quiet => out.push('\t'),
                    "u" if deep < quiet => {
                        let n = number.parse::<i32>().unwrap_or(0);
                        let n = if n < 0 { n + 65536 } else { n };
                        out.extend(u32::try_from(n).ok().and_then(char::from_u32));
                        // One letter follows for those who do not know it.
                        it.next_if_eq(&'?');
                    }
                    _ => {}
                }
            }
            '\r' | '\n' => {}
            c if deep < quiet => out.push(c),
            _ => {}
        }
    }
    out.trim_end_matches('\n').into()
}

/// A subdivision surface: the mesh it is smoothed from.
fn subd(mut b: Bytes, version: u32) -> Read<RhinoSubD> {
    if b.u8()? != 1 {
        return fail("a SubD with nothing in it");
    }
    let (_, mut b) = b.versioned()?;
    if b.u32()? == 0 {
        return fail("a SubD with nothing in it");
    }
    b.take(12 + 48)?;
    // Of its levels the first is the one drawn.
    let (_, mut b) = b.versioned()?;
    b.take(2 + 3 + 48)?;
    let at = [b.u32()?, b.u32()?, b.u32()?, b.u32()?];
    if !at.is_sorted() || (at[3] - at[0]) as usize > b.b.len() / 16 {
        return fail("a SubD of more than there is");
    }
    // What each part has more than it used to: so many bytes, or none.
    let rest = |b: &mut Bytes| -> Read<()> {
        loop {
            match b.u8()? {
                255 => return Ok(()),
                254 => {
                    b.chunk()?;
                }
                n => {
                    b.take(n as usize)?;
                }
            }
        }
    };
    let base = |b: &mut Bytes| -> Read<()> {
        b.take(10)?;
        if version >= 7 {
            return rest(b);
        }
        for _ in 0..2 {
            if b.u8()? != 0 {
                b.take(24)?;
            }
        }
        Ok(())
    };
    let end = |b: &mut Bytes| -> Read<()> {
        if version >= 7 {
            return rest(b);
        }
        b.u8().map(|_| ())
    };
    // Pointers, each with which way round it is.
    let short = |b: &mut Bytes| b.array().map(u16::from_le_bytes);
    let links = |b: &mut Bytes| -> Read<Vec<(u32, bool)>> {
        let n = short(b)?;
        (0..n).map(|_| Ok((b.u32()?, b.u8()? & 1 == 1))).collect()
    };
    let mut out = RhinoSubD::default();
    for _ in at[0]..at[1] {
        base(&mut b)?;
        let tag = b.u8()?;
        out.points.push(b.point()?);
        b.take(4)?;
        if b.u8()? != 0 {
            let n = b.count(101)?;
            b.take(n * 101)?;
        }
        links(&mut b)?;
        links(&mut b)?;
        end(&mut b)?;
        if tag == 3 {
            out.corners.push(out.points.len() - 1);
        }
    }
    let vertex = |i: u32| match (i >= at[0] && i < at[1]).then(|| (i - at[0]) as usize) {
        Some(i) => Ok(i),
        None => fail("a SubD with a corner there is not"),
    };
    let mut edges = Vec::new();
    for _ in at[1]..at[2] {
        base(&mut b)?;
        let tag = b.u8()?;
        b.take(2 + 16)?;
        let mut sharp = [b.f64()?; 2];
        let ends = links(&mut b)?;
        let [(p, _), (q, _)] = ends[..] else {
            return fail("a SubD with an edge of no two ends");
        };
        let ends = [vertex(p)?, vertex(q)?];
        links(&mut b)?;
        // Since version 8 it may be another at its other end.
        if version >= 8 && b.b.first() == Some(&8) {
            b.u8()?;
            sharp[1] = b.f64()?;
        }
        end(&mut b)?;
        edges.push(ends);
        if tag == 2 {
            out.creases.push(ends);
        } else if sharp != [0.0; 2] {
            out.sharp.push((ends, sharp));
        }
    }
    for _ in at[2]..at[3] {
        base(&mut b)?;
        b.take(8 + 2)?;
        let mut face = Vec::new();
        for (e, back) in links(&mut b)? {
            let e = (e.checked_sub(at[1])).and_then(|e| edges.get(e as usize));
            let Some(e) = e else {
                return fail("a SubD with an edge there is not");
            };
            face.push(e[usize::from(back)]);
        }
        if face.len() < 3 {
            return fail("a SubD with a face of too few sides");
        }
        out.faces.push(face);
        end(&mut b)?;
    }
    Ok(out)
}

fn mesh(mut b: Bytes) -> Read<BufferGeometry> {
    if b.u8()? >> 4 != 3 {
        return fail("a mesh of another version");
    }
    let (nv, nf) = (b.i32()?, b.i32()?);
    let (Ok(nv), Ok(nf)) = (usize::try_from(nv), usize::try_from(nf)) else {
        return fail("a mesh of less than nothing");
    };
    // Domains, scales, three boxes, whether it is closed.
    b.take(64 + 16 + 64 + 4)?;
    // How it was made, and four curvature summaries.
    for _ in 0..5 {
        if b.u8()? != 0 {
            b.chunk()?;
        }
    }
    let size = b.i32()?;
    if ![1, 2, 4].contains(&size) {
        return fail("a mesh with indices of no size");
    }
    let raw = b.take(nf.saturating_mul(4 * size as usize))?;
    let corners: Vec<u32> = raw
        .chunks_exact(size as usize)
        .map(|c| c.iter().rev().fold(0, |n, &x| n << 8 | x as u32))
        .collect();
    if corners.iter().any(|&i| i as usize >= nv) {
        return fail("a mesh with a corner there is not");
    }
    let mut index = Vec::with_capacity(nf * 6);
    for q in corners.as_chunks::<4>().0 {
        index.extend([q[0], q[1], q[2]]);
        if q[2] != q[3] {
            index.extend([q[0], q[2], q[3]]);
        }
    }
    let floats = |raw: Vec<u8>, each: usize| -> Read<Vec<f32>> {
        if !raw.is_empty() && raw.len() != nv * each * 4 {
            return fail("a mesh with a value too few");
        }
        let f = raw.as_chunks::<4>().0.iter();
        Ok(f.map(|c| f32::from_le_bytes(*c)).collect())
    };
    let position = floats(b.packed()?, 3)?;
    if position.is_empty() || position.iter().any(|x| !x.is_finite()) {
        return fail("a mesh without its points");
    }
    let normal = floats(b.packed()?, 3)?;
    let uv = floats(b.packed()?, 2)?;
    b.packed()?;
    let color = b.packed()?;
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(position, 3));
    if !uv.is_empty() {
        g.set_attribute("uv", BufferAttribute::new(uv, 2));
    }
    if color.len() == nv * 4 {
        let linear = color.as_chunks::<4>().0.iter().flat_map(|c| {
            let hex = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
            let c = Color::from_hex(hex);
            [c.r, c.g, c.b]
        });
        g.set_attribute("color", BufferAttribute::new(linear.collect(), 3));
    }
    g.set_index(index);
    if normal.is_empty() {
        crate::utils::compute_vertex_normals(&mut g);
    } else {
        g.set_attribute("normal", BufferAttribute::new(normal, 3));
    }
    Ok(g)
}

/// A shape from its bytes alone.
#[cfg(test)]
pub(super) fn shape_of(class: &str, bytes: &[u8], version: u32) -> Read<RhinoGeometry> {
    let class = match class {
        "subd" => SUBD,
        "hatch" => HATCH,
        "line" => LINE,
        "leader" => NOTES[1].0,
        "linear" => NOTES_5[2].0,
        _ => DOT,
    };
    let wide = version >= 5;
    geometry(class, Bytes { b: bytes, wide }, version)
}

#[cfg(test)]
pub(super) fn plain(s: &str) -> String {
    unstyled(s)
}

#[cfg(test)]
pub(super) const LINE_ID: RhinoId = LINE;
