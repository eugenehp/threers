//! three.js r165 `Color` and `ColorManagement`: sRGB ↔ linear transfer, HSL,
//! hex and CSS parsing (`setStyle`, the named colours), and the working colour
//! space conversions.

/// A colour space three.js r165 knows. `None` where one is expected stands
/// for `NoColorSpace` (`''`), `null` and `undefined`: no conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    /// `'srgb'`.
    Srgb,
    /// `'srgb-linear'`.
    LinearSrgb,
    /// `'display-p3'`.
    DisplayP3,
    /// `'display-p3-linear'`.
    LinearDisplayP3,
}

impl Space {
    /// The space a three.js colour-space string names; `None` for `''` and
    /// anything unknown (three.js throws on unknown names; here they convert
    /// nothing).
    pub fn parse(s: &str) -> Option<Space> {
        match s {
            "srgb" => Some(Space::Srgb),
            "srgb-linear" => Some(Space::LinearSrgb),
            "display-p3" => Some(Space::DisplayP3),
            "display-p3-linear" => Some(Space::LinearDisplayP3),
            _ => None,
        }
    }

    /// Its three.js name.
    pub fn name(self) -> &'static str {
        match self {
            Space::Srgb => "srgb",
            Space::LinearSrgb => "srgb-linear",
            Space::DisplayP3 => "display-p3",
            Space::LinearDisplayP3 => "display-p3-linear",
        }
    }

    /// `ColorManagement.getPrimaries`.
    pub fn primaries(self) -> &'static str {
        match self {
            Space::Srgb | Space::LinearSrgb => "rec709",
            Space::DisplayP3 | Space::LinearDisplayP3 => "p3",
        }
    }

    /// `ColorManagement.getTransfer`.
    pub fn transfer(self) -> &'static str {
        match self {
            Space::Srgb | Space::DisplayP3 => "srgb",
            Space::LinearSrgb | Space::LinearDisplayP3 => "linear",
        }
    }

    /// Into linear sRGB, the reference space.
    fn to_reference(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            Space::LinearSrgb => c,
            Space::Srgb => c.map(srgb_to_linear),
            Space::LinearDisplayP3 => apply_matrix3(c, &LINEAR_P3_TO_LINEAR_SRGB),
            Space::DisplayP3 => apply_matrix3(c.map(srgb_to_linear), &LINEAR_P3_TO_LINEAR_SRGB),
        }
    }

    /// Out of linear sRGB.
    fn from_reference(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            Space::LinearSrgb => c,
            Space::Srgb => c.map(linear_to_srgb),
            Space::LinearDisplayP3 => apply_matrix3(c, &LINEAR_SRGB_TO_LINEAR_P3),
            Space::DisplayP3 => apply_matrix3(c, &LINEAR_SRGB_TO_LINEAR_P3).map(linear_to_srgb),
        }
    }
}

/// P3 ↔ Rec. 709 primaries, column-major as `Matrix3.set` stores them.
const LINEAR_SRGB_TO_LINEAR_P3: [f64; 9] = [
    0.8224621, 0.0331941, 0.0170827, 0.177538, 0.9668058, 0.0723974, 0.0, 0.0, 0.9105199,
];
const LINEAR_P3_TO_LINEAR_SRGB: [f64; 9] = [
    1.2249401, -0.0420569, -0.0196376, -0.2249404, 1.0420571, -0.0786361, 0.0, 0.0, 1.0982735,
];

/// three.js `SRGBToLinear` (ColorManagement.js).
pub fn srgb_to_linear(c: f64) -> f64 {
    if c < 0.04045 {
        c * 0.0773993808
    } else {
        (c * 0.9478672986 + 0.0521327014).powf(2.4)
    }
}

/// three.js `LinearToSRGB` (ColorManagement.js).
pub fn linear_to_srgb(c: f64) -> f64 {
    if c < 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(0.41666) - 0.055
    }
}

/// `ColorManagement`'s state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Management {
    /// `ColorManagement.enabled`.
    pub enabled: bool,
    /// `ColorManagement.workingColorSpace`: linear sRGB or linear Display P3.
    pub working: Space,
}

impl Default for Management {
    fn default() -> Self {
        Management {
            enabled: true,
            working: Space::LinearSrgb,
        }
    }
}

