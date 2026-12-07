//! MaterialX documents (`.mtlx`) as [`PhysicalMaterial`]s.
//!
//! MaterialX is how film and games studios hand look development between
//! tools: a material is a shading model's node — Autodesk Standard Surface,
//! OpenPBR Surface, `UsdPreviewSurface` or glTF PBR — whose inputs are values,
//! or connections to node graphs of images and arithmetic. This reads all
//! four models onto the [`PhysicalMaterial`] every renderer here draws (the
//! raster renderers and the path tracer alike), with each model's defaults
//! as MaterialX 1.39 defines them, generated from its own library.
//!
//! An input connected to a lone `image` or `tiledimage` becomes that texture,
//! its tiling and offset kept. Anything more — a texture multiplied by a
//! colour, two mixed by a mask, a channel extracted, an image remapped — is
//! evaluated per texel and baked into a texture at the resolution of the
//! images it reads: `image`, `tiledimage`, `texcoord`, `constant`, `place2d`,
//! `multiply`, `divide`, `add`, `subtract`, `mix`, `clamp`, `power`,
//! `invert`, `absval`, `min`, `max`, `extract`, `convert`, `combine2/3/4`,
//! `luminance`, `dotproduct` and `normalmap`. A node outside that set leaves
//! its input at the model's default, and says so in [`MtlxMaterial::notes`].
//! What the material model has no slot for (diffuse roughness, transmission
//! scatter) is noted the same way.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use threers::loaders::materialx;
//! for m in materialx::load("brass.mtlx")? {
//!     println!("{}: {:?}", m.name, m.notes);
//!     // threers::Material::Physical(m.material)
//! }
//! # Ok(()) }
//! ```

use super::xml::{self, Element};
use crate::materials::PhysicalMaterial;
use crate::math::{Color, Vector2, Vector3};
use crate::textures::{CpuTexture, Texture, TextureFormat, TextureWrap};
use std::collections::HashMap;
use std::sync::Arc;

/// One `surfacematerial` of a document.
#[derive(Debug, Clone)]
pub struct MtlxMaterial {
    pub name: String,
    pub material: PhysicalMaterial,
    /// What could not be carried over, one line each.
    pub notes: Vec<String>,
}

/// Why a document could not be read.
#[derive(Debug, Clone, PartialEq)]
pub enum MtlxError {
    Xml(String),
    NotMaterialX,
    Io(String),
}

impl std::fmt::Display for MtlxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MtlxError::Xml(e) => write!(f, "MaterialX: not well-formed XML ({e})"),
            MtlxError::NotMaterialX => write!(f, "not a MaterialX document"),
            MtlxError::Io(e) => write!(f, "MaterialX: {e}"),
        }
    }
}

impl std::error::Error for MtlxError {}

/// Read a `.mtlx` file, its images relative to it. Native only.
#[cfg(not(target_arch = "wasm32"))]
pub fn load(path: impl AsRef<std::path::Path>) -> Result<Vec<MtlxMaterial>, MtlxError> {
    let path = path.as_ref();
    let src = std::fs::read_to_string(path).map_err(|e| MtlxError::Io(e.to_string()))?;
    let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    parse(&src, &mut |file: &str, srgb: bool| {
        let bytes = std::fs::read(dir.join(file)).ok()?;
        decode_image(file, &bytes, srgb).map(Arc::new)
    })
}

/// An image file's bytes as a texture: PNG, JPEG (with the `jpeg` feature)
/// or EXR.
pub fn decode_image(name: &str, bytes: &[u8], srgb: bool) -> Option<Texture> {
    let lower = name.to_ascii_lowercase();
    let eight = if srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
    if lower.ends_with(".exr") {
        return crate::loaders::ExrLoader::parse_hdr(bytes).ok();
    }
    #[cfg(feature = "jpeg")]
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        let img = crate::utils::jpeg::decode_jpeg(bytes).ok()?;
        return Some(Texture::new(img.width, img.height, eight, img.rgba));
    }
    let img = crate::utils::png::decode_png(bytes).ok()?;
    Some(Texture::new(img.width, img.height, eight, img.rgba))
}

/// Read a document. `images(file, srgb)` turns an image node's file name
/// into a texture — decoded as sRGB when the node says its file is
/// (`colorspace="srgb_texture"`) — or `None` when it cannot.
pub fn parse(
    src: &str,
    images: &mut dyn FnMut(&str, bool) -> Option<Arc<Texture>>,
) -> Result<Vec<MtlxMaterial>, MtlxError> {
    let root = xml::parse(src).map_err(|e| MtlxError::Xml(format!("{e:?}")))?;
    if root.name != "materialx" {
        return Err(MtlxError::NotMaterialX);
    }
    let doc = Doc::new(&root);
    let mut cache: ImageCache = HashMap::new();
    let mut out = Vec::new();
    for m in root.children.iter().filter(|e| e.name == "surfacematerial") {
        let mut ctx = Ctx {
            doc: &doc,
            images,
            cache: &mut cache,
            notes: Vec::new(),
        };
        let name = m.attributes.get("name").cloned().unwrap_or_default();
        let Some(shader) = m
            .children
            .iter()
            .find(|i| i.name == "input" && attr(i, "name") == "surfaceshader")
            .and_then(|i| doc.node(&doc.root_scope(), attr(i, "nodename")))
        else {
            ctx.notes.push("no surface shader connected".into());
            out.push(MtlxMaterial {
                name,
                material: PhysicalMaterial::default(),
                notes: ctx.notes,
            });
            continue;
        };
        let material = ctx.shade(shader);
        out.push(MtlxMaterial {
            name,
            material,
            notes: ctx.notes,
        });
    }
    Ok(out)
}

