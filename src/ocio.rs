//! OpenColorIO configs: a studio's colour pipeline, read and applied.
//!
//! A `config.ocio` names the colour spaces a pipeline uses, how each turns
//! into a shared reference, the view transforms (Filmic, AgX, ACES…) and the
//! displays they are seen on. Blender, Maya, Houdini and Nuke all read one;
//! with [`OcioConfig`] a render here is graded the same way: load the config,
//! ask for a [`Processor`] from the scene-linear space to a display and view,
//! and apply it to every pixel.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use threers::ocio::OcioConfig;
//! let config = OcioConfig::load("/path/to/config.ocio")?;
//! let p = config.display_view("Linear Rec.709", "sRGB", "AgX")?;
//! let mut rgb = [0.18f32, 0.18, 0.18];
//! p.apply(&mut rgb);
//! # Ok(()) }
//! ```
//!
//! Transforms read: `ColorSpaceTransform`, `GroupTransform`,
//! `MatrixTransform`, `ExponentTransform`, `ExponentWithLinearTransform`,
//! `LogTransform`, `LogAffineTransform`, `LogCameraTransform`,
//! `RangeTransform`, `AllocationTransform`, `CDLTransform`, `FileTransform`
//! (`.cube` 1D and 3D, `.spi1d`, `.spi3d`, `.spimtx`), and the
//! `BuiltinTransform`s for display encodings (sRGB, Rec.1886, Rec.2100 PQ and
//! HLG), ACES utility spaces (AP0/AP1, ACEScc, ACEScct) and the ACES 1.0 SDR
//! video output transform — each forward and inverse (3D LUTs and the ACES
//! output forward only). The other ACES output transforms (ACES 2.0, ACES 1.1
//! HDR and P3-limited) are not implemented: a processor that needs one is
//! refused by name rather than approximated. On Blender 5.1's config, 56 of
//! its 74 display/views and colour spaces match PyOpenColorIO 2.5 and the 18
//! others are refused (`tests/ocio.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

// --------------------------------------------------------------- YAML subset

/// The YAML OCIO configs use: block maps and sequences, flow `{}` and `[]`,
/// `!<Tag>`s, quoted and plain scalars, `|` / `>` text blocks.
#[derive(Debug, Clone, PartialEq)]
pub enum Yaml {
    Null,
    Str(String),
    Seq(Vec<Yaml>),
    Map(Vec<(String, Yaml)>),
    Tagged(String, Box<Yaml>),
}

impl Yaml {
    pub fn get(&self, k: &str) -> Option<&Yaml> {
        match self {
            Yaml::Map(m) => m.iter().find(|(key, _)| key == k).map(|(_, v)| v),
            Yaml::Tagged(_, v) => v.get(k),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Yaml::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn seq(&self) -> &[Yaml] {
        match self {
            Yaml::Seq(s) => s,
            Yaml::Tagged(_, v) => v.seq(),
            _ => &[],
        }
    }
    pub fn tag(&self) -> Option<&str> {
        match self {
            Yaml::Tagged(t, _) => Some(t),
            _ => None,
        }
    }
    fn floats(&self) -> Option<Vec<f64>> {
        match self {
            Yaml::Seq(s) => s
                .iter()
                .map(|v| v.str().and_then(|x| x.parse().ok()))
                .collect(),
            Yaml::Str(s) => s.parse().ok().map(|v| vec![v]),
            _ => None,
        }
    }
    fn f64(&self, k: &str) -> Option<f64> {
        self.get(k)
            .and_then(|v| v.str())
            .and_then(|s| s.parse().ok())
    }
}

struct Line<'a> {
    indent: usize,
    text: &'a str,
}

/// Strip a `#` comment that is not inside quotes.
fn strip_comment(s: &str) -> &str {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '"') | (None, '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '#') if i == 0 || s[..i].ends_with(' ') => return s[..i].trim_end(),
            _ => {}
        }
    }
    s.trim_end()
}

pub fn parse_yaml(src: &str) -> Result<Yaml, String> {
    let raw: Vec<&str> = src.lines().collect();
    let mut lines = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let l = raw[i];
        let text = strip_comment(l);
        if text.trim().is_empty() {
            i += 1;
            continue;
        }
        let indent = l.len() - l.trim_start().len();
        let t = text.trim_start();
        // A text block after `key: |` — skip its lines (more indented).
        if t.ends_with(": |") || t.ends_with(": >") || t.ends_with(": |-") || t.ends_with(": >-") {
            lines.push(Line { indent, text: t });
            i += 1;
            while i < raw.len()
                && (raw[i].trim().is_empty() || raw[i].len() - raw[i].trim_start().len() > indent)
            {
                i += 1;
            }
            continue;
        }
        lines.push(Line { indent, text: t });
        i += 1;
    }
    let mut at = 0;
    let v = block(&lines, &mut at, 0)?;
    Ok(v)
}

/// A block starting at `lines[*at]`, at indent `indent` or more.
fn block(lines: &[Line], at: &mut usize, indent: usize) -> Result<Yaml, String> {
    if *at >= lines.len() || lines[*at].indent < indent {
        return Ok(Yaml::Null);
    }
    let ind = lines[*at].indent;
    if lines[*at].text.starts_with("- ") || lines[*at].text == "-" {
        let mut items = Vec::new();
        while *at < lines.len()
            && lines[*at].indent == ind
            && (lines[*at].text.starts_with("- ") || lines[*at].text == "-")
        {
            let rest = lines[*at].text[1..].trim_start();
            let rest_col = ind + (lines[*at].text.len() - rest.len());
            *at += 1;
            items.push(seq_item(lines, at, rest, rest_col)?);
        }
        return Ok(Yaml::Seq(items));
    }
    let mut map = Vec::new();
    while *at < lines.len() && lines[*at].indent == ind && !lines[*at].text.starts_with("- ") {
        let text = lines[*at].text;
        *at += 1;
        let (k, v) = map_entry(lines, at, text, ind)?;
        map.push((k, v));
    }
    Ok(Yaml::Map(map))
}

/// One `key: value` line (and whatever nested block or flow continuation it
/// takes).
fn map_entry(
    lines: &[Line],
    at: &mut usize,
    text: &str,
    ind: usize,
) -> Result<(String, Yaml), String> {
    let colon = find_colon(text).ok_or_else(|| format!("expected `key:` in {text:?}"))?;
    let key = unquote(text[..colon].trim());
    let rest = text[colon + 1..].trim();
    Ok((key, value_after(lines, at, rest, ind)?))
}

fn value_after(lines: &[Line], at: &mut usize, rest: &str, ind: usize) -> Result<Yaml, String> {
    if rest.is_empty() {
        // A nested block, more indented — or a sequence at the same indent.
        if *at < lines.len()
            && (lines[*at].indent > ind
                || (lines[*at].indent == ind && lines[*at].text.starts_with("- ")))
        {
            let i = lines[*at].indent;
            return block(lines, at, i);
        }
        return Ok(Yaml::Null);
    }
    if rest.starts_with('|') || rest.starts_with('>') {
        return Ok(Yaml::Str(String::new()));
    }
    if let Some(after) = rest.strip_prefix("!<") {
        let end = after.find('>').ok_or("unterminated tag")?;
        let tag = after[..end].to_string();
        let tail = after[end + 1..].trim();
        let inner = if tail.is_empty() {
            value_after(lines, at, "", ind)?
        } else {
            value_after(lines, at, tail, ind)?
        };
        return Ok(Yaml::Tagged(tag, Box::new(inner)));
    }
    if rest.starts_with('{') || rest.starts_with('[') {
        let mut s = rest.to_string();
        while !balanced(&s) && *at < lines.len() {
            s.push(' ');
            s.push_str(lines[*at].text);
            *at += 1;
        }
        let mut p = 0;
        return flow(s.as_bytes(), &mut p);
    }
    Ok(Yaml::Str(unquote(rest)))
}