impl Management {
    /// The `workingColorSpace` setter: only the linear spaces are allowed.
    pub fn set_working(&mut self, name: &str) -> Result<(), String> {
        match Space::parse(name) {
            Some(s @ (Space::LinearSrgb | Space::LinearDisplayP3)) => {
                self.working = s;
                Ok(())
            }
            _ => Err(format!("Unsupported working color space, \"{name}\".")),
        }
    }

    /// `ColorManagement.convert`.
    pub fn convert(&self, c: [f64; 3], source: Option<Space>, target: Option<Space>) -> [f64; 3] {
        match (source, target) {
            (Some(s), Some(t)) if self.enabled && s != t => t.from_reference(s.to_reference(c)),
            _ => c,
        }
    }

    /// `ColorManagement.fromWorkingColorSpace`.
    pub fn from_working(&self, c: [f64; 3], target: Option<Space>) -> [f64; 3] {
        self.convert(c, Some(self.working), target)
    }

    /// `ColorManagement.toWorkingColorSpace`.
    pub fn to_working(&self, c: [f64; 3], source: Option<Space>) -> [f64; 3] {
        self.convert(c, source, Some(self.working))
    }
}

/// `Color.applyMatrix3` with `elements` column-major.
pub fn apply_matrix3([r, g, b]: [f64; 3], e: &[f64; 9]) -> [f64; 3] {
    [
        e[0] * r + e[3] * g + e[6] * b,
        e[1] * r + e[4] * g + e[7] * b,
        e[2] * r + e[5] * g + e[8] * b,
    ]
}

// ---- JavaScript number semantics ----

/// `Math.max(a, b)`: NaN wins.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `Math.min(a, b)`: NaN wins.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// three.js `MathUtils.clamp`.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    js_max(lo, js_min(hi, v))
}

/// three.js `MathUtils.euclideanModulo`.
fn euclidean_modulo(n: f64, m: f64) -> f64 {
    ((n % m) + m) % m
}

/// `Math.round`: halves go up.
fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 {
        f + 1.0
    } else {
        f
    }
}

/// `ToInt32`, as `>>` and `&` apply it.
fn js_to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    x.trunc().rem_euclid(4294967296.0) as u32 as i32
}

/// An integral number as JavaScript prints it.
fn js_int_string(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else {
        format!("{}", x + 0.0)
    }
}

/// `Number.prototype.toFixed(digits)` for `|x| < 1e21`: the nearest decimal,
/// halves away from zero (Rust's formatter rounds exact halves to even).
fn js_to_fixed(x: f64, digits: usize) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.abs() >= 1e21 {
        return js_int_string(x);
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let a = x.abs();
    // The exact decimal expansion decides ties.
    let exact = format!("{a:.1100}");
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let rest = &frac[digits..];
    let tie = rest.starts_with('5') && rest[1..].bytes().all(|d| d == b'0');
    if !tie {
        return format!("{sign}{a:.digits$}");
    }
    // Round the truncated digits up by one unit in the last place.
    let mut d: Vec<u8> = format!("{int}{}", &frac[..digits]).into_bytes();
    let mut i = d.len();
    loop {
        if i == 0 {
            d.insert(0, b'1');
            break;
        }
        i -= 1;
        if d[i] == b'9' {
            d[i] = b'0';
        } else {
            d[i] += 1;
            break;
        }
    }
    let s = String::from_utf8(d).expect("ascii digits");
    let (i, f) = s.split_at(s.len() - digits);
    if digits == 0 {
        format!("{sign}{i}")
    } else {
        format!("{sign}{i}.{f}")
    }
}

// ---- Color ----

/// `Color.setHex(hex, colorSpace)`.
pub fn set_hex(cm: &Management, hex: f64, space: Option<Space>) -> [f64; 3] {
    let h = js_to_int32(hex.floor());
    let c = [
        ((h >> 16) & 255) as f64 / 255.0,
        ((h >> 8) & 255) as f64 / 255.0,
        (h & 255) as f64 / 255.0,
    ];
    cm.to_working(c, space)
}

fn hue2rgb(p: f64, q: f64, mut t: f64) -> f64 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 1.0 / 2.0 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * 6.0 * (2.0 / 3.0 - t);
    }
    p
}