fn attr<'a>(e: &'a Element, k: &str) -> &'a str {
    e.attributes.get(k).map(String::as_str).unwrap_or("")
}

/// Images by file and whether decoded as sRGB: as given, and for sampling;
/// `None` for one that did not load.
type ImageCache = HashMap<(String, bool), Option<(Arc<Texture>, Arc<CpuTexture>)>>;

/// Where names resolve: the document's top level, or a node graph.
#[derive(Clone)]
struct Scope<'a> {
    graph: Option<&'a Element>,
}

struct Doc<'a> {
    root: &'a Element,
    graphs: HashMap<&'a str, &'a Element>,
    colorspace: &'a str,
}

impl<'a> Doc<'a> {
    fn new(root: &'a Element) -> Self {
        let graphs = root
            .children
            .iter()
            .filter(|e| e.name == "nodegraph")
            .map(|g| (attr(g, "name"), g))
            .collect();
        let cs = attr(root, "colorspace");
        Self {
            root,
            graphs,
            colorspace: if cs.is_empty() { "lin_rec709" } else { cs },
        }
    }

    fn root_scope(&self) -> Scope<'a> {
        Scope { graph: None }
    }

    fn node(&self, scope: &Scope<'a>, name: &str) -> Option<&'a Element> {
        let parent = scope.graph.unwrap_or(self.root);
        parent
            .children
            .iter()
            .find(|e| attr(e, "name") == name && e.name != "input" && e.name != "output")
    }
}

/// A value of up to four channels and how many it has.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Val {
    v: [f32; 4],
    n: usize,
}

impl Val {
    fn scalar(x: f32) -> Self {
        Val {
            v: [x, x, x, x],
            n: 1,
        }
    }
    fn of(v: &[f32]) -> Self {
        let mut a = [0.0; 4];
        for (i, x) in v.iter().take(4).enumerate() {
            a[i] = *x;
        }
        if v.len() == 1 {
            return Val::scalar(v[0]);
        }
        Val {
            v: a,
            n: v.len().min(4),
        }
    }
    /// Channel `i`, a scalar standing for every channel.
    fn at(&self, i: usize) -> f32 {
        if self.n == 1 {
            self.v[0]
        } else {
            self.v[i.min(3)]
        }
    }
    fn map2(a: Val, b: Val, f: impl Fn(f32, f32) -> f32) -> Val {
        let n = a.n.max(b.n);
        let mut v = [0.0; 4];
        for (i, x) in v.iter_mut().enumerate() {
            *x = f(a.at(i), b.at(i));
        }
        Val { v, n }
    }
}

/// An input, resolved: a constant, or a node to evaluate (in its scope, and
/// with the node graph's interface bound).
#[derive(Clone)]
enum Src<'a> {
    Const(Val),
    Node { node: &'a Element, scope: Scope<'a> },
}

struct Ctx<'a, 'b> {
    doc: &'b Doc<'a>,
    images: &'b mut dyn FnMut(&str, bool) -> Option<Arc<Texture>>,
    cache: &'b mut ImageCache,
    notes: Vec<String>,
}

fn parse_values(s: &str) -> Option<Vec<f32>> {
    let s = s.trim();
    match s {
        "true" => return Some(vec![1.0]),
        "false" => return Some(vec![0.0]),
        _ => {}
    }
    s.split(',').map(|x| x.trim().parse::<f32>().ok()).collect()
}

