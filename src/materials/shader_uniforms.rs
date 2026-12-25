//! Named uniforms for a [`ShaderMaterial`](super::ShaderMaterial): three.js's
//! `uniforms: { time: { value: 0 } }` over threers' 128-float block.
//!
//! The block a custom shader reads is `u_data.data[0..32]`, thirty-two `vec4`s,
//! and the only way to use it used to be by hand: put `time` at float 0, the
//! tint at floats 4 to 6, and write `u_data.data[1].xyz` in the shader. That is
//! two places to keep in step and nothing that says when they drift. A
//! [`UniformLayout`] does the bookkeeping once: it places each named value in
//! the block, and writes the WGSL that reads them back out by name,
//!
//! ```wgsl
//! struct Uniforms { time: f32, tint: vec3<f32>, };
//! fn uniforms() -> Uniforms { ... }
//! ```
//!
//! so the shader says `let u = uniforms(); u.tint * u.time`.
//!
//! Placement follows WGSL's own uniform-buffer rules (std140 for these types):
//! a scalar on any float, a `vec2` on an even one, a `vec3`, `vec4` or matrix
//! column on a `vec4`, with a scalar after a `vec3` taking its spare float. The
//! order is the order given, so a layout is reproducible from its list.

use std::fmt;

/// The type of one named uniform, as the shader sees it.
///
/// Everything is `f32`-based: the block is floats, and three.js's uniforms
/// arrive as JavaScript numbers whichever GLSL type they were declared as. A
/// boolean or an integer is read as the float it is (`0.0` / `1.0`, `3.0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UniformKind {
    Float,
    Vec2,
    Vec3,
    Vec4,
    /// Column-major, as three.js's `Matrix3.elements`; each column padded to a
    /// `vec4`, so it takes twelve floats.
    Mat3,
    /// Column-major, as `Matrix4.elements`.
    Mat4,
}

impl UniformKind {
    /// The floats a value of this kind is given as: `9` for a `Mat3`.
    pub fn components(self) -> usize {
        match self {
            UniformKind::Float => 1,
            UniformKind::Vec2 => 2,
            UniformKind::Vec3 => 3,
            UniformKind::Vec4 => 4,
            UniformKind::Mat3 => 9,
            UniformKind::Mat4 => 16,
        }
    }

    /// The floats it takes in the block, padding included.
    fn span(self) -> usize {
        match self {
            UniformKind::Mat3 => 12,
            k => k.components(),
        }
    }

    fn align(self) -> usize {
        match self {
            UniformKind::Float => 1,
            UniformKind::Vec2 => 2,
            _ => 4,
        }
    }

    fn wgsl_type(self) -> &'static str {
        match self {
            UniformKind::Float => "f32",
            UniformKind::Vec2 => "vec2<f32>",
            UniformKind::Vec3 => "vec3<f32>",
            UniformKind::Vec4 => "vec4<f32>",
            UniformKind::Mat3 => "mat3x3<f32>",
            UniformKind::Mat4 => "mat4x4<f32>",
        }
    }
}

/// One uniform and where it sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniformField {
    pub name: String,
    pub kind: UniformKind,
    /// Its first float in the block (`u_data.data[offset / 4]`, component
    /// `offset % 4`).
    pub offset: usize,
}

impl UniformField {
    /// The WGSL expression that reads this field out of `u_data`.
    fn read_expr(&self) -> String {
        let slot = self.offset / 4;
        let d = |i: usize| format!("u_data.data[{}]", slot + i);
        match self.kind {
            UniformKind::Float => format!("{}.{}", d(0), ['x', 'y', 'z', 'w'][self.offset % 4]),
            UniformKind::Vec2 => format!("{}.{}", d(0), ["xy", "zw"][(self.offset % 4) / 2]),
            UniformKind::Vec3 => format!("{}.xyz", d(0)),
            UniformKind::Vec4 => d(0),
            UniformKind::Mat3 => format!("mat3x3<f32>({}.xyz, {}.xyz, {}.xyz)", d(0), d(1), d(2)),
            UniformKind::Mat4 => format!("mat4x4<f32>({}, {}, {}, {})", d(0), d(1), d(2), d(3)),
        }
    }
}