/// `Color.setHSL(h, s, l, colorSpace)`: h, s and l in 0..1.
pub fn set_hsl(cm: &Management, h: f64, s: f64, l: f64, space: Option<Space>) -> [f64; 3] {
    let h = euclidean_modulo(h, 1.0);
    let s = clamp(s, 0.0, 1.0);
    let l = clamp(l, 0.0, 1.0);
    let c = if s == 0.0 {
        [l, l, l]
    } else {
        let p = if l <= 0.5 {
            l * (1.0 + s)
        } else {
            l + s - (l * s)
        };
        let q = (2.0 * l) - p;
        [
            hue2rgb(q, p, h + 1.0 / 3.0),
            hue2rgb(q, p, h),
            hue2rgb(q, p, h - 1.0 / 3.0),
        ]
    };
    cm.to_working(c, space)
}

/// `Color.getHSL(target, colorSpace)` as `[h, s, l]`.
pub fn get_hsl(cm: &Management, c: [f64; 3], space: Option<Space>) -> [f64; 3] {
    let [r, g, b] = cm.from_working(c, space);
    let max = js_max(js_max(r, g), b);
    let min = js_min(js_min(r, g), b);
    let lightness = (min + max) / 2.0;
    if min == max {
        return [0.0, 0.0, lightness];
    }
    let delta = max - min;
    let saturation = if lightness <= 0.5 {
        delta / (max + min)
    } else {
        delta / (2.0 - max - min)
    };
    let hue = if max == r {
        (g - b) / delta + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / delta + 2.0
    } else if max == b {
        (r - g) / delta + 4.0
    } else {
        f64::NAN
    };
    [hue / 6.0, saturation, lightness]
}

/// `Color.getHex(colorSpace)`.
pub fn get_hex(cm: &Management, c: [f64; 3], space: Option<Space>) -> f64 {
    let [r, g, b] = cm.from_working(c, space);
    let byte = |v: f64| js_round(clamp(v * 255.0, 0.0, 255.0));
    byte(r) * 65536.0 + byte(g) * 256.0 + byte(b)
}

/// `Color.getHexString(colorSpace)`.
pub fn get_hex_string(cm: &Management, c: [f64; 3], space: Option<Space>) -> String {
    let hex = get_hex(cm, c, space);
    let s = if hex.is_nan() {
        "NaN".to_string()
    } else {
        format!("{:x}", hex as u32)
    };
    let padded = format!("000000{s}");
    padded[padded.len() - 6..].to_string()
}

/// `Color.getStyle(colorSpace)`; `space_name` is the argument as given.
pub fn get_style(cm: &Management, c: [f64; 3], space_name: &str) -> String {
    let [r, g, b] = cm.from_working(c, Space::parse(space_name));
    if space_name != "srgb" {
        return format!(
            "color({space_name} {} {} {})",
            js_to_fixed(r, 3),
            js_to_fixed(g, 3),
            js_to_fixed(b, 3)
        );
    }
    let byte = |v: f64| js_int_string(js_round(v * 255.0));
    format!("rgb({},{},{})", byte(r), byte(g), byte(b))
}

/// `Color.offsetHSL(h, s, l)`.
pub fn offset_hsl(cm: &Management, c: [f64; 3], h: f64, s: f64, l: f64) -> [f64; 3] {
    let w = Some(cm.working);
    let [h0, s0, l0] = get_hsl(cm, c, w);
    set_hsl(cm, h0 + h, s0 + s, l0 + l, w)
}

/// `Color.lerpHSL(color, alpha)`.
pub fn lerp_hsl(cm: &Management, a: [f64; 3], b: [f64; 3], alpha: f64) -> [f64; 3] {
    let w = Some(cm.working);
    let ha = get_hsl(cm, a, w);
    let hb = get_hsl(cm, b, w);
    let mix = |x: f64, y: f64| (1.0 - alpha) * x + alpha * y;
    set_hsl(
        cm,
        mix(ha[0], hb[0]),
        mix(ha[1], hb[1]),
        mix(ha[2], hb[2]),
        w,
    )
}

/// `Color.lerp` / `Color.lerpColors`: `a + (b - a) * alpha` per channel.
pub fn lerp(a: [f64; 3], b: [f64; 3], alpha: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * alpha,
        a[1] + (b[1] - a[1]) * alpha,
        a[2] + (b[2] - a[2]) * alpha,
    ]
}

/// `Color.add` / `Color.addColors`.
pub fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `Color.addScalar`.
pub fn add_scalar(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|v| v + s)
}

/// `Color.sub`: floored at zero.
pub fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        js_max(0.0, a[0] - b[0]),
        js_max(0.0, a[1] - b[1]),
        js_max(0.0, a[2] - b[2]),
    ]
}

