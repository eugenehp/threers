//! Loaders whose parsing still lives in JS: FileLoader/LoadingManager URL
//! resolution, ObjectLoader/BufferGeometryLoader/MaterialLoader JSON, MTLLoader,
//! FontLoader, the GLTF extension handling and interpolants, and LoaderUtils.
//! Fetching stays in JS; bytes and text come here.

// ---- LoaderUtils ----

/// What JavaScript's regex `.` does not match.
fn has_line_terminator(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
}

fn starts_with_ignore_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// `^https?://`, case-insensitively: the length of the scheme and slashes.
fn http_prefix(s: &str) -> Option<usize> {
    if starts_with_ignore_case(s, "http://") {
        Some(7)
    } else if starts_with_ignore_case(s, "https://") {
        Some(8)
    } else {
        None
    }
}

/// three.js r165 `LoaderUtils.extractUrlBase`: the URL up to and including
/// its last `/`, or `./`.
pub fn extract_url_base(url: &str) -> String {
    match url.rfind('/') {
        Some(i) => url[..=i].to_string(),
        None => "./".to_string(),
    }
}

/// three.js r165 `LoaderUtils.resolveURL(url, path)`: absolute, protocol-
/// relative, `data:` and `blob:` URLs as they are; a root-relative URL
/// against an http(s) path's origin; anything else appended to the path.
pub fn resolve_url(url: &str, path: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    // `path.replace(/(^https?:\/\/[^/]+).*/i, '$1')`: the scheme and host
    // (`[^/]+`, at least one character, newlines included), then `.*` up to
    // the first line terminator dropped; anything after that stays.
    let mut origin = None;
    if let (true, Some(n)) = (url.starts_with('/'), http_prefix(path)) {
        let host_end = path[n..].find('/').map_or(path.len(), |i| n + i);
        if host_end > n {
            let rest = &path[host_end..];
            let cut = rest
                .find(['\n', '\r', '\u{2028}', '\u{2029}'])
                .unwrap_or(rest.len());
            origin = Some(format!("{}{}", &path[..host_end], &rest[cut..]));
        }
    }
    let path = origin.as_deref().unwrap_or(path);
    if url.starts_with("//") || http_prefix(url).is_some() {
        return url.to_string();
    }
    if starts_with_ignore_case(url, "data:") && url[5..].contains(',') && !has_line_terminator(url)
    {
        return url.to_string();
    }
    if starts_with_ignore_case(url, "blob:") && !has_line_terminator(url) {
        return url.to_string();
    }
    format!("{path}{url}")
}

/// three.js r165 `GLTFLoader.load`'s resource path: `resourcePath` when
/// set, else the URL's base resolved against `path`, else the URL's base.
pub fn gltf_resource_path(resource_path: &str, path: &str, url: &str) -> String {
    if !resource_path.is_empty() {
        resource_path.to_string()
    } else if !path.is_empty() {
        resolve_url(&extract_url_base(url), path)
    } else {
        extract_url_base(url)
    }
}

/// Whether a scene-graph node fits the mirror kind a JS object wants
/// (`'group'`, `'group:g'`, `'line:2'`, `'mesh'` …): the base kind, and
/// for a group whether it is a `Group`, for a line its mode.
pub fn node_is_kind(kind: &str, node_kind: &str, is_group: bool, line_mode: Option<f64>) -> bool {
    let mut parts = kind.split(':');
    let base = parts.next().unwrap_or("");
    let mode = parts.next();
    if base != node_kind {
        return false;
    }
    match base {
        "group" => is_group == (mode == Some("g")),
        "line" => match (line_mode, mode) {
            (Some(m), Some(s)) => js_number(s) == m,
            _ => false,
        },
        _ => true,
    }
}

/// JavaScript's `Number(s)` for the decimal strings the loaders read:
/// blank is 0, anything unparsable NaN.
fn js_number(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    t.parse().unwrap_or(f64::NAN)
}

// ---- MTLLoader ----

/// One `newmtl` block, as the shim's `MTLLoader` keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct MtlMaterial {
    pub name: String,
    /// `Kd` as `0xRRGGBB` (white without one).
    pub color: f64,
    /// `Ks`.
    pub specular: Option<[f64; 3]>,
    /// `Ns`.
    pub shininess: Option<f64>,
    /// `d`.
    pub opacity: Option<f64>,
    /// `map_Kd`, its arguments joined by spaces.
    pub map_kd: Option<String>,
}

/// JavaScript's `x << s` with `x` a double.
fn js_shl(x: f64, s: u32) -> i32 {
    let i = if x.is_finite() {
        x.trunc() as i64 as i32
    } else {
        0
    };
    i.wrapping_shl(s)
}

/// `Math.round(v * 255)`.
fn byte(v: f64) -> f64 {
    (v * 255.0 + 0.5).floor()
}