/// Why a list of uniforms has no layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UniformLayoutError {
    /// The uniforms need more than the block's sixty-four floats; `name` is
    /// the first that does not fit, and `needed` how many floats the list
    /// takes up to and including it.
    TooLarge { name: String, needed: usize },
    /// Not a WGSL identifier, or one of WGSL's keywords or type names.
    BadName(String),
    /// The same name twice.
    Duplicate(String),
}

impl fmt::Display for UniformLayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UniformLayoutError::TooLarge { name, needed } => write!(
                f,
                "uniform `{name}` does not fit: the uniforms need {needed} floats \
                 and a ShaderMaterial has {}",
                UniformLayout::CAPACITY
            ),
            UniformLayoutError::BadName(name) => {
                write!(f, "`{name}` cannot be a uniform name in WGSL")
            }
            UniformLayoutError::Duplicate(name) => write!(f, "uniform `{name}` is named twice"),
        }
    }
}

impl std::error::Error for UniformLayoutError {}

/// Names that would make the generated struct fail to compile. Not every word
/// WGSL reserves, but the ones a uniform is plausibly called; the rest are
/// caught when the shader is compiled, with the name in the message.
const RESERVED: &[&str] = &[
    "alias",
    "array",
    "bitcast",
    "bool",
    "break",
    "case",
    "const",
    "const_assert",
    "continue",
    "continuing",
    "default",
    "diagnostic",
    "discard",
    "else",
    "enable",
    "f16",
    "f32",
    "false",
    "fn",
    "for",
    "i32",
    "if",
    "let",
    "loop",
    "mat2x2",
    "mat2x3",
    "mat2x4",
    "mat3x2",
    "mat3x3",
    "mat3x4",
    "mat4x2",
    "mat4x3",
    "mat4x4",
    "override",
    "ptr",
    "requires",
    "return",
    "sampler",
    "struct",
    "switch",
    "true",
    "u32",
    "var",
    "vec2",
    "vec3",
    "vec4",
    "while",
    "self",
    "type",
    "target",
    "filter",
    "texture",
    "uniform",
    "storage",
    "function",
    "private",
    "workgroup",
];

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name != "_"
        && !name.starts_with("__")
        && !RESERVED.contains(&name)
}

/// Where each of a list of named uniforms sits in a [`ShaderMaterial`]'s
/// block, and the WGSL that reads them. See the [module docs](self).
///
/// [`ShaderMaterial`]: super::ShaderMaterial
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UniformLayout {
    fields: Vec<UniformField>,
}

impl UniformLayout {
    /// The floats a block holds: thirty-two `vec4`s.
    pub const CAPACITY: usize = super::shader_material::USER_DATA_SLOTS * 4;

    /// Place `fields` in order.
    pub fn new<S: Into<String>>(
        fields: impl IntoIterator<Item = (S, UniformKind)>,
    ) -> Result<Self, UniformLayoutError> {
        let mut placed: Vec<UniformField> = Vec::new();
        let mut cursor = 0usize;
        for (name, kind) in fields {
            let name = name.into();
            if !valid_name(&name) {
                return Err(UniformLayoutError::BadName(name));
            }
            if placed.iter().any(|f| f.name == name) {
                return Err(UniformLayoutError::Duplicate(name));
            }
            let offset = cursor.next_multiple_of(kind.align());
            let end = offset + kind.span();
            if end > Self::CAPACITY {
                return Err(UniformLayoutError::TooLarge { name, needed: end });
            }
            placed.push(UniformField { name, kind, offset });
            cursor = end;
        }
        Ok(UniformLayout { fields: placed })
    }

    pub fn fields(&self) -> &[UniformField] {
        &self.fields
    }