/// `Color.multiply`.
pub fn multiply(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

/// `Color.multiplyScalar`.
pub fn multiply_scalar(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|v| v * s)
}

/// The CSS named colours, as `Color.NAMES`, sorted by name.
pub const NAMES: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

/// The outcome of a setter that may warn: the new colour (the old one when
/// nothing parsed) and the `console.warn` three.js prints, if any.
pub type Parsed = ([f64; 3], Option<String>);

/// `Color.setColorName(style, colorSpace)`.
pub fn set_color_name(cm: &Management, c: [f64; 3], style: &str, space: Option<Space>) -> Parsed {
    let key = style.to_lowercase();
    match NAMES.binary_search_by(|(n, _)| (*n).cmp(key.as_str())) {
        Ok(i) => (set_hex(cm, NAMES[i].1 as f64, space), None),
        // A lookup in a plain object also finds these two, and `setHex`
        // floors them to NaN: black.
        Err(_) if key == "constructor" || key == "__proto__" => {
            (set_hex(cm, f64::NAN, space), None)
        }
        Err(_) => (c, Some(format!("THREE.Color: Unknown color {style}"))),
    }
}

/// JavaScript's `\s`.
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// A cursor over the components inside `rgb(...)` / `hsl(...)`, matching
/// three.js's regular expressions piece by piece.
struct Cursor<'a> {
    s: &'a [char],
    i: usize,
}

impl Cursor<'_> {
    fn spaces(&mut self) {
        while self.i < self.s.len() && js_space(self.s[self.i]) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: char) -> bool {
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
            self.i += 1;
        }
        self.i - start
    }

    /// `(\d+)`.
    fn int(&mut self) -> Option<f64> {
        let start = self.i;
        (self.digits() > 0).then(|| {
            self.s[start..self.i]
                .iter()
                .collect::<String>()
                .parse()
                .expect("digits")
        })
    }

    /// `(\d*\.?\d+)`: whatever follows it is never a digit or a `.`, so
    /// matching greedily gives the regular expression's match.
    fn float(&mut self) -> Option<f64> {
        let start = self.i;
        let whole = self.digits();
        if self.s.get(self.i) == Some(&'.')
            && self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_digit())
        {
            self.i += 1;
            self.digits();
        } else if whole == 0 {
            return None;
        }
        let text: String = self.s[start..self.i].iter().collect();
        Some(text.parse().expect("a decimal"))
    }

    /// `^\s*X\s*,\s*X\s*,\s*X\s*(?:,\s*(\d*\.?\d+)\s*)?$` where each `X` is
    /// `item` followed by `suffix`: the three components and the alpha.
    fn triple(
        mut self,
        item: fn(&mut Self) -> Option<f64>,
        suffix: [Option<char>; 3],
    ) -> Option<([f64; 3], Option<f64>)> {
        let mut out = [0.0; 3];
        for (k, suffix) in suffix.into_iter().enumerate() {
            self.spaces();
            if k > 0 {
                if !self.eat(',') {
                    return None;
                }
                self.spaces();
            }
            out[k] = item(&mut self)?;
            if let Some(c) = suffix {
                if !self.eat(c) {
                    return None;
                }
            }
        }
        self.spaces();
        let mut alpha = None;
        if self.eat(',') {
            self.spaces();
            alpha = Some(self.float()?);
            self.spaces();
        }
        (self.i == self.s.len()).then_some((out, alpha))
    }
}