/// The shim's `MTLLoader.parse`: each `newmtl` with its `Kd`, `Ks`, `Ns`,
/// `d` and `map_Kd`, in the order first named (a repeated name replaces
/// the earlier block in its place, as a JS object key does).
pub fn parse_mtl(text: &str) -> Vec<MtlMaterial> {
    let mut out: Vec<MtlMaterial> = Vec::new();
    let mut current: Option<usize> = None;
    // `+x || 0`
    let num0 = |a: Option<&&str>| {
        let v = a.map_or(f64::NAN, |s| js_number(s));
        if v.is_nan() {
            0.0
        } else {
            v
        }
    };
    let num = |a: Option<&&str>| a.map_or(f64::NAN, |s| js_number(s));
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let tok = words.next().unwrap_or("");
        let args: Vec<&str> = words.collect();
        if tok == "newmtl" {
            let name = args.first().copied().unwrap_or("undefined").to_string();
            let m = MtlMaterial {
                name: name.clone(),
                color: 16777215.0,
                specular: None,
                shininess: None,
                opacity: None,
                map_kd: None,
            };
            let at = match out.iter().position(|o| o.name == name) {
                Some(i) => {
                    out[i] = m;
                    i
                }
                None => {
                    out.push(m);
                    out.len() - 1
                }
            };
            current = Some(at);
            continue;
        }
        let Some(m) = current.map(|i| &mut out[i]) else {
            continue;
        };
        match tok {
            "Kd" => {
                let (r, g, b) = (num0(args.first()), num0(args.get(1)), num0(args.get(2)));
                m.color = (js_shl(byte(r), 16) | js_shl(byte(g), 8) | js_shl(byte(b), 0)) as f64;
            }
            "Ks" => m.specular = Some([num(args.first()), num(args.get(1)), num(args.get(2))]),
            "Ns" => m.shininess = Some(num(args.first())),
            "d" => m.opacity = Some(num(args.first())),
            "map_Kd" => m.map_kd = Some(args.join(" ")),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_url_matches_three() {
        assert_eq!(resolve_url("", "a/"), "");
        assert_eq!(resolve_url("tex.png", "models/"), "models/tex.png");
        assert_eq!(
            resolve_url("/tex.png", "https://cdn.x/a/b/"),
            "https://cdn.x/tex.png"
        );
        assert_eq!(resolve_url("/tex.png", "models/"), "models//tex.png");
        assert_eq!(resolve_url("HTTP://a/b", "p/"), "HTTP://a/b");
        assert_eq!(resolve_url("//a/b", "p/"), "//a/b");
        assert_eq!(
            resolve_url("data:image/png;base64,AAA", "p/"),
            "data:image/png;base64,AAA"
        );
        assert_eq!(resolve_url("data:nocomma", "p/"), "p/data:nocomma");
        assert_eq!(resolve_url("blob:xyz", "p/"), "blob:xyz");
        assert_eq!(resolve_url("/t", "https://h/a\nb/"), "https://h\nb//t");
    }

    #[test]
    fn gltf_resource_path_prefers_the_resource_path() {
        assert_eq!(gltf_resource_path("res/", "p/", "m/a.gltf"), "res/");
        assert_eq!(gltf_resource_path("", "p/", "m/a.gltf"), "p/m/");
        assert_eq!(gltf_resource_path("", "", "a.gltf"), "./");
        assert_eq!(extract_url_base("x/y/z.bin"), "x/y/");
    }

    #[test]
    fn node_kinds() {
        assert!(node_is_kind("mesh", "mesh", false, None));
        assert!(!node_is_kind("mesh", "group", false, None));
        assert!(node_is_kind("group:g", "group", true, None));
        assert!(!node_is_kind("group", "group", true, None));
        assert!(node_is_kind("group", "group", false, None));
        assert!(node_is_kind("line:2", "line", false, Some(2.0)));
        assert!(!node_is_kind("line:1", "line", false, Some(2.0)));
        assert!(!node_is_kind("line", "line", false, Some(0.0)));
    }

    #[test]
    fn mtl_blocks() {
        let text = "# c\r\nnewmtl a\nKd 1 0.5 0\nKs 0.1 0.2 0.3\nNs 10\nd 0.5\nmap_Kd my tex.png\n\
                    Kd x\nnewmtl b\n  d 1 \nnewmtl a\nNs 3\n";
        let m = parse_mtl(text);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].name, "a");
        assert_eq!(
            m[0].color, 16777215.0,
            "the repeated block replaced the first"
        );
        assert_eq!(m[0].shininess, Some(3.0));
        assert_eq!(m[1].opacity, Some(1.0));
        let first = parse_mtl("newmtl a\nKd 1 0.5 0\nKs 0.1 0.2 0.3\nd 0.5\nmap_Kd my tex.png\n");
        assert_eq!(first[0].color, f64::from(0xff8000));
        assert_eq!(first[0].specular, Some([0.1, 0.2, 0.3]));
        assert_eq!(first[0].opacity, Some(0.5));
        assert_eq!(first[0].map_kd.as_deref(), Some("my tex.png"));
        assert_eq!(parse_mtl("newmtl a\nKd x\n")[0].color, 0.0);
        assert!(parse_mtl("Kd 1 1 1\n").is_empty());
    }
}