fn seq_item(lines: &[Line], at: &mut usize, rest: &str, col: usize) -> Result<Yaml, String> {
    if rest.is_empty() {
        if *at < lines.len() && lines[*at].indent > col.saturating_sub(2) {
            let i = lines[*at].indent;
            return block(lines, at, i);
        }
        return Ok(Yaml::Null);
    }
    if let Some(after) = rest.strip_prefix("!<") {
        let end = after.find('>').ok_or("unterminated tag")?;
        let tag = after[..end].to_string();
        let tail = after[end + 1..].trim();
        let inner = if tail.is_empty() {
            if *at < lines.len() && lines[*at].indent > col.saturating_sub(2) {
                let i = lines[*at].indent;
                block(lines, at, i)?
            } else {
                Yaml::Null
            }
        } else {
            value_after(lines, at, tail, col)?
        };
        return Ok(Yaml::Tagged(tag, Box::new(inner)));
    }
    if rest.starts_with('{') || rest.starts_with('[') || find_colon(rest).is_none() {
        return value_after(lines, at, rest, col);
    }
    // `- key: value` starts a map whose other keys sit at `col`.
    let mut map = Vec::new();
    let (k, v) = map_entry(lines, at, rest, col)?;
    map.push((k, v));
    while *at < lines.len() && lines[*at].indent == col && !lines[*at].text.starts_with("- ") {
        let text = lines[*at].text;
        *at += 1;
        map.push(map_entry(lines, at, text, col)?);
    }
    Ok(Yaml::Map(map))
}

fn find_colon(s: &str) -> Option<usize> {
    let mut quote = None;
    let b = s.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        match (quote, c) {
            (None, b'"') | (None, b'\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, b':') if i + 1 == b.len() || b[i + 1] == b' ' => return Some(i),
            (None, b'{') | (None, b'[') => return None,
            _ => {}
        }
    }
    None
}