/// `Color.setStyle(style, colorSpace)`, with threers's extension: a model
/// three.js does not know (`hwb`, `lab`, `oklch`, `color()`, …) or a hex of
/// another length goes through the renderer's CSS Color 4 parser
/// (`WebColor.fromCss`, linear RGB) before three.js would warn.
pub fn set_style(cm: &Management, c: [f64; 3], style: &str, space: Option<Space>) -> Parsed {
    let chars: Vec<char> = style.chars().collect();
    let word = chars
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
        .count();
    let alpha_warning = |a: Option<f64>| {
        a.filter(|a| *a < 1.0)
            .map(|_| format!("THREE.Color: Alpha component of {style} will be ignored."))
    };
    // ^(\w+)\(([^\)]*)\)
    if let Some(close) = (word > 0 && chars.get(word) == Some(&'('))
        .then(|| chars[word + 1..].iter().position(|c| *c == ')'))
        .flatten()
    {
        let name: String = chars[..word].iter().collect();
        let cur = || Cursor {
            s: &chars[word + 1..word + 1 + close],
            i: 0,
        };
        return match name.as_str() {
            "rgb" | "rgba" => {
                if let Some((v, a)) = cur().triple(Cursor::int, [None; 3]) {
                    (
                        cm.to_working(v.map(|x| js_min(255.0, x) / 255.0), space),
                        alpha_warning(a),
                    )
                } else if let Some((v, a)) = cur().triple(Cursor::int, [Some('%'); 3]) {
                    (
                        cm.to_working(v.map(|x| js_min(100.0, x) / 100.0), space),
                        alpha_warning(a),
                    )
                } else {
                    (c, None)
                }
            }
            "hsl" | "hsla" => match cur().triple(Cursor::float, [None, Some('%'), Some('%')]) {
                Some((v, a)) => (
                    set_hsl(cm, v[0] / 360.0, v[1] / 100.0, v[2] / 100.0, space),
                    alpha_warning(a),
                ),
                None => (c, None),
            },
            _ => {
                // three.js's own models in capitals stay unknown, as there.
                let own = matches!(
                    name.to_ascii_lowercase().as_str(),
                    "rgb" | "rgba" | "hsl" | "hsla"
                );
                match from_css(style).filter(|_| !own) {
                    Some(css) => (css, None),
                    None => (c, Some(format!("THREE.Color: Unknown color model {style}"))),
                }
            }
        };
    }
    // ^\#([A-Fa-f\d]+)$
    if chars.len() > 1 && chars[0] == '#' && chars[1..].iter().all(|c| c.is_ascii_hexdigit()) {
        let hex = &chars[1..];
        let nibble = |c: char| c.to_digit(16).expect("a hex digit");
        return match hex.len() {
            3 => (
                cm.to_working(std::array::from_fn(|k| nibble(hex[k]) as f64 / 15.0), space),
                None,
            ),
            6 => (
                set_hex(
                    cm,
                    hex.iter().fold(0, |h, c| h * 16 + nibble(*c)) as f64,
                    space,
                ),
                None,
            ),
            // threers: `#rgba` and `#rrggbbaa` (CSS Color 4) parse too.
            _ => match from_css(style) {
                Some(css) => (css, None),
                None => (c, Some(format!("THREE.Color: Invalid hex color {style}"))),
            },
        };
    }
    if style.is_empty() {
        return (c, None);
    }
    set_color_name(cm, c, style, space)
}

/// The renderer's CSS Color 4 parser, linear RGB in its `f32`s.
fn from_css(style: &str) -> Option<[f64; 3]> {
    crate::Color::from_css(style)
        .ok()
        .map(|c| [c.r as f64, c.g as f64, c.b as f64])
}

#[cfg(test)]
mod tests {
    use super::*;

    const CM: Management = Management {
        enabled: true,
        working: Space::LinearSrgb,
    };
    const SRGB: Option<Space> = Some(Space::Srgb);

    // Expected values printed by three.js r165 in node
    // (web/node_modules/three).

    #[test]
    fn transfer_functions_match_three() {
        assert_eq!(set_hex(&CM, 0.0, None), [0.0; 3]);
        let lin = CM.to_working([0.5, 0.02, 0.5], SRGB);
        assert_eq!(lin[0], 0.2140411404715882);
        assert_eq!(lin[1], 0.001547987616);
        let enc = CM.from_working([0.5, 0.001, 0.0], SRGB);
        assert!((enc[0] - 0.7353606352856508).abs() < 1e-15);
        assert_eq!(enc[1], 0.012920000000000001);
    }