impl<'a, 'b> Ctx<'a, 'b> {
    /// What input `name` of `node` (in `scope`) is: its connection, its
    /// value, or `None` when it has neither.
    fn input(&mut self, node: &'a Element, scope: &Scope<'a>, name: &str) -> Option<Src<'a>> {
        let i = node
            .children
            .iter()
            .find(|c| c.name == "input" && attr(c, "name") == name)?;
        self.resolve(i, scope)
    }

    fn resolve(&mut self, i: &'a Element, scope: &Scope<'a>) -> Option<Src<'a>> {
        let doc = self.doc;
        let ng = attr(i, "nodegraph");
        if !ng.is_empty() {
            let g = *doc.graphs.get(ng)?;
            let out_name = attr(i, "output");
            let out = g.children.iter().find(|c| {
                c.name == "output" && (out_name.is_empty() || attr(c, "name") == out_name)
            })?;
            return self.resolve(out, &Scope { graph: Some(g) });
        }
        let iface = attr(i, "interfacename");
        if !iface.is_empty() {
            let g = scope.graph?;
            let gi = g
                .children
                .iter()
                .find(|c| c.name == "input" && attr(c, "name") == iface)?;
            return self.resolve(gi, &Scope { graph: None });
        }
        let node_name = attr(i, "nodename");
        if !node_name.is_empty() {
            let node = doc.node(scope, node_name)?;
            return Some(Src::Node {
                node,
                scope: scope.clone(),
            });
        }
        let ty = attr(i, "type");
        if ty == "filename" || ty == "string" {
            return None;
        }
        parse_values(attr(i, "value"))
            .filter(|v| !v.is_empty())
            .map(|v| Src::Const(Val::of(&v)))
    }

    /// A constant input of a texture node (file names and the like are
    /// strings, read with `string_input`).
    fn const_input(
        &mut self,
        node: &'a Element,
        scope: &Scope<'a>,
        name: &str,
        default: &[f32],
    ) -> Val {
        match self.input(node, scope, name) {
            Some(Src::Const(v)) => v,
            _ => Val::of(default),
        }
    }

    fn string_input(node: &'a Element, name: &str) -> Option<(&'a str, &'a str)> {
        let i = node
            .children
            .iter()
            .find(|c| c.name == "input" && attr(c, "name") == name)?;
        Some((attr(i, "value"), attr(i, "colorspace")))
    }

    /// An image node's file, decoded, as given and for sampling.
    fn image(&mut self, node: &'a Element) -> Option<(Arc<Texture>, Arc<CpuTexture>)> {
        let (file, cs) = Self::string_input(node, "file")?;
        let cs = if cs.is_empty() {
            self.doc.colorspace
        } else {
            cs
        };
        let srgb = cs.starts_with("srgb");
        let key = (file.to_string(), srgb);
        if let Some(hit) = self.cache.get(&key) {
            return hit.clone();
        }
        let loaded = (self.images)(file, srgb).and_then(|t| {
            let mut t = (*t).clone();
            t.wrap_s = TextureWrap::Repeat;
            t.wrap_t = TextureWrap::Repeat;
            let cpu = CpuTexture::from_texture(&t)?;
            Some((Arc::new(t), Arc::new(cpu)))
        });
        if loaded.is_none() {
            self.notes.push(format!("image {file} could not be loaded"));
        }
        self.cache.insert(key, loaded.clone());
        loaded
    }

    /// Evaluate `src` at texture coordinate `uv`.
    fn eval(&mut self, src: &Src<'a>, uv: Vector2, depth: u32) -> Val {
        match src {
            Src::Const(v) => *v,
            Src::Node { node, scope, .. } => {
                if depth > 64 {
                    return Val::scalar(0.0);
                }
                self.eval_node(node, scope, uv, depth + 1)
            }
        }
    }

    fn arg(
        &mut self,
        node: &'a Element,
        scope: &Scope<'a>,
        name: &str,
        default: Val,
        uv: Vector2,
        depth: u32,
    ) -> Val {
        match self.input(node, scope, name) {
            Some(s) => self.eval(&s, uv, depth),
            None => default,
        }
    }

    fn eval_node(&mut self, node: &'a Element, scope: &Scope<'a>, uv: Vector2, depth: u32) -> Val {
        let s = scope.clone();
        let zero = Val::scalar(0.0);
        let one = Val::scalar(1.0);
        let width = match attr(node, "type") {
            "float" => 1,
            "vector2" => 2,
            "color3" | "vector3" => 3,
            _ => 4,
        };
        let mut v = match node.name.as_str() {
            "constant" => self.arg(node, &s, "value", zero, uv, depth),
            "texcoord" => Val {
                v: [uv.x, uv.y, 0.0, 0.0],
                n: 2,
            },
            "image" | "tiledimage" => {
                let tc = match self.input(node, &s, "texcoord") {
                    Some(src) => {
                        let t = self.eval(&src, uv, depth);
                        Vector2::new(t.at(0), t.at(1))
                    }
                    None => uv,
                };
                let tiling = self.const_input(node, &s, "uvtiling", &[1.0, 1.0]);
                let offset = self.const_input(node, &s, "uvoffset", &[0.0, 0.0]);
                let t = Vector2::new(
                    tc.x * tiling.at(0) + offset.at(0),
                    tc.y * tiling.at(1) + offset.at(1),
                );
                match self.image(node) {
                    Some((_, cpu)) => {
                        Val::of(&cpu.sample(Vector2::new(t.x.rem_euclid(1.0), t.y.rem_euclid(1.0))))
                    }
                    None => self.const_input(node, &s, "default", &[0.0]),
                }
            }
            "place2d" => {
                let tc = self.arg(
                    node,
                    &s,
                    "texcoord",
                    Val {
                        v: [uv.x, uv.y, 0.0, 0.0],
                        n: 2,
                    },
                    uv,
                    depth,
                );
                let pivot = self.const_input(node, &s, "pivot", &[0.0, 0.0]);
                let scale = self.const_input(node, &s, "scale", &[1.0, 1.0]);
                let rot = self
                    .const_input(node, &s, "rotate", &[0.0])
                    .at(0)
                    .to_radians();
                let off = self.const_input(node, &s, "offset", &[0.0, 0.0]);
                let (mut x, mut y) = (tc.at(0) - pivot.at(0), tc.at(1) - pivot.at(1));
                x /= scale.at(0);
                y /= scale.at(1);
                let (sn, cs) = (-rot).sin_cos();
                let (rx, ry) = (x * cs - y * sn, x * sn + y * cs);
                Val {
                    v: [
                        rx + pivot.at(0) - off.at(0),
                        ry + pivot.at(1) - off.at(1),
                        0.0,
                        0.0,
                    ],
                    n: 2,
                }
            }
            "multiply" | "add" | "subtract" | "divide" | "power" | "min" | "max" => {
                let default2 = if matches!(node.name.as_str(), "multiply" | "divide" | "power") {
                    one
                } else {
                    zero
                };
                let a = self.arg(node, &s, "in1", zero, uv, depth);
                let b = self.arg(node, &s, "in2", default2, uv, depth);
                Val::map2(a, b, |x, y| match node.name.as_str() {
                    "multiply" => x * y,
                    "add" => x + y,
                    "subtract" => x - y,
                    "divide" => {
                        if y != 0.0 {
                            x / y
                        } else {
                            0.0
                        }
                    }
                    "power" => x.max(0.0).powf(y),
                    "min" => x.min(y),
                    _ => x.max(y),
                })
            }
            "mix" => {
                let fg = self.arg(node, &s, "fg", zero, uv, depth);
                let bg = self.arg(node, &s, "bg", zero, uv, depth);
                let m = self.arg(node, &s, "mix", zero, uv, depth);
                let mut out = Val {
                    v: [0.0; 4],
                    n: fg.n.max(bg.n),
                };
                for (i, o) in out.v.iter_mut().enumerate() {
                    *o = bg.at(i) + (fg.at(i) - bg.at(i)) * m.at(i);
                }
                out
            }
            "clamp" => {
                let x = self.arg(node, &s, "in", zero, uv, depth);
                let lo = self.arg(node, &s, "low", zero, uv, depth);
                let hi = self.arg(node, &s, "high", one, uv, depth);
                let mut out = x;
                for (i, o) in out.v.iter_mut().enumerate() {
                    *o = x.at(i).clamp(lo.at(i), hi.at(i).max(lo.at(i)));
                }
                out
            }
            "invert" => {
                let x = self.arg(node, &s, "in", zero, uv, depth);
                let amount = self.arg(node, &s, "amount", one, uv, depth);
                Val::map2(amount, x, |a, x| a - x)
            }
            "absval" => {
                let mut x = self.arg(node, &s, "in", zero, uv, depth);
                x.v = x.v.map(f32::abs);
                x
            }
            "extract" => {
                let x = self.arg(node, &s, "in", zero, uv, depth);
                let i = self.const_input(node, &s, "index", &[0.0]).at(0) as usize;
                Val::scalar(x.at(i))
            }
            "convert" => self.arg(node, &s, "in", zero, uv, depth),
            "combine2" | "combine3" | "combine4" => {
                let mut out = Val { v: [0.0; 4], n: 0 };
                for (k, name) in ["in1", "in2", "in3", "in4"].iter().enumerate().take(width) {
                    out.v[k] = self.arg(node, &s, name, zero, uv, depth).at(0);
                }
                out.n = width;
                out
            }
            "luminance" => {
                let x = self.arg(node, &s, "in", zero, uv, depth);
                let l = 0.2126 * x.at(0) + 0.7152 * x.at(1) + 0.0722 * x.at(2);
                Val {
                    v: [l, l, l, x.at(3)],
                    n: x.n,
                }
            }
            "dotproduct" => {
                let a = self.arg(node, &s, "in1", zero, uv, depth);
                let b = self.arg(node, &s, "in2", zero, uv, depth);
                Val::scalar((0..a.n.max(b.n)).map(|i| a.at(i) * b.at(i)).sum())
            }
            "normalmap" => {
                // The tangent-space normal, still encoded in [0, 1] — what a
                // normal-map texture holds; the scale is the material's.
                self.arg(
                    node,
                    &s,
                    "in",
                    Val {
                        v: [0.5, 0.5, 1.0, 1.0],
                        n: 3,
                    },
                    uv,
                    depth,
                )
            }
            other => {
                let note = format!("node `{other}` is not evaluated; its input keeps the default");
                if !self.notes.contains(&note) {
                    self.notes.push(note);
                }
                Val::scalar(0.0)
            }
        };
        // A scalar widens to the node's type; a wider value narrows to it.
        if (v.n == 1 && width > 1) || width < v.n {
            v.n = width;
        }
        v
    }

    /// The images a source reads, and the most tiling any applies: what a
    /// bake has to resolve.
    fn footprint(&mut self, src: &Src<'a>, out: &mut (u32, f32), depth: u32) {
        let Src::Node { node, scope, .. } = src else {
            return;
        };
        if depth > 64 {
            return;
        }
        if matches!(node.name.as_str(), "image" | "tiledimage")
            && let Some((t, _)) = self.image(node)
        {
            {
                let tiling = self.const_input(node, scope, "uvtiling", &[1.0, 1.0]);
                out.0 = out.0.max(t.width.max(t.height));
                out.1 = out.1.max(tiling.at(0).abs().max(tiling.at(1).abs()));
            }
        }
        let inputs: Vec<&Element> = node.children.iter().filter(|c| c.name == "input").collect();
        for i in inputs {
            if let Some(s) = self.resolve(i, scope) {
                self.footprint(&s, out, depth + 1);
            }
        }
    }

    /// A material input as a constant, or as a texture and the constant it
    /// multiplies (1 for a baked one).
    fn texture_of(
        &mut self,
        src: &Src<'a>,
        color: bool,
        label: &str,
    ) -> Option<(Arc<Texture>, Val)> {
        let Src::Node { node, scope, .. } = src else {
            return None;
        };
        // A lone image: the texture itself, its tiling kept.
        let lone = matches!(node.name.as_str(), "image" | "tiledimage")
            && self.input(node, scope, "texcoord").is_none()
            && node.children.iter().filter(|c| c.name == "input").all(|c| {
                matches!(
                    attr(c, "name"),
                    "file"
                        | "uvtiling"
                        | "uvoffset"
                        | "default"
                        | "uaddressmode"
                        | "vaddressmode"
                        | "filtertype"
                ) && attr(c, "nodename").is_empty()
                    && attr(c, "interfacename").is_empty()
            });
        if lone && color {
            let (tex, _) = self.image(node)?;
            let tiling = self.const_input(node, scope, "uvtiling", &[1.0, 1.0]);
            let offset = self.const_input(node, scope, "uvoffset", &[0.0, 0.0]);
            let mut t = (*tex).clone();
            t.repeat = Vector2::new(tiling.at(0), tiling.at(1));
            t.offset = Vector2::new(offset.at(0), offset.at(1));
            return Some((Arc::new(t), Val::scalar(1.0)));
        }
        // Anything else: evaluated per texel.
        let mut fp = (0u32, 1.0f32);
        self.footprint(src, &mut fp, 0);
        let side = if fp.0 == 0 {
            256
        } else {
            ((fp.0 as f32 * fp.1.max(1.0)) as u32).clamp(16, 2048)
        };
        let mut texels = vec![[0.0f32; 4]; (side * side) as usize];
        let mut peak = 0.0f32;
        for y in 0..side {
            for x in 0..side {
                // Rows top first; V up.
                let uv = Vector2::new(
                    (x as f32 + 0.5) / side as f32,
                    1.0 - (y as f32 + 0.5) / side as f32,
                );
                let v = self.eval(src, uv, 0);
                let t = [
                    v.at(0),
                    v.at(1),
                    v.at(2),
                    if v.n == 4 {
                        v.at(3)
                    } else if v.n == 1 {
                        v.at(0)
                    } else {
                        1.0
                    },
                ];
                peak = peak.max(t[0]).max(t[1]).max(t[2]);
                texels[(y * side + x) as usize] = t;
            }
        }
        // Eight bits a channel: a colour brighter than 1 is stored over its
        // peak and the peak becomes the constant it multiplies.
        let scale = if color && peak > 1.0 { peak } else { 1.0 };
        let enc = |v: f32| -> u8 {
            let v = (v / scale).clamp(0.0, 1.0);
            let v = if color {
                if v <= 0.003_130_8 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                }
            } else {
                v
            };
            (v * 255.0 + 0.5) as u8
        };
        let mut data = Vec::with_capacity(texels.len() * 4);
        for t in &texels {
            data.extend_from_slice(&[
                enc(t[0]),
                enc(t[1]),
                enc(t[2]),
                ((t[3] / if color { 1.0 } else { scale }).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            ]);
        }
        let format = if color {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        };
        let mut tex = Texture::new(side, side, format, data);
        tex.wrap_s = TextureWrap::Repeat;
        tex.wrap_t = TextureWrap::Repeat;
        let _ = label;
        Some((Arc::new(tex), Val::scalar(scale)))
    }

    /// The shader node's input `name`, by the model's defaults.
    fn get(&mut self, shader: &'a Element, defaults: &[(&str, &[f32])], name: &str) -> Src<'a> {
        let root = self.doc.root_scope();
        self.input(shader, &root, name).unwrap_or_else(|| {
            let d = defaults
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| *v)
                .unwrap_or(&[0.0]);
            Src::Const(Val::of(d))
        })
    }

    fn shade(&mut self, shader: &'a Element) -> PhysicalMaterial {
        let mut m = PhysicalMaterial::default();
        match shader.name.as_str() {
            "standard_surface" => self.standard_surface(shader, &mut m),
            "open_pbr_surface" => self.open_pbr(shader, &mut m),
            "UsdPreviewSurface" => self.usd_preview(shader, &mut m),
            "gltf_pbr" => self.gltf_pbr(shader, &mut m),
            other => self.notes.push(format!(
                "shading model `{other}` is not read; a default material stands in"
            )),
        }
        m
    }

    fn sc(
        &mut self,
        sh: &'a Element,
        d: &[(&str, &[f32])],
        name: &str,
    ) -> (f32, Option<Arc<Texture>>) {
        let src = self.get(sh, d, name);
        self.scalar(&src, name)
    }

    fn col(
        &mut self,
        sh: &'a Element,
        d: &[(&str, &[f32])],
        name: &str,
    ) -> (Color, Option<Arc<Texture>>) {
        let src = self.get(sh, d, name);
        self.color(&src, name)
    }

    fn wt(
        &mut self,
        sh: &'a Element,
        d: &[(&str, &[f32])],
        weight: &str,
        color: &str,
        label: &str,
    ) -> (Color, Option<Arc<Texture>>) {
        let (w, c) = (self.get(sh, d, weight), self.get(sh, d, color));
        self.weighted(w, c, label)
    }

    /// A scalar input: its constant, or a baked map of it and 1.
    fn scalar(&mut self, src: &Src<'a>, label: &str) -> (f32, Option<Arc<Texture>>) {
        match src {
            Src::Const(v) => (v.at(0), None),
            node => match self.texture_of(node, false, label) {
                Some((t, k)) => (k.at(0), Some(t)),
                None => (0.0, None),
            },
        }
    }

    /// A colour input: its constant, or a map and the colour it multiplies.
    fn color(&mut self, src: &Src<'a>, label: &str) -> (Color, Option<Arc<Texture>>) {
        match src {
            Src::Const(v) => (Color::new(v.at(0), v.at(1), v.at(2)), None),
            node => match self.texture_of(node, true, label) {
                Some((t, k)) => (Color::new(k.at(0), k.at(1), k.at(2)), Some(t)),
                None => (Color::WHITE, None),
            },
        }
    }

    /// A weight times a colour, both perhaps textured: their product,
    /// baked when both are.
    fn weighted(
        &mut self,
        weight: Src<'a>,
        color: Src<'a>,
        label: &str,
    ) -> (Color, Option<Arc<Texture>>) {
        match (&weight, &color) {
            (Src::Const(w), _) => {
                let (c, t) = self.color(&color, label);
                (scale(c, w.at(0)), t)
            }
            (_, Src::Const(c)) => {
                let (w, t) = self.scalar(&weight, label);
                let c = scale(Color::new(c.at(0), c.at(1), c.at(2)), w);
                // A scalar map holds the weight in every channel: as a colour
                // map it tints by itself, which is the product wanted.
                (c, t.map(|t| relabel_srgb(&t)))
            }
            _ => {
                self.notes.push(format!("{label}: weight and colour both textured; the colour's map is used, the weight's mean is not applied"));
                self.color(&color, label)
            }
        }
    }

    fn normal(&mut self, shader: &'a Element, name: &str, m: &mut PhysicalMaterial) {
        let root = self.doc.root_scope();
        if let Some(src) = self.input(shader, &root, name)
            && let Src::Node { node, scope, .. } = src.clone()
        {
            let scale = if node.name == "normalmap" {
                self.const_input(node, &scope, "scale", &[1.0]).at(0)
            } else {
                1.0
            };
            let inner = if node.name == "normalmap" {
                self.input(node, &scope, "in")
            } else {
                Some(src)
            };
            if let Some(inner) = inner
                && let Some((t, _)) = self.texture_of(&inner, false, name)
            {
                m.normal_map = Some(t);
                m.normal_scale = Vector2::new(scale, scale);
            }
        }
    }

    fn standard_surface(&mut self, sh: &'a Element, m: &mut PhysicalMaterial) {
        let d = STANDARD_SURFACE;
        let (c, map) = self.wt(sh, d, "base", "base_color", "base_color");
        m.color = c;
        m.map = map;
        (m.metalness, m.metalness_map) = self.sc(sh, d, "metalness");
        (m.roughness, m.roughness_map) = self.sc(sh, d, "specular_roughness");
        m.ior = self.sc(sh, d, "specular_IOR").0;
        (m.specular_intensity, m.specular_intensity_map) = self.sc(sh, d, "specular");
        (m.specular_color, m.specular_color_map) = self.col(sh, d, "specular_color");
        (m.anisotropy, m.anisotropy_map) = self.sc(sh, d, "specular_anisotropy");
        m.anisotropy_rotation = self.sc(sh, d, "specular_rotation").0 * std::f32::consts::TAU;
        (m.transmission, m.transmission_map) = self.sc(sh, d, "transmission");
        m.attenuation_color = self.col(sh, d, "transmission_color").0;
        let depth = self.sc(sh, d, "transmission_depth").0;
        m.attenuation_distance = if depth > 0.0 { depth } else { f32::INFINITY };
        m.subsurface = self.sc(sh, d, "subsurface").0;
        if m.subsurface > 0.0 {
            let sc = self.col(sh, d, "subsurface_color").0;
            m.color = mix(m.color, sc, m.subsurface);
            let r = self.col(sh, d, "subsurface_radius").0;
            let k = self.sc(sh, d, "subsurface_scale").0;
            m.subsurface_radius = Vector3::new(r.r * k, r.g * k, r.b * k);
        }
        m.sheen = self.sc(sh, d, "sheen").0;
        (m.sheen_color, m.sheen_color_map) = self.col(sh, d, "sheen_color");
        (m.sheen_roughness, m.sheen_roughness_map) = self.sc(sh, d, "sheen_roughness");
        (m.clearcoat, m.clearcoat_map) = self.sc(sh, d, "coat");
        (m.clearcoat_roughness, m.clearcoat_roughness_map) = self.sc(sh, d, "coat_roughness");
        m.clearcoat_tint = self.col(sh, d, "coat_color").0;
        let film = self.sc(sh, d, "thin_film_thickness").0;
        if film > 0.0 {
            m.iridescence = 1.0;
            m.iridescence_ior = self.sc(sh, d, "thin_film_IOR").0;
            m.iridescence_thickness_range = [film, film];
        }
        let (e, emap) = self.wt(sh, d, "emission", "emission_color", "emission");
        m.emissive = e;
        m.emissive_intensity = 1.0;
        m.emissive_map = emap;
        let o = self.col(sh, d, "opacity").0;
        m.opacity = (o.r + o.g + o.b) / 3.0;
        if m.opacity < 1.0 {
            m.transparent = Some(true);
        }
        self.normal(sh, "normal", m);
        self.note_unsupported(
            sh,
            d,
            &[
                "diffuse_roughness",
                "transmission_scatter",
                "transmission_dispersion",
                "transmission_extra_roughness",
                "subsurface_anisotropy",
                "coat_anisotropy",
                "coat_rotation",
                "coat_IOR",
                "coat_affect_color",
                "coat_affect_roughness",
            ],
        );
    }

    fn open_pbr(&mut self, sh: &'a Element, m: &mut PhysicalMaterial) {
        let d = OPEN_PBR_SURFACE;
        let (c, map) = self.wt(sh, d, "base_weight", "base_color", "base_color");
        m.color = c;
        m.map = map;
        (m.metalness, m.metalness_map) = self.sc(sh, d, "base_metalness");
        (m.roughness, m.roughness_map) = self.sc(sh, d, "specular_roughness");
        m.ior = self.sc(sh, d, "specular_ior").0;
        (m.specular_intensity, m.specular_intensity_map) = self.sc(sh, d, "specular_weight");
        (m.specular_color, m.specular_color_map) = self.col(sh, d, "specular_color");
        m.anisotropy = self.sc(sh, d, "specular_roughness_anisotropy").0;
        (m.transmission, m.transmission_map) = self.sc(sh, d, "transmission_weight");
        m.attenuation_color = self.col(sh, d, "transmission_color").0;
        let depth = self.sc(sh, d, "transmission_depth").0;
        m.attenuation_distance = if depth > 0.0 { depth } else { f32::INFINITY };
        m.dispersion = self.sc(sh, d, "transmission_dispersion_scale").0;
        m.subsurface = self.sc(sh, d, "subsurface_weight").0;
        if m.subsurface > 0.0 {
            let sc = self.col(sh, d, "subsurface_color").0;
            m.color = mix(m.color, sc, m.subsurface);
            let r = self.col(sh, d, "subsurface_radius_scale").0;
            let k = self.sc(sh, d, "subsurface_radius").0;
            m.subsurface_radius = Vector3::new(r.r * k, r.g * k, r.b * k);
        }
        m.sheen = self.sc(sh, d, "fuzz_weight").0;
        (m.sheen_color, m.sheen_color_map) = self.col(sh, d, "fuzz_color");
        (m.sheen_roughness, m.sheen_roughness_map) = self.sc(sh, d, "fuzz_roughness");
        (m.clearcoat, m.clearcoat_map) = self.sc(sh, d, "coat_weight");
        (m.clearcoat_roughness, m.clearcoat_roughness_map) = self.sc(sh, d, "coat_roughness");
        m.clearcoat_tint = self.col(sh, d, "coat_color").0;
        m.iridescence = self.sc(sh, d, "thin_film_weight").0;
        if m.iridescence > 0.0 {
            m.iridescence_ior = self.sc(sh, d, "thin_film_ior").0;
            // OpenPBR's thickness is in micrometres.
            let t = self.sc(sh, d, "thin_film_thickness").0 * 1000.0;
            m.iridescence_thickness_range = [t, t];
        }
        let (e, emap) = self.wt(sh, d, "emission_luminance", "emission_color", "emission");
        m.emissive = e;
        m.emissive_intensity = 1.0;
        m.emissive_map = emap;
        m.opacity = self.sc(sh, d, "geometry_opacity").0;
        if m.opacity < 1.0 {
            m.transparent = Some(true);
        }
        self.normal(sh, "geometry_normal", m);
        self.note_unsupported(
            sh,
            d,
            &[
                "base_diffuse_roughness",
                "transmission_scatter",
                "transmission_scatter_anisotropy",
                "coat_ior",
                "coat_darkening",
                "coat_roughness_anisotropy",
                "emission_weight",
            ],
        );
    }

    fn usd_preview(&mut self, sh: &'a Element, m: &mut PhysicalMaterial) {
        let d = USD_PREVIEW_SURFACE;
        (m.color, m.map) = self.col(sh, d, "diffuseColor");
        (m.emissive, m.emissive_map) = self.col(sh, d, "emissiveColor");
        m.emissive_intensity = 1.0;
        if self.sc(sh, d, "useSpecularWorkflow").0 > 0.5 {
            m.metalness = 0.0;
            (m.specular_color, m.specular_color_map) = self.col(sh, d, "specularColor");
        } else {
            (m.metalness, m.metalness_map) = self.sc(sh, d, "metallic");
        }
        (m.roughness, m.roughness_map) = self.sc(sh, d, "roughness");
        (m.clearcoat, m.clearcoat_map) = self.sc(sh, d, "clearcoat");
        (m.clearcoat_roughness, m.clearcoat_roughness_map) = self.sc(sh, d, "clearcoatRoughness");
        m.opacity = self.sc(sh, d, "opacity").0;
        let threshold = self.sc(sh, d, "opacityThreshold").0;
        if threshold > 0.0 {
            m.alpha_test = threshold;
        } else if m.opacity < 1.0 {
            m.transparent = Some(true);
        }
        m.ior = self.sc(sh, d, "ior").0;
        self.normal(sh, "normal", m);
        self.note_unsupported(sh, d, &["displacement", "occlusion"]);
    }

    fn gltf_pbr(&mut self, sh: &'a Element, m: &mut PhysicalMaterial) {
        let d = GLTF_PBR;
        (m.color, m.map) = self.col(sh, d, "base_color");
        (m.metalness, m.metalness_map) = self.sc(sh, d, "metallic");
        (m.roughness, m.roughness_map) = self.sc(sh, d, "roughness");
        (m.transmission, m.transmission_map) = self.sc(sh, d, "transmission");
        (m.specular_intensity, m.specular_intensity_map) = self.sc(sh, d, "specular");
        (m.specular_color, m.specular_color_map) = self.col(sh, d, "specular_color");
        m.ior = self.sc(sh, d, "ior").0;
        m.opacity = self.sc(sh, d, "alpha").0;
        match self.sc(sh, d, "alpha_mode").0 as u32 {
            1 => m.alpha_test = self.sc(sh, d, "alpha_cutoff").0,
            2 => m.transparent = Some(true),
            _ => m.opacity = 1.0,
        }
        (m.iridescence, m.iridescence_map) = self.sc(sh, d, "iridescence");
        m.iridescence_ior = self.sc(sh, d, "iridescence_ior").0;
        let t = self.sc(sh, d, "iridescence_thickness").0;
        m.iridescence_thickness_range = [t, t];
        (m.sheen_color, m.sheen_color_map) = self.col(sh, d, "sheen_color");
        m.sheen = if m.sheen_color.r + m.sheen_color.g + m.sheen_color.b > 0.0 {
            1.0
        } else {
            0.0
        };
        (m.sheen_roughness, m.sheen_roughness_map) = self.sc(sh, d, "sheen_roughness");
        (m.clearcoat, m.clearcoat_map) = self.sc(sh, d, "clearcoat");
        (m.clearcoat_roughness, m.clearcoat_roughness_map) = self.sc(sh, d, "clearcoat_roughness");
        (m.emissive, m.emissive_map) = self.col(sh, d, "emissive");
        m.emissive_intensity = self.sc(sh, d, "emissive_strength").0;
        (m.thickness, m.thickness_map) = self.sc(sh, d, "thickness");
        m.attenuation_distance = self.sc(sh, d, "attenuation_distance").0;
        m.attenuation_color = self.col(sh, d, "attenuation_color").0;
        self.normal(sh, "normal", m);
        self.note_unsupported(
            sh,
            d,
            &[
                "occlusion",
                "dispersion",
                "anisotropy_strength",
                "anisotropy_rotation",
            ],
        );
    }

    /// Note inputs the document sets that the material has no slot for.
    fn note_unsupported(&mut self, sh: &'a Element, defaults: &[(&str, &[f32])], names: &[&str]) {
        for &n in names {
            let root = self.doc.root_scope();
            let Some(src) = self.input(sh, &root, n) else {
                continue;
            };
            let default = defaults
                .iter()
                .find(|(k, _)| *k == n)
                .map(|(_, v)| Val::of(v));
            if let (Src::Const(v), Some(d)) = (&src, default)
                && *v == d
            {
                continue;
            }
            self.notes.push(format!(
                "`{n}` has no counterpart in the material and is left out"
            ));
        }
    }
}

fn scale(c: Color, k: f32) -> Color {
    Color::new(c.r * k, c.g * k, c.b * k)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::new(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
    )
}

/// A scalar map reused as a colour map: the same texels, read as sRGB-encoded
/// so a linear weight stays linear once decoded.
fn relabel_srgb(t: &Arc<Texture>) -> Arc<Texture> {
    let mut c = (**t).clone();
    if c.format == TextureFormat::Rgba8Unorm {
        let data: Vec<u8> = c
            .data
            .iter()
            .enumerate()
            .map(|(i, &b)| {
                if i % 4 == 3 {
                    return 255;
                }
                let v = b as f32 / 255.0;
                let s = if v <= 0.003_130_8 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                (s * 255.0 + 0.5) as u8
            })
            .collect();
        c.data = Arc::new(data);
        c.format = TextureFormat::Rgba8UnormSrgb;
    }
    Arc::new(c)
}

include!("materialx_defaults.rs");