    pub fn field(&self, name: &str) -> Option<&UniformField> {
        self.fields.iter().find(|f| f.name == name)
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// The `Uniforms` struct and the `uniforms()` function that fills it.
    ///
    /// Appended after a shader's own source rather than put in front of it —
    /// WGSL declarations can come in any order — so the line numbers in a
    /// compile error are still the ones in the source the caller wrote.
    pub fn wgsl(&self) -> String {
        if self.fields.is_empty() {
            return String::new();
        }
        let mut s = String::from(
            "\n// Named uniforms (generated from the material's `uniforms`).\nstruct Uniforms {\n",
        );
        for f in &self.fields {
            s.push_str(&format!("    {}: {},\n", f.name, f.kind.wgsl_type()));
        }
        s.push_str("};\nfn uniforms() -> Uniforms {\n    var u: Uniforms;\n");
        for f in &self.fields {
            s.push_str(&format!("    u.{} = {};\n", f.name, f.read_expr()));
        }
        s.push_str("    return u;\n}\n");
        s
    }

    /// Write `values` (the field's [`components`](UniformKind::components),
    /// column-major for a matrix) into `block` where `field` sits. Missing
    /// values are left as they were; extra ones are ignored.
    pub fn pack(field: &UniformField, values: &[f32], block: &mut [f32; Self::CAPACITY]) {
        match field.kind {
            UniformKind::Mat3 => {
                for (col, chunk) in values.chunks(3).take(3).enumerate() {
                    let at = field.offset + col * 4;
                    block[at..at + chunk.len()].copy_from_slice(chunk);
                }
            }
            kind => {
                let n = values.len().min(kind.components());
                block[field.offset..field.offset + n].copy_from_slice(&values[..n]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offsets(l: &UniformLayout) -> Vec<usize> {
        l.fields().iter().map(|f| f.offset).collect()
    }

    /// The offsets WGSL's uniform layout rules give the same members in a
    /// struct (std140 for these types): a scalar fills the float a `vec3`
    /// leaves, a `vec2` waits for an even float, columns start on a `vec4`.
    #[test]
    fn places_fields_as_a_wgsl_uniform_struct_would() {
        use UniformKind::*;
        let l = UniformLayout::new([
            ("a", Float),
            ("b", Vec3),
            ("c", Float),
            ("d", Float),
            ("e", Vec2),
            ("f", Mat3),
            ("g", Float),
            ("h", Mat4),
        ])
        .unwrap();
        // a: 0; b: 4..7; c: 7; d: 8; e: 10..12; f: 12..24; g: 24; h: 28..44
        assert_eq!(offsets(&l), [0, 4, 7, 8, 10, 12, 24, 28]);
    }

    #[test]
    fn refuses_what_does_not_fit_and_says_which() {
        use UniformKind::*;
        let m = |i: usize| (format!("m{i}"), Mat4);
        let fits = UniformLayout::new((0..8).map(m));
        assert!(fits.is_ok(), "eight matrices are exactly 128 floats");
        let over = UniformLayout::new(
            (0..7)
                .map(m)
                .chain([("t".to_string(), Float), ("m7".to_string(), Mat4)]),
        );
        assert_eq!(
            over,
            Err(UniformLayoutError::TooLarge {
                name: "m7".into(),
                needed: 132
            })
        );
    }

    #[test]
    fn refuses_names_wgsl_cannot_take() {
        use UniformKind::Float;
        for bad in ["", "1x", "a-b", "__x", "_", "fn", "vec3", "struct"] {
            assert_eq!(
                UniformLayout::new([(bad, Float)]),
                Err(UniformLayoutError::BadName(bad.into())),
                "{bad:?}"
            );
        }
        assert_eq!(
            UniformLayout::new([("t", Float), ("t", Float)]),
            Err(UniformLayoutError::Duplicate("t".into()))
        );
        assert!(UniformLayout::new([("_t", Float), ("tint2", Float), ("uTime", Float)]).is_ok());
    }

    #[test]
    fn packs_a_matrix3_with_its_columns_padded() {
        let l = UniformLayout::new([("t", UniformKind::Float), ("m", UniformKind::Mat3)]).unwrap();
        let mut block = [0.0; UniformLayout::CAPACITY];
        UniformLayout::pack(&l.fields()[0], &[7.0], &mut block);
        UniformLayout::pack(
            &l.fields()[1],
            &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0],
            &mut block,
        );
        assert_eq!(block[0], 7.0);
        assert_eq!(
            &block[4..16],
            &[1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0]
        );
    }

    #[test]
    fn reads_each_field_back_from_where_it_was_packed() {
        use UniformKind::*;
        let l = UniformLayout::new([("a", Vec3), ("b", Float), ("c", Vec2), ("d", Vec2)]).unwrap();
        let wgsl = l.wgsl();
        assert!(wgsl.contains("u.a = u_data.data[0].xyz;"), "{wgsl}");
        assert!(wgsl.contains("u.b = u_data.data[0].w;"), "{wgsl}");
        assert!(wgsl.contains("u.c = u_data.data[1].xy;"), "{wgsl}");
        assert!(wgsl.contains("u.d = u_data.data[1].zw;"), "{wgsl}");
        assert_eq!(UniformLayout::default().wgsl(), "");
    }
}