    #[test]
    fn hex_round_trips_through_linear() {
        let c = set_hex(&CM, 0x336699 as f64, SRGB);
        assert_eq!(
            c,
            [
                0.033104766565152086,
                0.13286832154414627,
                0.31854677811435356
            ]
        );
        assert_eq!(get_hex(&CM, c, SRGB), 3368601.0);
        assert_eq!(get_hex_string(&CM, c, SRGB), "336699");
        assert_eq!(get_style(&CM, c, "srgb"), "rgb(51,102,153)");
        assert_eq!(
            get_style(&CM, c, "display-p3"),
            "color(display-p3 0.250 0.395 0.584)"
        );
        // Fractions floor.
        assert_eq!(
            set_hex(&CM, 255.9, Some(Space::LinearSrgb)),
            [0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn hsl_matches_three() {
        let c = set_hsl(&CM, 0.3, 0.6, 0.4, SRGB);
        let want = [
            0.05331127023576414,
            0.36724646819968193,
            0.02198094707514666,
        ];
        assert!(
            c.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-15),
            "{c:?}"
        );
        assert_eq!(
            get_hsl(&CM, [0.2, 0.4, 0.9], None),
            [0.6190476190476191, 0.7777777777777776, 0.55]
        );
        assert_eq!(get_hsl(&CM, [0.5, 0.5, 0.5], None), [0.0, 0.0, 0.5]);
        assert_eq!(
            set_hsl(&CM, -1.75, 2.0, 0.5, None),
            [0.5000000000000002, 1.0, 0.0]
        );
    }

    #[test]
    fn css_strings_parse_as_three_does() {
        let old = [0.3, 0.6, 0.9];
        let style = |s: &str| set_style(&CM, old, s, SRGB);
        let warning = |s: &str| style(s).1;
        assert_eq!(style("rgb( 255 , 0 , 0 )"), ([1.0, 0.0, 0.0], None));
        assert_eq!(style("rgb(300,0,0)").0, [1.0, 0.0, 0.0]);
        assert_eq!(style("rgb(1.5,2,3)"), (old, None));
        assert_eq!(style("rgb(1,2)"), (old, None));
        assert_eq!(
            warning("rgba(255,0,0,0.5)").as_deref(),
            Some("THREE.Color: Alpha component of rgba(255,0,0,0.5) will be ignored.")
        );
        assert_eq!(warning("rgba(255,0,0,1)"), None);
        assert_eq!(style("rgb(100%,0%,50%)").0, [1.0, 0.0, 0.2140411404715882]);
        assert_eq!(
            style("hsl(120,50%,50%)").0,
            set_hsl(&CM, 120.0 / 360.0, 0.5, 0.5, SRGB)
        );
        assert_eq!(style("hsl(10,20,30)"), (old, None));
        assert_eq!(
            warning("RGB(1,2,3)").as_deref(),
            Some("THREE.Color: Unknown color model RGB(1,2,3)")
        );
        assert_eq!(
            warning("cmyk(1,2,3,4)").as_deref(),
            Some("THREE.Color: Unknown color model cmyk(1,2,3,4)")
        );
        assert_eq!(style("#ff0"), ([1.0, 1.0, 0.0], None));
        assert_eq!(
            warning("#12").as_deref(),
            Some("THREE.Color: Invalid hex color #12")
        );
        assert_eq!(style("Red"), ([1.0, 0.0, 0.0], None));
        assert_eq!(
            warning("notacolour").as_deref(),
            Some("THREE.Color: Unknown color notacolour")
        );
        assert_eq!(style(""), (old, None));
        // threers's extension: the rest of CSS Color 4 where three.js gives up.
        assert_eq!(style("color(srgb 1 0 0)"), ([1.0, 0.0, 0.0], None));
        assert_eq!(NAMES.len(), 148);
        assert!(
            NAMES.windows(2).all(|w| w[0].0 < w[1].0),
            "sorted for binary search"
        );
    }

    #[test]
    fn working_space_and_conversions() {
        let mut cm = Management::default();
        assert!(cm.set_working("srgb").is_err());
        cm.set_working("display-p3-linear").unwrap();
        let c = set_hex(&cm, 0xff0000 as f64, SRGB);
        assert_eq!(c, [0.8224621, 0.0331941, 0.0170827]);
        assert_eq!(get_style(&cm, c, "srgb"), "rgb(255,0,0)");
        cm.enabled = false;
        assert_eq!(set_hex(&cm, 0xff0000 as f64, SRGB), [1.0, 0.0, 0.0]);
        assert_eq!(Space::parse("display-p3").map(Space::primaries), Some("p3"));
    }

    #[test]
    fn to_fixed_and_round_follow_javascript() {
        assert_eq!(js_to_fixed(0.0625, 3), "0.063");
        assert_eq!(js_to_fixed(-0.0625, 3), "-0.063");
        assert_eq!(js_to_fixed(0.9995, 3), "1.000");
        assert_eq!(js_to_fixed(9.9995, 3), "9.999");
        assert_eq!(js_to_fixed(0.99975, 3), "1.000");
        assert_eq!(js_to_fixed(-0.0, 3), "0.000");
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
    }
}