fn balanced(s: &str) -> bool {
    let mut depth = 0i32;
    let mut quote = None;
    for c in s.chars() {
        match (quote, c) {
            (None, '"') | (None, '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '{') | (None, '[') => depth += 1,
            (None, '}') | (None, ']') => depth -= 1,
            _ => {}
        }
    }
    depth <= 0
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn flow(b: &[u8], p: &mut usize) -> Result<Yaml, String> {
    skip_ws(b, p);
    if *p >= b.len() {
        return Ok(Yaml::Null);
    }
    match b[*p] {
        b'{' => {
            *p += 1;
            let mut map = Vec::new();
            loop {
                skip_ws(b, p);
                if *p < b.len() && b[*p] == b'}' {
                    *p += 1;
                    return Ok(Yaml::Map(map));
                }
                let key = flow_scalar(b, p, true);
                skip_ws(b, p);
                if *p < b.len() && b[*p] == b':' {
                    *p += 1;
                }
                let v = flow(b, p)?;
                map.push((key, v));
                skip_ws(b, p);
                if *p < b.len() && b[*p] == b',' {
                    *p += 1;
                }
                if *p >= b.len() {
                    return Err("unterminated {".into());
                }
            }
        }
        b'[' => {
            *p += 1;
            let mut seq = Vec::new();
            loop {
                skip_ws(b, p);
                if *p < b.len() && b[*p] == b']' {
                    *p += 1;
                    return Ok(Yaml::Seq(seq));
                }
                seq.push(flow(b, p)?);
                skip_ws(b, p);
                if *p < b.len() && b[*p] == b',' {
                    *p += 1;
                }
                if *p >= b.len() {
                    return Err("unterminated [".into());
                }
            }
        }
        b'!' if b.get(*p + 1) == Some(&b'<') => {
            let start = *p + 2;
            let end = start
                + b[start..]
                    .iter()
                    .position(|&c| c == b'>')
                    .ok_or("unterminated tag")?;
            let tag = String::from_utf8_lossy(&b[start..end]).into_owned();
            *p = end + 1;
            Ok(Yaml::Tagged(tag, Box::new(flow(b, p)?)))
        }
        _ => Ok(Yaml::Str(flow_scalar(b, p, false))),
    }
}

fn skip_ws(b: &[u8], p: &mut usize) {
    while *p < b.len() && (b[*p] == b' ' || b[*p] == b'\t') {
        *p += 1;
    }
}

fn flow_scalar(b: &[u8], p: &mut usize, key: bool) -> String {
    skip_ws(b, p);
    if *p < b.len() && (b[*p] == b'"' || b[*p] == b'\'') {
        let q = b[*p];
        *p += 1;
        let s = *p;
        while *p < b.len() && b[*p] != q {
            *p += 1;
        }
        let out = String::from_utf8_lossy(&b[s..*p]).into_owned();
        *p += 1;
        return out;
    }
    let s = *p;
    while *p < b.len() && b[*p] != b',' && b[*p] != b'}' && b[*p] != b']' && !(key && b[*p] == b':')
    {
        *p += 1;
    }
    String::from_utf8_lossy(&b[s..*p]).trim().to_string()
}

// --------------------------------------------------------------- config

/// Why a config or a processor could not be had.
#[derive(Debug, Clone, PartialEq)]
pub enum OcioError {
    Parse(String),
    Io(String),
    /// A colour space, display or view the config does not have.
    Unknown(String),
    /// A transform this reader does not implement, named.
    Unsupported(String),
}

impl std::fmt::Display for OcioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OcioError::Parse(e) => write!(f, "OCIO config: {e}"),
            OcioError::Io(e) => write!(f, "OCIO: {e}"),
            OcioError::Unknown(e) => write!(f, "OCIO: no {e}"),
            OcioError::Unsupported(e) => write!(f, "OCIO: {e} is not supported"),
        }
    }
}

impl std::error::Error for OcioError {}

#[derive(Debug, Clone)]
struct Space {
    name: String,
    aliases: Vec<String>,
    display: bool,
    is_data: bool,
    to_ref: Option<Yaml>,
    from_ref: Option<Yaml>,
}

#[derive(Debug, Clone)]
struct ViewXf {
    from_scene: Option<Yaml>,
    to_scene: Option<Yaml>,
    from_display: Option<Yaml>,
    to_display: Option<Yaml>,
}

#[derive(Debug, Clone)]
struct View {
    name: String,
    view_transform: Option<String>,
    display_colorspace: Option<String>,
    colorspace: Option<String>,
}

/// A loaded `config.ocio`.
#[derive(Debug, Clone)]
pub struct OcioConfig {
    spaces: Vec<Space>,
    views: HashMap<String, ViewXf>,
    displays: Vec<(String, Vec<View>)>,
    roles: HashMap<String, String>,
    search: Vec<PathBuf>,
    default_view_transform: Option<String>,
}

impl OcioConfig {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(path: impl AsRef<Path>) -> Result<Self, OcioError> {
        let path = path.as_ref();
        let src = std::fs::read_to_string(path).map_err(|e| OcioError::Io(e.to_string()))?;
        Self::parse(&src, path.parent().unwrap_or(Path::new(".")))
    }

    /// A config's text, its LUTs found through `search_path` from `dir`.
    pub fn parse(src: &str, dir: &Path) -> Result<Self, OcioError> {
        let y = parse_yaml(src).map_err(OcioError::Parse)?;
        let search = y
            .get("search_path")
            .map(|s| match s {
                Yaml::Seq(v) => v
                    .iter()
                    .filter_map(|x| x.str().map(String::from))
                    .collect::<Vec<_>>(),
                Yaml::Str(s) => s.split(':').map(String::from).collect(),
                _ => Vec::new(),
            })
            .unwrap_or_default()
            .into_iter()
            .map(|p| dir.join(p))
            .chain(std::iter::once(dir.to_path_buf()))
            .collect();
        let mut spaces = Vec::new();
        for (key, display) in [("colorspaces", false), ("display_colorspaces", true)] {
            for cs in y.get(key).map(Yaml::seq).unwrap_or(&[]) {
                let aliases = cs
                    .get("aliases")
                    .map(|a| {
                        a.seq()
                            .iter()
                            .filter_map(|x| x.str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let (to, from) = if display {
                    (
                        cs.get("to_display_reference"),
                        cs.get("from_display_reference"),
                    )
                } else {
                    (
                        cs.get("to_scene_reference").or(cs.get("to_reference")),
                        cs.get("from_scene_reference").or(cs.get("from_reference")),
                    )
                };
                spaces.push(Space {
                    name: cs
                        .get("name")
                        .and_then(Yaml::str)
                        .unwrap_or_default()
                        .to_string(),
                    aliases,
                    display,
                    is_data: cs.get("isdata").and_then(Yaml::str) == Some("true"),
                    to_ref: to.cloned(),
                    from_ref: from.cloned(),
                });
            }
        }
        let mut views = HashMap::new();
        for vt in y.get("view_transforms").map(Yaml::seq).unwrap_or(&[]) {
            views.insert(
                vt.get("name")
                    .and_then(Yaml::str)
                    .unwrap_or_default()
                    .to_string(),
                ViewXf {
                    from_scene: vt
                        .get("from_scene_reference")
                        .or(vt.get("from_reference"))
                        .cloned(),
                    to_scene: vt
                        .get("to_scene_reference")
                        .or(vt.get("to_reference"))
                        .cloned(),
                    from_display: vt.get("from_display_reference").cloned(),
                    to_display: vt.get("to_display_reference").cloned(),
                },
            );
        }
        let mut displays = Vec::new();
        if let Some(Yaml::Map(m)) = y.get("displays") {
            for (name, list) in m {
                let vs = list
                    .seq()
                    .iter()
                    .map(|v| View {
                        name: v
                            .get("name")
                            .and_then(Yaml::str)
                            .unwrap_or_default()
                            .to_string(),
                        view_transform: v
                            .get("view_transform")
                            .and_then(Yaml::str)
                            .map(String::from),
                        display_colorspace: v
                            .get("display_colorspace")
                            .and_then(Yaml::str)
                            .map(String::from),
                        colorspace: v.get("colorspace").and_then(Yaml::str).map(String::from),
                    })
                    .collect();
                displays.push((name.clone(), vs));
            }
        }
        let roles = match y.get("roles") {
            Some(Yaml::Map(m)) => m
                .iter()
                .filter_map(|(k, v)| v.str().map(|s| (k.clone(), s.to_string())))
                .collect(),
            _ => HashMap::new(),
        };
        Ok(Self {
            spaces,
            views,
            displays,
            roles,
            search,
            default_view_transform: y
                .get("default_view_transform")
                .and_then(Yaml::str)
                .map(String::from),
        })
    }

    /// The colour spaces' names.
    pub fn colorspaces(&self) -> impl Iterator<Item = &str> {
        self.spaces.iter().map(|s| s.name.as_str())
    }

    /// Displays and their views, in the config's order.
    pub fn displays(&self) -> Vec<(&str, Vec<&str>)> {
        self.displays
            .iter()
            .map(|(d, v)| (d.as_str(), v.iter().map(|v| v.name.as_str()).collect()))
            .collect()
    }

    fn space(&self, name: &str) -> Result<&Space, OcioError> {
        let name = self.roles.get(name).map(String::as_str).unwrap_or(name);
        self.spaces
            .iter()
            .find(|s| s.name == name || s.aliases.iter().any(|a| a == name))
            .or_else(|| {
                self.spaces
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(name))
            })
            .ok_or_else(|| OcioError::Unknown(format!("colour space {name:?}")))
    }

    /// From colour space `src` to `dst`.
    pub fn processor(&self, src: &str, dst: &str) -> Result<Processor, OcioError> {
        let mut ops = Vec::new();
        self.convert(src, dst, &mut ops, 0)?;
        Ok(Processor { ops })
    }

    /// From colour space `src` to `display` through its `view`.
    pub fn display_view(
        &self,
        src: &str,
        display: &str,
        view: &str,
    ) -> Result<Processor, OcioError> {
        let views = &self
            .displays
            .iter()
            .find(|(d, _)| d == display)
            .ok_or_else(|| OcioError::Unknown(format!("display {display:?}")))?
            .1;
        let v = views
            .iter()
            .find(|v| v.name == view)
            .ok_or_else(|| OcioError::Unknown(format!("view {view:?} of {display:?}")))?;
        let mut ops = Vec::new();
        if let Some(cs) = &v.colorspace {
            self.convert(src, cs, &mut ops, 0)?;
            return Ok(Processor { ops });
        }
        let s = self.space(src)?;
        if s.is_data {
            return Ok(Processor { ops });
        }
        self.enter_reference(s, &mut ops, 0)?;
        let vt_name = v
            .view_transform
            .as_deref()
            .ok_or_else(|| OcioError::Unknown(format!("view transform of {view:?}")))?;
        let vt = self
            .views
            .get(vt_name)
            .ok_or_else(|| OcioError::Unknown(format!("view transform {vt_name:?}")))?;
        if !s.display {
            match (&vt.from_scene, &vt.to_scene) {
                (Some(t), _) => self.transform(t, false, &mut ops, 0)?,
                (None, Some(t)) => self.transform(t, true, &mut ops, 0)?,
                _ => {
                    return Err(OcioError::Unsupported(format!(
                        "view transform {vt_name:?} without a scene side"
                    )))
                }
            }
        } else {
            match (&vt.from_display, &vt.to_display) {
                (Some(t), _) => self.transform(t, false, &mut ops, 0)?,
                (None, Some(t)) => self.transform(t, true, &mut ops, 0)?,
                _ => {}
            }
        }
        let dcs = self.space(v.display_colorspace.as_deref().unwrap_or(display))?;
        self.leave_reference(dcs, &mut ops, 0)?;
        Ok(Processor { ops })
    }

    fn enter_reference(&self, s: &Space, ops: &mut Vec<Op>, depth: u32) -> Result<(), OcioError> {
        match (&s.to_ref, &s.from_ref) {
            (Some(t), _) => self.transform(t, false, ops, depth),
            (None, Some(t)) => self.transform(t, true, ops, depth),
            _ => Ok(()),
        }
    }

    fn leave_reference(&self, s: &Space, ops: &mut Vec<Op>, depth: u32) -> Result<(), OcioError> {
        match (&s.from_ref, &s.to_ref) {
            (Some(t), _) => self.transform(t, false, ops, depth),
            (None, Some(t)) => self.transform(t, true, ops, depth),
            _ => Ok(()),
        }
    }

    fn convert(
        &self,
        src: &str,
        dst: &str,
        ops: &mut Vec<Op>,
        depth: u32,
    ) -> Result<(), OcioError> {
        if depth > 32 {
            return Err(OcioError::Parse(
                "colour space transforms nest too deep".into(),
            ));
        }
        let (a, b) = (self.space(src)?, self.space(dst)?);
        if a.is_data || b.is_data || a.name == b.name {
            return Ok(());
        }
        self.enter_reference(a, ops, depth + 1)?;
        if a.display != b.display {
            // Across the two references, through the default view transform.
            let name = self
                .default_view_transform
                .clone()
                .or_else(|| self.views.keys().next().cloned())
                .unwrap_or_default();
            let vt = self
                .views
                .get(&name)
                .ok_or_else(|| OcioError::Unknown("default view transform".into()))?;
            let (fwd, inv) = (&vt.from_scene, &vt.to_scene);
            match (a.display, fwd, inv) {
                (false, Some(t), _) => self.transform(t, false, ops, depth + 1)?,
                (false, None, Some(t)) => self.transform(t, true, ops, depth + 1)?,
                (true, _, Some(t)) => self.transform(t, false, ops, depth + 1)?,
                (true, Some(t), None) => self.transform(t, true, ops, depth + 1)?,
                _ => {
                    return Err(OcioError::Unsupported(
                        "crossing between scene and display references".into(),
                    ))
                }
            }
        }
        self.leave_reference(b, ops, depth + 1)
    }

    /// Append the ops of transform `t` (inverted when `inv`) to `ops`.
    fn transform(
        &self,
        t: &Yaml,
        inv: bool,
        ops: &mut Vec<Op>,
        depth: u32,
    ) -> Result<(), OcioError> {
        let dir_inverse = t.get("direction").and_then(Yaml::str) == Some("inverse");
        let inv = inv ^ dir_inverse;
        let tag = t.tag().unwrap_or("");
        let start = ops.len();
        match tag {
            "GroupTransform" => {
                let children = t.get("children").map(Yaml::seq).unwrap_or(&[]);
                if inv {
                    for c in children.iter().rev() {
                        self.transform(c, true, ops, depth + 1)?;
                    }
                } else {
                    for c in children {
                        self.transform(c, false, ops, depth + 1)?;
                    }
                }
                return Ok(());
            }
            "ColorSpaceTransform" => {
                let (src, dst) = (
                    t.get("src").and_then(Yaml::str).unwrap_or(""),
                    t.get("dst").and_then(Yaml::str).unwrap_or(""),
                );
                let (src, dst) = if inv { (dst, src) } else { (src, dst) };
                return self.convert(src, dst, ops, depth + 1);
            }
            "MatrixTransform" => {
                let m = t
                    .get("matrix")
                    .and_then(Yaml::floats)
                    .unwrap_or_else(identity16);
                let off = t
                    .get("offset")
                    .and_then(Yaml::floats)
                    .unwrap_or_else(|| vec![0.0; 4]);
                let mut a = [[0.0f64; 4]; 3];
                for r in 0..3 {
                    for c in 0..3 {
                        a[r][c] = m[r * 4 + c];
                    }
                    a[r][3] = off[r];
                }
                ops.push(Op::Matrix(if inv { invert_affine(&a) } else { a }));
            }
            "ExponentTransform" => {
                let v = t
                    .get("value")
                    .and_then(Yaml::floats)
                    .unwrap_or_else(|| vec![1.0]);
                let g = [v[0], *v.get(1).unwrap_or(&v[0]), *v.get(2).unwrap_or(&v[0])];
                let mirror = t.get("style").and_then(Yaml::str) == Some("mirror");
                ops.push(Op::Exponent {
                    gamma: if inv { g.map(|x| 1.0 / x) } else { g },
                    mirror,
                });
            }
            "ExponentWithLinearTransform" => {
                let g = t
                    .get("gamma")
                    .and_then(Yaml::floats)
                    .unwrap_or_else(|| vec![1.0]);
                let o = t
                    .get("offset")
                    .and_then(Yaml::floats)
                    .unwrap_or_else(|| vec![0.0]);
                let g3 = [g[0], *g.get(1).unwrap_or(&g[0]), *g.get(2).unwrap_or(&g[0])];
                let o3 = [o[0], *o.get(1).unwrap_or(&o[0]), *o.get(2).unwrap_or(&o[0])];
                ops.push(Op::MonCurve {
                    gamma: g3,
                    offset: o3,
                    inverse: inv,
                });
            }
            "LogTransform" => {
                let base = t.f64("base").unwrap_or(2.0);
                ops.push(Op::LogAffine {
                    base,
                    log_slope: [1.0; 3],
                    log_offset: [0.0; 3],
                    lin_slope: [1.0; 3],
                    lin_offset: [0.0; 3],
                    inverse: inv,
                });
            }
            "LogAffineTransform" | "LogCameraTransform" => {
                let f3 = |k: &str, d: f64| {
                    t.get(k)
                        .and_then(Yaml::floats)
                        .map(|v| [v[0], *v.get(1).unwrap_or(&v[0]), *v.get(2).unwrap_or(&v[0])])
                        .unwrap_or([d; 3])
                };
                let base = t.f64("base").unwrap_or(2.0);
                let (ls, lo, ns, no) = (
                    f3("logSideSlope", 1.0),
                    f3("logSideOffset", 0.0),
                    f3("linSideSlope", 1.0),
                    f3("linSideOffset", 0.0),
                );
                if tag == "LogCameraTransform" {
                    let brk = f3("linSideBreak", 0.0);
                    ops.push(Op::LogCamera {
                        base,
                        log_slope: ls,
                        log_offset: lo,
                        lin_slope: ns,
                        lin_offset: no,
                        lin_break: brk,
                        inverse: inv,
                    });
                } else {
                    ops.push(Op::LogAffine {
                        base,
                        log_slope: ls,
                        log_offset: lo,
                        lin_slope: ns,
                        lin_offset: no,
                        inverse: inv,
                    });
                }
            }
            "RangeTransform" => {
                let (imin, imax, omin, omax) = (
                    t.f64("min_in_value"),
                    t.f64("max_in_value"),
                    t.f64("min_out_value"),
                    t.f64("max_out_value"),
                );
                let r = Op::Range {
                    imin,
                    imax,
                    omin,
                    omax,
                };
                ops.push(if inv { r.inverse_range() } else { r });
            }
            "AllocationTransform" => {
                let vars = t
                    .get("vars")
                    .and_then(Yaml::floats)
                    .unwrap_or_else(|| vec![0.0, 1.0]);
                let lg2 = t.get("allocation").and_then(Yaml::str) == Some("lg2");
                let (lo, hi) = (vars[0], *vars.get(1).unwrap_or(&1.0));
                let mut fwd = Vec::new();
                if lg2 {
                    let off = *vars.get(2).unwrap_or(&0.0);
                    if off != 0.0 {
                        fwd.push(Op::Matrix([
                            [1.0, 0.0, 0.0, off],
                            [0.0, 1.0, 0.0, off],
                            [0.0, 0.0, 1.0, off],
                        ]));
                    }
                    fwd.push(Op::LogAffine {
                        base: 2.0,
                        log_slope: [1.0; 3],
                        log_offset: [0.0; 3],
                        lin_slope: [1.0; 3],
                        lin_offset: [0.0; 3],
                        inverse: false,
                    });
                }
                let s = 1.0 / (hi - lo);
                fwd.push(Op::Matrix([
                    [s, 0.0, 0.0, -lo * s],
                    [0.0, s, 0.0, -lo * s],
                    [0.0, 0.0, s, -lo * s],
                ]));
                if inv {
                    for o in fwd.into_iter().rev() {
                        ops.push(o.inverse()?);
                    }
                } else {
                    ops.extend(fwd);
                }
            }
            "CDLTransform" => {
                let f3 = |k: &str, d: f64| {
                    t.get(k)
                        .and_then(Yaml::floats)
                        .map(|v| [v[0], v[1], v[2]])
                        .unwrap_or([d; 3])
                };
                let sat = t.f64("sat").unwrap_or(1.0);
                let op = Op::Cdl {
                    slope: f3("slope", 1.0),
                    offset: f3("offset", 0.0),
                    power: f3("power", 1.0),
                    sat,
                };
                ops.push(if inv { op.inverse()? } else { op });
            }
            "FileTransform" => {
                let file = t.get("src").and_then(Yaml::str).unwrap_or("");
                let interp = t.get("interpolation").and_then(Yaml::str).unwrap_or("best");
                let op = self.lut(file, interp)?;
                ops.push(if inv { op.inverse()? } else { op });
            }
            "BuiltinTransform" => {
                let style = t.get("style").and_then(Yaml::str).unwrap_or("");
                let fwd = builtin(style)?;
                if inv {
                    for o in fwd.into_iter().rev() {
                        ops.push(o.inverse()?);
                    }
                } else {
                    ops.extend(fwd);
                }
            }
            other => return Err(OcioError::Unsupported(format!("transform {other}"))),
        }
        debug_assert!(ops.len() >= start);
        Ok(())
    }

    fn lut(&self, file: &str, interp: &str) -> Result<Op, OcioError> {
        let path = self
            .search
            .iter()
            .map(|d| d.join(file))
            .find(|p| p.exists())
            .ok_or_else(|| OcioError::Io(format!("LUT {file} not found on the search path")))?;
        let text =
            std::fs::read_to_string(&path).map_err(|e| OcioError::Io(format!("{file}: {e}")))?;
        let lower = file.to_ascii_lowercase();
        if lower.ends_with(".spi1d") {
            parse_spi1d(&text)
        } else if lower.ends_with(".spimtx") {
            let v: Vec<f64> = text
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            if v.len() < 12 {
                return Err(OcioError::Parse(format!("{file}: short matrix")));
            }
            Ok(Op::Matrix([
                [v[0], v[1], v[2], v[3] / 65535.0],
                [v[4], v[5], v[6], v[7] / 65535.0],
                [v[8], v[9], v[10], v[11] / 65535.0],
            ]))
        } else if lower.ends_with(".cube") {
            parse_cube(&text, interp)
        } else if lower.ends_with(".spi3d") {
            parse_spi3d(&text, interp)
        } else {
            Err(OcioError::Unsupported(format!("LUT format of {file}")))
        }
    }
}

fn identity16() -> Vec<f64> {
    vec![
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

// --------------------------------------------------------------- ops

/// One step of a processor.
#[derive(Debug, Clone)]
enum Op {
    /// 3×4 affine: rows of `[m0, m1, m2, offset]`.
    Matrix([[f64; 4]; 3]),
    Exponent {
        gamma: [f64; 3],
        mirror: bool,
    },
    /// OCIO's "moncurve": a power with a linear toe (sRGB's shape).
    MonCurve {
        gamma: [f64; 3],
        offset: [f64; 3],
        inverse: bool,
    },
    LogAffine {
        base: f64,
        log_slope: [f64; 3],
        log_offset: [f64; 3],
        lin_slope: [f64; 3],
        lin_offset: [f64; 3],
        inverse: bool,
    },
    LogCamera {
        base: f64,
        log_slope: [f64; 3],
        log_offset: [f64; 3],
        lin_slope: [f64; 3],
        lin_offset: [f64; 3],
        lin_break: [f64; 3],
        inverse: bool,
    },
    Range {
        imin: Option<f64>,
        imax: Option<f64>,
        omin: Option<f64>,
        omax: Option<f64>,
    },
    Cdl {
        slope: [f64; 3],
        offset: [f64; 3],
        power: [f64; 3],
        sat: f64,
    },
    /// A 1D LUT per channel over `[lo, hi]` of input, and whether inverted.
    Lut1d {
        lo: f64,
        hi: f64,
        table: Vec<[f64; 3]>,
        inverse: bool,
    },
    /// An n³ LUT over [0, 1], red fastest, tetrahedral or trilinear.
    Lut3d {
        n: usize,
        table: Vec<[f64; 3]>,
        tetrahedral: bool,
    },
    /// ST 2084 (PQ), linear 1.0 = 100 nits.
    Pq {
        inverse: bool,
    },
    /// OCIO's `REC2100_SURROUND`: RGB scaled by `Y^(γ−1)`, Y the Rec.2020
    /// luminance (the HLG system gamma, or its inverse).
    Surround {
        gamma: f64,
    },
    /// The HLG OETF on `E = x/3`, mirrored for negatives, as OCIO's
    /// built-in lays it out.
    Hlg {
        inverse: bool,
    },
    /// ACEScc's curve, code value to linear (forward), clamped to the code
    /// range [−0.36, 1.5] as OCIO's built-in does.
    AcesCc {
        inverse: bool,
    },
    /// ACES 1.0 SDR video, ACES2065-1 to XYZ D65 (forward only).
    Aces1SdrVideo,
}

impl Op {
    fn inverse_range(self) -> Op {
        match self {
            Op::Range {
                imin,
                imax,
                omin,
                omax,
            } => Op::Range {
                imin: omin,
                imax: omax,
                omin: imin,
                omax: imax,
            },
            o => o,
        }
    }

    fn inverse(self) -> Result<Op, OcioError> {
        Ok(match self {
            Op::Matrix(m) => Op::Matrix(invert_affine(&m)),
            Op::Exponent { gamma, mirror } => Op::Exponent {
                gamma: gamma.map(|g| 1.0 / g),
                mirror,
            },
            Op::MonCurve {
                gamma,
                offset,
                inverse,
            } => Op::MonCurve {
                gamma,
                offset,
                inverse: !inverse,
            },
            Op::LogAffine {
                base,
                log_slope,
                log_offset,
                lin_slope,
                lin_offset,
                inverse,
            } => Op::LogAffine {
                base,
                log_slope,
                log_offset,
                lin_slope,
                lin_offset,
                inverse: !inverse,
            },
            Op::LogCamera {
                base,
                log_slope,
                log_offset,
                lin_slope,
                lin_offset,
                lin_break,
                inverse,
            } => Op::LogCamera {
                base,
                log_slope,
                log_offset,
                lin_slope,
                lin_offset,
                lin_break,
                inverse: !inverse,
            },
            r @ Op::Range { .. } => r.inverse_range(),
            Op::Lut1d {
                lo,
                hi,
                table,
                inverse,
            } => Op::Lut1d {
                lo,
                hi,
                table,
                inverse: !inverse,
            },
            Op::Pq { inverse } => Op::Pq { inverse: !inverse },
            Op::Surround { gamma } => Op::Surround { gamma: 1.0 / gamma },
            Op::Hlg { inverse } => Op::Hlg { inverse: !inverse },
            Op::AcesCc { inverse } => Op::AcesCc { inverse: !inverse },
            Op::Cdl { .. } => return Err(OcioError::Unsupported("an inverse CDLTransform".into())),
            Op::Aces1SdrVideo => {
                return Err(OcioError::Unsupported(
                    "the inverse ACES 1.0 output transform".into(),
                ))
            }
            Op::Lut3d { .. } => return Err(OcioError::Unsupported("an inverse 3D LUT".into())),
        })
    }

    fn apply(&self, c: &mut [f64; 3]) {
        match self {
            Op::Matrix(m) => {
                let v = *c;
                for r in 0..3 {
                    c[r] = m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2] + m[r][3];
                }
            }
            Op::Exponent { gamma, mirror } => {
                for i in 0..3 {
                    c[i] = if *mirror {
                        c[i].signum() * c[i].abs().powf(gamma[i])
                    } else {
                        c[i].max(0.0).powf(gamma[i])
                    };
                }
            }
            Op::MonCurve {
                gamma,
                offset,
                inverse,
            } => {
                for i in 0..3 {
                    c[i] = moncurve(c[i], gamma[i], offset[i], *inverse);
                }
            }
            Op::LogAffine {
                base,
                log_slope,
                log_offset,
                lin_slope,
                lin_offset,
                inverse,
            } => {
                for i in 0..3 {
                    c[i] = if !*inverse {
                        log_slope[i]
                            * (lin_slope[i] * c[i] + lin_offset[i])
                                .max(f64::MIN_POSITIVE)
                                .log(*base)
                            + log_offset[i]
                    } else {
                        (base.powf((c[i] - log_offset[i]) / log_slope[i]) - lin_offset[i])
                            / lin_slope[i]
                    };
                }
            }
            Op::LogCamera {
                base,
                log_slope,
                log_offset,
                lin_slope,
                lin_offset,
                lin_break,
                inverse,
            } => {
                for i in 0..3 {
                    let ln_b = base.ln();
                    // The linear segment meets the log one at the break, value
                    // and slope.
                    let k = log_slope[i] * lin_slope[i]
                        / ((lin_slope[i] * lin_break[i] + lin_offset[i]) * ln_b);
                    let at_break = log_slope[i]
                        * (lin_slope[i] * lin_break[i] + lin_offset[i]).log(*base)
                        + log_offset[i];
                    let b = at_break - k * lin_break[i];
                    c[i] = if !*inverse {
                        if c[i] <= lin_break[i] {
                            k * c[i] + b
                        } else {
                            log_slope[i] * (lin_slope[i] * c[i] + lin_offset[i]).log(*base)
                                + log_offset[i]
                        }
                    } else if c[i] <= at_break {
                        (c[i] - b) / k
                    } else {
                        (base.powf((c[i] - log_offset[i]) / log_slope[i]) - lin_offset[i])
                            / lin_slope[i]
                    };
                }
            }
            Op::Range {
                imin,
                imax,
                omin,
                omax,
            } => {
                for v in c.iter_mut() {
                    match (imin, imax, omin, omax) {
                        (Some(a), Some(b), Some(x), Some(y)) => {
                            let s = (y - x) / (b - a);
                            *v = ((*v - a) * s + x).clamp(x.min(*y), x.max(*y));
                        }
                        (Some(a), _, Some(x), _) => *v = (*v - a + x).max(*x),
                        (_, Some(b), _, Some(y)) => *v = (*v - b + y).min(*y),
                        _ => {}
                    }
                }
            }
            Op::Cdl {
                slope,
                offset,
                power,
                sat,
            } => {
                for i in 0..3 {
                    c[i] = (c[i] * slope[i] + offset[i]).clamp(0.0, 1.0).powf(power[i]);
                }
                let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                for v in c.iter_mut() {
                    *v = (l + sat * (*v - l)).clamp(0.0, 1.0);
                }
            }
            Op::Lut1d {
                lo,
                hi,
                table,
                inverse,
            } => {
                for (i, v) in c.iter_mut().enumerate() {
                    *v = if !*inverse {
                        lut1d(table, *lo, *hi, i, *v)
                    } else {
                        lut1d_inverse(table, *lo, *hi, i, *v)
                    };
                }
            }
            Op::Lut3d {
                n,
                table,
                tetrahedral,
            } => *c = lut3d(table, *n, *c, *tetrahedral),
            Op::Pq { inverse } => {
                for v in c.iter_mut() {
                    *v = pq(*v, *inverse);
                }
            }
            Op::Surround { gamma } => {
                let y = (0.2627 * c[0] + 0.6780 * c[1] + 0.0593 * c[2]).max(1e-4);
                let k = y.powf(gamma - 1.0);
                for v in c.iter_mut() {
                    *v *= k;
                }
            }
            Op::Hlg { inverse } => {
                for v in c.iter_mut() {
                    *v = v.signum() * hlg(v.abs(), *inverse);
                }
            }
            Op::AcesCc { inverse } => {
                for v in c.iter_mut() {
                    *v = acescc(*v, *inverse);
                }
            }
            Op::Aces1SdrVideo => *c = crate::math::aces::aces_1_sdr_video_xyz(*c),
        }
    }
}

fn moncurve(x: f64, g: f64, o: f64, inverse: bool) -> f64 {
    // OCIO's moncurve: a power above a break, a line below it, meeting in
    // value and slope (sRGB with g 2.4, o 0.055).
    if !inverse {
        // Encoded to linear.
        if x > brk_enc(g, o) {
            ((x + o) / (1.0 + o)).powf(g)
        } else {
            x / slope_dec(g, o)
        }
    } else if x > brk_lin(g, o) {
        // Linear to encoded.
        (1.0 + o) * x.powf(1.0 / g) - o
    } else {
        x * slope_dec(g, o)
    }
}

/// The moncurve's break on the encoded side, and on the linear side, and its
/// linear segment's slope (linear = encoded / slope).
fn brk_enc(g: f64, o: f64) -> f64 {
    o / (g - 1.0)
}
fn brk_lin(g: f64, o: f64) -> f64 {
    (o * g / ((g - 1.0) * (1.0 + o))).powf(g)
}
fn slope_dec(g: f64, o: f64) -> f64 {
    brk_enc(g, o) / brk_lin(g, o)
}

fn pq(v: f64, inverse: bool) -> f64 {
    let (m1, m2, c1, c2, c3) = (0.1593017578125, 78.84375, 0.8359375, 18.8515625, 18.6875);
    if !inverse {
        // Linear (1.0 = 100 nits) to PQ code value.
        let y = (v * 100.0 / 10000.0).max(0.0);
        let p = y.powf(m1);
        ((c1 + c2 * p) / (1.0 + c3 * p)).powf(m2)
    } else {
        let e = v.max(0.0).powf(1.0 / m2);
        let y = ((e - c1).max(0.0) / (c2 - c3 * e)).powf(1.0 / m1);
        y * 10000.0 / 100.0
    }
}

fn hlg(x: f64, inverse: bool) -> f64 {
    let (a, b, c) = (0.17883277, 0.28466892, 0.55991073);
    if !inverse {
        let e = x / 3.0;
        if e <= 1.0 / 12.0 {
            (3.0 * e).sqrt()
        } else {
            a * (12.0 * e - b).ln() + c
        }
    } else if x <= 0.5 {
        x * x
    } else {
        3.0 * (((x - c) / a).exp() + b) / 12.0
    }
}

fn acescc(x: f64, inverse: bool) -> f64 {
    let toe = (9.72 - 15.0) / 17.52;
    let lin = |v: f64| {
        if v < toe {
            (2f64.powf(v * 17.52 - 9.72) - 2f64.powi(-16)) * 2.0
        } else {
            2f64.powf(v * 17.52 - 9.72)
        }
    };
    if !inverse {
        lin(x.clamp(-0.36, 1.5))
    } else {
        let v = x.clamp(lin(-0.36), lin(1.5));
        if v < 2f64.powi(-15) {
            ((v * 0.5 + 2f64.powi(-16)).log2() + 9.72) / 17.52
        } else {
            (v.log2() + 9.72) / 17.52
        }
    }
}

fn lut1d(t: &[[f64; 3]], lo: f64, hi: f64, ch: usize, x: f64) -> f64 {
    let n = t.len();
    let f = ((x - lo) / (hi - lo) * (n - 1) as f64).clamp(0.0, (n - 1) as f64);
    let i = (f.floor() as usize).min(n - 2);
    let w = f - i as f64;
    t[i][ch] * (1.0 - w) + t[i + 1][ch] * w
}

fn lut1d_inverse(t: &[[f64; 3]], lo: f64, hi: f64, ch: usize, y: f64) -> f64 {
    let n = t.len();
    let rising = t[n - 1][ch] >= t[0][ch];
    let first = t[0][ch];
    let last = t[n - 1][ch];
    let y = if rising {
        y.clamp(first, last)
    } else {
        y.clamp(last, first)
    };
    let mut a = 0usize;
    let mut b = n - 1;
    while b - a > 1 {
        let m = (a + b) / 2;
        if (t[m][ch] <= y) == rising {
            a = m;
        } else {
            b = m;
        }
    }
    let (ya, yb) = (t[a][ch], t[b][ch]);
    let w = if yb != ya {
        ((y - ya) / (yb - ya)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    lo + (a as f64 + w) / (n - 1) as f64 * (hi - lo)
}

fn lut3d(t: &[[f64; 3]], n: usize, c: [f64; 3], tet: bool) -> [f64; 3] {
    let m = (n - 1) as f64;
    let p = c.map(|v| (v.clamp(0.0, 1.0)) * m);
    let i = p.map(|v| (v.floor() as usize).min(n - 2));
    let f = [p[0] - i[0] as f64, p[1] - i[1] as f64, p[2] - i[2] as f64];
    let at = |r: usize, g: usize, b: usize| t[(b * n + g) * n + r];
    let (r0, g0, b0) = (i[0], i[1], i[2]);
    let (r1, g1, b1) = (r0 + 1, g0 + 1, b0 + 1);
    let mut out = [0.0; 3];
    if !tet {
        for (k, o) in out.iter_mut().enumerate() {
            let l = |a: f64, b: f64, w: f64| a + (b - a) * w;
            let c00 = l(at(r0, g0, b0)[k], at(r1, g0, b0)[k], f[0]);
            let c10 = l(at(r0, g1, b0)[k], at(r1, g1, b0)[k], f[0]);
            let c01 = l(at(r0, g0, b1)[k], at(r1, g0, b1)[k], f[0]);
            let c11 = l(at(r0, g1, b1)[k], at(r1, g1, b1)[k], f[0]);
            *o = l(l(c00, c10, f[1]), l(c01, c11, f[1]), f[2]);
        }
        return out;
    }
    let (fr, fg, fb) = (f[0], f[1], f[2]);
    let c000 = at(r0, g0, b0);
    let c111 = at(r1, g1, b1);
    let (a, b, w) = if fr > fg {
        if fg > fb {
            (
                at(r1, g0, b0),
                at(r1, g1, b0),
                [1.0 - fr, fr - fg, fg - fb, fb],
            )
        } else if fr > fb {
            (
                at(r1, g0, b0),
                at(r1, g0, b1),
                [1.0 - fr, fr - fb, fb - fg, fg],
            )
        } else {
            (
                at(r0, g0, b1),
                at(r1, g0, b1),
                [1.0 - fb, fb - fr, fr - fg, fg],
            )
        }
    } else if fb > fg {
        (
            at(r0, g0, b1),
            at(r0, g1, b1),
            [1.0 - fb, fb - fg, fg - fr, fr],
        )
    } else if fb > fr {
        (
            at(r0, g1, b0),
            at(r0, g1, b1),
            [1.0 - fg, fg - fb, fb - fr, fr],
        )
    } else {
        (
            at(r0, g1, b0),
            at(r1, g1, b0),
            [1.0 - fg, fg - fr, fr - fb, fb],
        )
    };
    for k in 0..3 {
        out[k] = w[0] * c000[k] + w[1] * a[k] + w[2] * b[k] + w[3] * c111[k];
    }
    out
}

fn parse_spi1d(text: &str) -> Result<Op, OcioError> {
    let (mut lo, mut hi, mut comps) = (0.0, 1.0, 1usize);
    let mut table = Vec::new();
    let mut in_data = false;
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        if let Some(r) = l.strip_prefix("From") {
            let v: Vec<f64> = r
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            if v.len() == 2 {
                (lo, hi) = (v[0], v[1]);
            }
        } else if let Some(r) = l.strip_prefix("Components") {
            comps = r.trim().parse().unwrap_or(1);
        } else if l.starts_with('{') {
            in_data = true;
        } else if l.starts_with('}') {
            in_data = false;
        } else if in_data {
            let v: Vec<f64> = l
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            if v.is_empty() {
                continue;
            }
            table.push(if comps == 1 || v.len() < 3 {
                [v[0]; 3]
            } else {
                [v[0], v[1], v[2]]
            });
        }
    }
    if table.len() < 2 {
        return Err(OcioError::Parse("spi1d without data".into()));
    }
    Ok(Op::Lut1d {
        lo,
        hi,
        table,
        inverse: false,
    })
}

fn parse_cube(text: &str, interp: &str) -> Result<Op, OcioError> {
    let (mut n1, mut n3) = (0usize, 0usize);
    let (mut lo, mut hi) = (0.0, 1.0);
    let mut table = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(r) = l.strip_prefix("LUT_1D_SIZE") {
            n1 = r.trim().parse().unwrap_or(0);
        } else if let Some(r) = l.strip_prefix("LUT_3D_SIZE") {
            n3 = r.trim().parse().unwrap_or(0);
        } else if let Some(r) = l.strip_prefix("DOMAIN_MIN") {
            lo = r
                .split_whitespace()
                .next()
                .and_then(|x| x.parse().ok())
                .unwrap_or(0.0);
        } else if let Some(r) = l.strip_prefix("DOMAIN_MAX") {
            hi = r
                .split_whitespace()
                .next()
                .and_then(|x| x.parse().ok())
                .unwrap_or(1.0);
        } else if l.as_bytes()[0].is_ascii_alphabetic() {
            continue;
        } else {
            let v: Vec<f64> = l
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            if v.len() >= 3 {
                table.push([v[0], v[1], v[2]]);
            }
        }
    }
    if n3 > 1 && table.len() == n3 * n3 * n3 {
        if lo != 0.0 || hi != 1.0 {
            return Err(OcioError::Unsupported(
                "a 3D .cube with a domain other than [0, 1]".into(),
            ));
        }
        return Ok(Op::Lut3d {
            n: n3,
            table,
            tetrahedral: interp != "linear" && interp != "trilinear",
        });
    }
    if n1 > 1 && table.len() == n1 {
        return Ok(Op::Lut1d {
            lo,
            hi,
            table,
            inverse: false,
        });
    }
    Err(OcioError::Parse("malformed .cube".into()))
}

fn parse_spi3d(text: &str, interp: &str) -> Result<Op, OcioError> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    lines.next();
    let n: usize = lines
        .next()
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
        .ok_or_else(|| OcioError::Parse("spi3d size".into()))?;
    let mut table = vec![[0.0; 3]; n * n * n];
    for l in lines {
        let v: Vec<f64> = l
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        if v.len() >= 6 {
            let (r, g, b) = (v[0] as usize, v[1] as usize, v[2] as usize);
            if r < n && g < n && b < n {
                table[(b * n + g) * n + r] = [v[3], v[4], v[5]];
            }
        }
    }
    Ok(Op::Lut3d {
        n,
        table,
        tetrahedral: interp != "linear" && interp != "trilinear",
    })
}

fn invert_affine(m: &[[f64; 4]; 3]) -> [[f64; 4]; 3] {
    let a = [
        [m[0][0], m[0][1], m[0][2]],
        [m[1][0], m[1][1], m[1][2]],
        [m[2][0], m[2][1], m[2][2]],
    ];
    let inv = inv3(&a);
    let o = [m[0][3], m[1][3], m[2][3]];
    let mut out = [[0.0; 4]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = inv[r][c];
        }
        out[r][3] = -(inv[r][0] * o[0] + inv[r][1] * o[1] + inv[r][2] * o[2]);
    }
    out
}

fn inv3(a: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    let d = 1.0 / det;
    [
        [
            (a[1][1] * a[2][2] - a[1][2] * a[2][1]) * d,
            (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * d,
            (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * d,
        ],
        [
            (a[1][2] * a[2][0] - a[1][0] * a[2][2]) * d,
            (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * d,
            (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * d,
        ],
        [
            (a[1][0] * a[2][1] - a[1][1] * a[2][0]) * d,
            (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * d,
            (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * d,
        ],
    ]
}

fn mul3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            o[r][c] = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    o
}

/// RGB to XYZ for primaries `p` (xy of R, G, B) and white `w`.
fn rgb_to_xyz(p: [[f64; 2]; 3], w: [f64; 2]) -> [[f64; 3]; 3] {
    let xyz = |xy: [f64; 2]| [xy[0] / xy[1], 1.0, (1.0 - xy[0] - xy[1]) / xy[1]];
    let (r, g, b) = (xyz(p[0]), xyz(p[1]), xyz(p[2]));
    let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let s = {
        let wi = xyz(w);
        let inv = inv3(&m);
        [0, 1, 2].map(|i| inv[i][0] * wi[0] + inv[i][1] * wi[1] + inv[i][2] * wi[2])
    };
    [
        [m[0][0] * s[0], m[0][1] * s[1], m[0][2] * s[2]],
        [m[1][0] * s[0], m[1][1] * s[1], m[1][2] * s[2]],
        [m[2][0] * s[0], m[2][1] * s[1], m[2][2] * s[2]],
    ]
}

/// Bradford adaptation from white `from` to `to`.
fn bradford(from: [f64; 2], to: [f64; 2]) -> [[f64; 3]; 3] {
    let b = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let xyz = |xy: [f64; 2]| [xy[0] / xy[1], 1.0, (1.0 - xy[0] - xy[1]) / xy[1]];
    let (s, d) = (xyz(from), xyz(to));
    let cone = |v: [f64; 3]| [0, 1, 2].map(|i| b[i][0] * v[0] + b[i][1] * v[1] + b[i][2] * v[2]);
    let (cs, cd) = (cone(s), cone(d));
    let scale = [
        [cd[0] / cs[0], 0.0, 0.0],
        [0.0, cd[1] / cs[1], 0.0],
        [0.0, 0.0, cd[2] / cs[2]],
    ];
    mul3(&inv3(&b), &mul3(&scale, &b))
}

fn affine(m: [[f64; 3]; 3]) -> Op {
    Op::Matrix([
        [m[0][0], m[0][1], m[0][2], 0.0],
        [m[1][0], m[1][1], m[1][2], 0.0],
        [m[2][0], m[2][1], m[2][2], 0.0],
    ])
}

const D65: [f64; 2] = [0.3127, 0.3290];
const ACES_WHITE: [f64; 2] = [0.32168, 0.33767];
const REC709: [[f64; 2]; 3] = [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]];
const REC2020: [[f64; 2]; 3] = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]];
const AP0: [[f64; 2]; 3] = [[0.7347, 0.2653], [0.0, 1.0], [0.0001, -0.0770]];
const AP1: [[f64; 2]; 3] = [[0.713, 0.293], [0.165, 0.830], [0.128, 0.044]];

/// The ops of a `BuiltinTransform` style, forward.
fn builtin(style: &str) -> Result<Vec<Op>, OcioError> {
    let from_xyz = |p: [[f64; 2]; 3]| affine(inv3(&rgb_to_xyz(p, D65)));
    let to_xyz_bfd =
        |p: [[f64; 2]; 3]| affine(mul3(&bradford(ACES_WHITE, D65), &rgb_to_xyz(p, ACES_WHITE)));
    let ap1_to_ap0 = || {
        affine(mul3(
            &inv3(&rgb_to_xyz(AP0, ACES_WHITE)),
            &rgb_to_xyz(AP1, ACES_WHITE),
        ))
    };
    Ok(match style {
        "DISPLAY - CIE-XYZ-D65_to_sRGB" => vec![
            from_xyz(REC709),
            Op::MonCurve {
                gamma: [2.4; 3],
                offset: [0.055; 3],
                inverse: true,
            },
        ],
        "DISPLAY - CIE-XYZ-D65_to_REC.1886-REC.709" => vec![
            from_xyz(REC709),
            Op::Exponent {
                gamma: [1.0 / 2.4; 3],
                mirror: false,
            },
        ],
        "DISPLAY - CIE-XYZ-D65_to_REC.2100-PQ" => {
            vec![from_xyz(REC2020), Op::Pq { inverse: false }]
        }
        "DISPLAY - CIE-XYZ-D65_to_REC.2100-HLG-1000nit" => {
            // To nits over 1000, scaled so the OETF's E = x/3; the inverse
            // OOTF (system gamma 1.2); the OETF.
            let k = 100.0 * 3f64.powf(1.2) / 1000.0;
            vec![
                from_xyz(REC2020),
                Op::Matrix([[k, 0.0, 0.0, 0.0], [0.0, k, 0.0, 0.0], [0.0, 0.0, k, 0.0]]),
                Op::Surround { gamma: 1.0 / 1.2 },
                Op::Hlg { inverse: false },
            ]
        }
        "UTILITY - ACES-AP0_to_CIE-XYZ-D65_BFD" => vec![to_xyz_bfd(AP0)],
        "UTILITY - ACES-AP1_to_CIE-XYZ-D65_BFD" => vec![to_xyz_bfd(AP1)],
        "ACEScct_to_ACES2065-1" => vec![
            Op::LogCamera {
                base: 2.0,
                log_slope: [1.0 / 17.52; 3],
                log_offset: [9.72 / 17.52; 3],
                lin_slope: [1.0; 3],
                lin_offset: [0.0; 3],
                lin_break: [0.0078125; 3],
                inverse: true,
            },
            ap1_to_ap0(),
        ],
        "ACES-OUTPUT - ACES2065-1_to_CIE-XYZ-D65 - SDR-VIDEO_1.0" => vec![Op::Aces1SdrVideo],
        "ACEScc_to_ACES2065-1" => vec![
            Op::AcesCc { inverse: false },
            ap1_to_ap0(),
            Op::Range {
                imin: Some(0.0),
                imax: None,
                omin: Some(0.0),
                omax: None,
            },
        ],
        other => {
            return Err(OcioError::Unsupported(format!(
                "BuiltinTransform {other:?}"
            )))
        }
    })
}

/// A chain of transforms from one colour space to another.
#[derive(Debug, Clone)]
pub struct Processor {
    ops: Vec<Op>,
}

impl Processor {
    pub fn apply(&self, rgb: &mut [f32; 3]) {
        let mut c = rgb.map(|v| v as f64);
        for op in &self.ops {
            op.apply(&mut c);
        }
        *rgb = c.map(|v| v as f32);
    }

    /// One line an op, for reading what a processor does.
    pub fn summary(&self) -> Vec<String> {
        self.ops
            .iter()
            .map(|o| match o {
                Op::Matrix(m) => format!("matrix {:.4?}", m[0]),
                Op::Exponent { gamma, .. } => format!("exponent {:.4}", gamma[0]),
                Op::MonCurve {
                    gamma,
                    offset,
                    inverse,
                } => format!("moncurve {} {} inverse {inverse}", gamma[0], offset[0]),
                Op::LogAffine { inverse, .. } => format!("log inverse {inverse}"),
                Op::LogCamera { inverse, .. } => format!("log camera inverse {inverse}"),
                Op::Range { .. } => "range".into(),
                Op::Cdl { .. } => "cdl".into(),
                Op::Lut1d { inverse, table, .. } => {
                    format!("lut1d {} inverse {inverse}", table.len())
                }
                Op::Lut3d { n, .. } => format!("lut3d {n}"),
                Op::Pq { inverse } => format!("pq inverse {inverse}"),
                Op::Surround { gamma } => format!("surround {gamma:.4}"),
                Op::Hlg { inverse } => format!("hlg inverse {inverse}"),
                Op::AcesCc { inverse } => format!("acescc inverse {inverse}"),
                Op::Aces1SdrVideo => "aces 1.0 sdr video".into(),
            })
            .collect()
    }

    /// Apply to an RGBA image in place; alpha is left alone.
    pub fn apply_rgba(&self, rgba: &mut [f32]) {
        for p in rgba.as_chunks_mut::<4>().0 {
            let mut c = [p[0], p[1], p[2]];
            self.apply(&mut c);
            p[..3].copy_from_slice(&c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_subset() {
        let y = parse_yaml(
            "a: 1\nroles:\n  x: Linear Rec.709 # comment\nlist:\n  - !<View> {name: AgX, view_transform: \"AgX Base\"}\n  - !<T>\n    k: v\n    children:\n      - !<M> {matrix: [1, 0,\n          0, 1]}\ndesc: |\n  free text: here\n  more\nz: [p, q]\n",
        )
        .unwrap();
        assert_eq!(y.get("a").and_then(Yaml::str), Some("1"));
        assert_eq!(
            y.get("roles").unwrap().get("x").and_then(Yaml::str),
            Some("Linear Rec.709")
        );
        let l = y.get("list").unwrap().seq();
        assert_eq!(l[0].tag(), Some("View"));
        assert_eq!(
            l[0].get("view_transform").and_then(Yaml::str),
            Some("AgX Base")
        );
        assert_eq!(l[1].get("k").and_then(Yaml::str), Some("v"));
        assert_eq!(
            l[1].get("children").unwrap().seq()[0]
                .get("matrix")
                .unwrap()
                .seq()
                .len(),
            4
        );
        assert_eq!(y.get("z").unwrap().seq().len(), 2);
    }

    #[test]
    fn moncurve_is_srgb_and_round_trips() {
        for x in [0.0, 0.001, 0.003, 0.04, 0.2, 0.5, 1.0, 2.0] {
            let enc = moncurve(x, 2.4, 0.055, true);
            let srgb = if x <= 0.0031308 {
                12.92 * x
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            };
            assert!((enc - srgb).abs() < 2e-5, "{x}: {enc} vs {srgb}");
            assert!((moncurve(enc, 2.4, 0.055, false) - x).abs() < 1e-9);
        }
    }
}
