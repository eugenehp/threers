//! MJCF textures: image files cut into faces, and MuJoCo's built-in
//! gradients, checkers and flat colours, with their marks.

use super::{floats, AssetResolver, RobotModel, RobotTexture, TextureKind};
use std::collections::HashMap;

/// One image: its size and 8-bit RGBA pixels from the top-left row.
struct Image {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Image {
    fn filled(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![255; (width * height * 4) as usize],
        }
    }

    fn set(&mut self, x: u32, y: u32, rgb: [u8; 3]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 3].copy_from_slice(&rgb);
    }

    /// The `w × h` block whose top-left pixel is `(x, y)`.
    fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Image {
        let mut out = Image::filled(w, h);
        for r in 0..h {
            let from = (((y + r) * self.width + x) * 4) as usize;
            let to = (r * w * 4) as usize;
            out.rgba[to..to + (w * 4) as usize]
                .copy_from_slice(&self.rgba[from..from + (w * 4) as usize]);
        }
        out
    }

    fn flipped(mut self, horizontal: bool, vertical: bool) -> Image {
        let (w, h) = (self.width as usize, self.height as usize);
        if horizontal {
            for row in self.rgba.chunks_exact_mut(w * 4) {
                for c in 0..w / 2 {
                    for k in 0..4 {
                        row.swap(c * 4 + k, (w - 1 - c) * 4 + k);
                    }
                }
            }
        }
        if vertical {
            for r in 0..h / 2 {
                for k in 0..w * 4 {
                    self.rgba.swap(r * w * 4 + k, (h - 1 - r) * w * 4 + k);
                }
            }
        }
        self
    }
}

/// A file's bytes as an image: PNG, or JPEG with the `jpeg` feature.
fn decode(path: &str, bytes: &[u8]) -> Option<Image> {
    #[cfg(feature = "jpeg")]
    if crate::utils::jpeg::is_jpeg(bytes) || path.to_ascii_lowercase().ends_with(".jpg") {
        let img = crate::utils::jpeg::decode_jpeg(bytes).ok()?;
        return Some(Image {
            width: img.width,
            height: img.height,
            rgba: img.rgba,
        });
    }
    let _ = path;
    let img = crate::utils::png::decode_png(bytes).ok()?;
    Some(Image {
        width: img.width,
        height: img.height,
        rgba: img.rgba,
    })
}

fn byte(v: f32) -> u8 {
    (255.0 * v.clamp(0.0, 1.0)) as u8
}

/// MuJoCo's `interp`: a sigmoid blend of two colours by `pos` in (−1, 1).
fn interp(rgb1: [f32; 3], rgb2: [f32; 3], pos: f32) -> [u8; 3] {
    let alpha =
        (0.5 * (1.0 + pos / (1.0 + pos * pos).sqrt() * std::f32::consts::SQRT_2)).clamp(0.0, 1.0);
    [0, 1, 2].map(|j| byte(alpha * rgb1[j] + (1.0 - alpha) * rgb2[j]))
}

/// MuJoCo's checker: `a` in the top-left and bottom-right quarters.
fn checker(img: &mut Image, a: [u8; 3], b: [u8; 3]) {
    let (w, h) = (img.width, img.height);
    for y in 0..h {
        for x in 0..w {
            let first = (y < h / 2) == (x < w / 2);
            img.set(x, y, if first { a } else { b });
        }
    }
}

/// What a built-in texture draws over its pattern.
struct Marks {
    kind: String,
    rgb: [u8; 3],
    random: f32,
}

fn mark(img: &mut Image, m: &Marks, seed: &mut u32) {
    let (w, h) = (img.width, img.height);
    match m.kind.as_str() {
        "edge" => {
            for y in 0..h {
                img.set(0, y, m.rgb);
                img.set(w - 1, y, m.rgb);
            }
            for x in 0..w {
                img.set(x, 0, m.rgb);
                img.set(x, h - 1, m.rgb);
            }
        }
        "cross" => {
            for y in 0..h {
                img.set(w / 2, y, m.rgb);
            }
            for x in 0..w {
                img.set(x, h / 2, m.rgb);
            }
        }
        "random" if m.random > 0.0 => {
            // A fixed seed: the same dots every load (MuJoCo's own are
            // from the C library's rand).
            for y in 0..h {
                for x in 0..w {
                    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    if ((*seed >> 8) as f32 / (1u32 << 24) as f32) < m.random {
                        img.set(x, y, m.rgb);
                    }
                }
            }
        }
        _ => {}
    }
}

/// The built-in pattern on one 2D face (MuJoCo's `Builtin2D`).
fn builtin_2d(kind: &str, w: u32, h: u32, rgb1: [f32; 3], rgb2: [f32; 3]) -> Image {
    let mut img = Image::filled(w, h);
    match kind {
        "gradient" => {
            for y in 0..h {
                for x in 0..w {
                    let u = 2.0 * x as f32 / (w.max(2) - 1) as f32 - 1.0;
                    let v = 1.0 - 2.0 * y as f32 / (h.max(2) - 1) as f32;
                    img.set(x, y, interp(rgb2, rgb1, 2.0 * (u * u + v * v).sqrt() - 1.0));
                }
            }
        }
        "checker" => checker(&mut img, rgb1.map(byte), rgb2.map(byte)),
        _ => {
            for y in 0..h {
                for x in 0..w {
                    img.set(x, y, rgb1.map(byte));
                }
            }
        }
    }
    img
}

/// The built-in pattern on six faces (MuJoCo's `BuiltinCube`): right, left,
/// up, down, front, back.
fn builtin_cube(kind: &str, w: u32, rgb1: [f32; 3], rgb2: [f32; 3]) -> Vec<Image> {
    let mut faces: Vec<Image> = (0..6).map(|_| Image::filled(w, w)).collect();
    match kind {
        "gradient" => {
            for y in 0..w {
                for x in 0..w {
                    let u = 2.0 * x as f32 / (w.max(2) - 1) as f32 - 1.0;
                    let v = 1.0 - 2.0 * y as f32 / (w.max(2) - 1) as f32;
                    let r = (1.0 + u * u + v * v).sqrt();
                    let side = (v / r).asin() / std::f32::consts::FRAC_PI_2;
                    let up = 1.0 - (1.0 / r).acos() / std::f32::consts::FRAC_PI_2;
                    for f in [0, 1, 4, 5] {
                        faces[f].set(x, y, interp(rgb1, rgb2, side));
                    }
                    faces[2].set(x, y, interp(rgb1, rgb2, up));
                    faces[3].set(x, y, interp(rgb1, rgb2, -up));
                }
            }
        }
        "checker" => {
            let (a, b) = (rgb1.map(byte), rgb2.map(byte));
            for (f, face) in faces.iter_mut().enumerate() {
                if f < 4 {
                    checker(face, a, b)
                } else {
                    checker(face, b, a)
                }
            }
        }
        _ => {
            for (f, face) in faces.iter_mut().enumerate() {
                let c = if f == 3 { rgb2 } else { rgb1 }.map(byte);
                for y in 0..w {
                    for x in 0..w {
                        face.set(x, y, c);
                    }
                }
            }
        }
    }
    faces
}

/// Read one `<texture>`: from a file (or six), cut by its grid, or built in.
/// `None`, with a warning, when it cannot be.
pub(super) fn read_texture(
    a: &HashMap<String, String>,
    texturedir: &str,
    assets: &dyn AssetResolver,
    model: &mut RobotModel,
) -> Option<RobotTexture> {
    let num = |k: &str, default: Vec<f32>| a.get(k).and_then(|v| floats(v).ok()).unwrap_or(default);
    let rgb = |k: &str, d: f32| {
        let v = num(k, vec![d; 3]);
        [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(d))
    };
    let flag = |k: &str| a.get(k).is_some_and(|v| v == "true");
    let kind = match a.get("type").map(String::as_str).unwrap_or("cube") {
        "2d" => TextureKind::TwoD,
        "skybox" => TextureKind::Skybox,
        _ => TextureKind::Cube,
    };
    let path = |file: &str| {
        if texturedir.is_empty() {
            file.to_string()
        } else {
            format!("{}/{}", texturedir.trim_end_matches('/'), file)
        }
    };
    let mut load = |file: &str, model: &mut RobotModel| -> Option<Image> {
        let p = path(file);
        let img = assets.resolve(&p).and_then(|bytes| decode(&p, &bytes));
        if img.is_none() {
            model.warn_once(format!("MJCF: texture {p:?} could not be read; left out"));
        }
        img
    };
    let name = a.get("name").cloned().or_else(|| {
        let file = a.get("file")?;
        let stem = file.rsplit(['/', '\\']).next().unwrap_or(file);
        Some(stem.rsplit_once('.').map_or(stem, |(s, _)| s).to_string())
    });
    let Some(name) = name else {
        // MuJoCo allows one unnamed texture: the skybox.
        if kind != TextureKind::Skybox {
            model.warn_once("MJCF: an unnamed texture can be nothing's; left out".into());
            return None;
        }
        return read_texture_named(
            a,
            kind,
            "skybox".into(),
            &mut load,
            model,
            &rgb,
            &num,
            flag("hflip"),
            flag("vflip"),
        );
    };
    read_texture_named(
        a,
        kind,
        name,
        &mut load,
        model,
        &rgb,
        &num,
        flag("hflip"),
        flag("vflip"),
    )
}

#[allow(clippy::too_many_arguments)]
fn read_texture_named(
    a: &HashMap<String, String>,
    kind: TextureKind,
    name: String,
    load: &mut dyn FnMut(&str, &mut RobotModel) -> Option<Image>,
    model: &mut RobotModel,
    rgb: &dyn Fn(&str, f32) -> [f32; 3],
    num: &dyn Fn(&str, Vec<f32>) -> Vec<f32>,
    hflip: bool,
    vflip: bool,
) -> Option<RobotTexture> {
    let size = |k: &str| num(k, vec![0.0]).first().copied().unwrap_or(0.0) as u32;
    let finish = |faces: Vec<Image>| {
        let faces: Vec<Image> = faces.into_iter().map(|f| f.flipped(hflip, vflip)).collect();
        let (width, height) = (faces[0].width, faces[0].height);
        Some(RobotTexture {
            name: name.clone(),
            kind,
            width,
            height,
            faces: faces.into_iter().map(|f| f.rgba).collect(),
        })
    };
    let marks = Marks {
        kind: a.get("mark").cloned().unwrap_or_default(),
        rgb: rgb("markrgb", 0.0).map(byte),
        random: num("random", vec![0.01])[0],
    };
    let mut seed = 0x5eed_u32;
    if let Some(builtin) = a.get("builtin").filter(|b| b.as_str() != "none") {
        let (rgb1, rgb2) = (rgb("rgb1", 0.8), rgb("rgb2", 0.5));
        let mut faces = match kind {
            TextureKind::TwoD => {
                let (w, h) = (size("width"), size("height"));
                if w == 0 || h == 0 {
                    model.warn_once(format!(
                        "MJCF: built-in texture {name:?} has no size; left out"
                    ));
                    return None;
                }
                vec![builtin_2d(builtin, w, h, rgb1, rgb2)]
            }
            _ => {
                let w = size("width");
                if w == 0 {
                    model.warn_once(format!(
                        "MJCF: built-in texture {name:?} has no size; left out"
                    ));
                    return None;
                }
                builtin_cube(builtin, w, rgb1, rgb2)
            }
        };
        for f in &mut faces {
            mark(f, &marks, &mut seed);
        }
        return finish(faces);
    }
    if let Some(file) = a.get("file") {
        let img = load(file, model)?;
        if kind == TextureKind::TwoD {
            return finish(vec![img]);
        }
        let grid = num("gridsize", vec![1.0, 1.0]);
        let (rows, cols) = (
            grid[0].max(1.0) as u32,
            grid.get(1).copied().unwrap_or(1.0).max(1.0) as u32,
        );
        if rows == 1 && cols == 1 {
            // One image on every face.
            let faces = (0..6)
                .map(|_| img.crop(0, 0, img.width, img.height))
                .collect();
            return finish(faces);
        }
        let (w, h) = (img.width / cols, img.height / rows);
        let layout: Vec<char> = a
            .get("gridlayout")
            .map(|l| l.chars().collect())
            .unwrap_or_default();
        let mut faces: Vec<Option<Image>> = (0..6).map(|_| None).collect();
        for (cell, c) in layout.iter().enumerate().take((rows * cols) as usize) {
            let face = match c {
                'R' => 0,
                'L' => 1,
                'U' => 2,
                'D' => 3,
                'F' => 4,
                'B' => 5,
                _ => continue,
            };
            let (r, k) = (cell as u32 / cols, cell as u32 % cols);
            faces[face] = Some(img.crop(k * w, r * h, w, h));
        }
        let blank = || {
            let mut b = Image::filled(w, h);
            b.rgba
                .iter_mut()
                .enumerate()
                .for_each(|(i, p)| *p = if i % 4 == 3 { 255 } else { 0 });
            b
        };
        return finish(faces.into_iter().map(|f| f.unwrap_or_else(blank)).collect());
    }
    let sides = [
        "fileright",
        "fileleft",
        "fileup",
        "filedown",
        "filefront",
        "fileback",
    ];
    if kind != TextureKind::TwoD && sides.iter().any(|k| a.contains_key(*k)) {
        let mut faces = Vec::with_capacity(6);
        for k in sides {
            let Some(file) = a.get(k) else {
                model.warn_once(format!(
                    "MJCF: texture {name:?} is missing its {k}; left out"
                ));
                return None;
            };
            faces.push(load(file, model)?);
        }
        if faces
            .iter()
            .any(|f| (f.width, f.height) != (faces[0].width, faces[0].height))
        {
            model.warn_once(format!(
                "MJCF: texture {name:?}'s faces differ in size; left out"
            ));
            return None;
        }
        return finish(faces);
    }
    model.warn_once(format!(
        "MJCF: texture {name:?} has no file and no built-in pattern; left out"
    ));
    None
}

/// A 2D texture from one image file, named `name` — a URDF material's
/// `<texture filename>`. `None`, with a warning, when it cannot be read.
pub(super) fn image_texture(
    name: &str,
    file: &str,
    assets: &dyn AssetResolver,
    model: &mut RobotModel,
) -> Option<RobotTexture> {
    let img = assets.resolve(file).and_then(|bytes| decode(file, &bytes));
    let Some(img) = img else {
        model.warn_once(format!(
            "URDF: texture {file:?} could not be read; left out"
        ));
        return None;
    };
    Some(RobotTexture {
        name: name.to_string(),
        kind: TextureKind::TwoD,
        width: img.width,
        height: img.height,
        faces: vec![img.rgba],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checker_quarters_and_edge_marks() {
        let mut img = builtin_2d("checker", 4, 4, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(&img.rgba[0..4], &[255, 0, 0, 255], "rgb1 top-left");
        assert_eq!(
            &img.rgba[(2 * 4) as usize..(2 * 4 + 4) as usize],
            &[0, 0, 255, 255],
            "rgb2 top-right"
        );
        mark(
            &mut img,
            &Marks {
                kind: "edge".into(),
                rgb: [0, 255, 0],
                random: 0.0,
            },
            &mut 1,
        );
        assert_eq!(&img.rgba[0..3], &[0, 255, 0]);
        // An inner pixel keeps its pattern.
        let inner = ((4 + 1) * 4) as usize;
        assert_eq!(&img.rgba[inner..inner + 3], &[255, 0, 0]);
    }

    /// The sky gradient: rgb1 straight up, rgb2 straight down, between at
    /// the horizon.
    #[test]
    fn cube_gradient_runs_from_up_to_down() {
        let faces = builtin_cube("gradient", 33, [1.0, 1.0, 1.0], [0.0, 0.0, 0.0]);
        let centre = ((16 * 33 + 16) * 4) as usize;
        assert!(faces[2].rgba[centre] > 250, "up: {}", faces[2].rgba[centre]);
        assert!(faces[3].rgba[centre] < 5, "down: {}", faces[3].rgba[centre]);
        let horizon = faces[0].rgba[centre];
        assert!((120..=135).contains(&horizon), "{horizon}");
        // Brighter toward the top of a side face.
        let top = ((1 * 33 + 16) * 4) as usize;
        assert!(faces[0].rgba[top] > horizon);
    }

    #[test]
    fn grid_layout_cuts_faces() {
        // A 2×3 grid image: each cell a different grey.
        let mut img = Image::filled(6, 4);
        for y in 0..4 {
            for x in 0..6 {
                let cell = (y / 2) * 3 + x / 2;
                img.set(x, y, [cell as u8 * 40; 3]);
            }
        }
        let mut model = RobotModel::default();
        let a: HashMap<String, String> = [
            ("name", "sky"),
            ("type", "skybox"),
            ("file", "sky.png"),
            ("gridsize", "2 3"),
            ("gridlayout", ".U.LFR"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let rgb = |_: &str, d: f32| [d; 3];
        let num = |k: &str, d: Vec<f32>| a.get(k).and_then(|v| floats(v).ok()).unwrap_or(d);
        let mut load = |_: &str, _: &mut RobotModel| Some(img.crop(0, 0, 6, 4));
        let t = read_texture_named(
            &a,
            TextureKind::Skybox,
            "sky".into(),
            &mut load,
            &mut model,
            &rgb,
            &num,
            false,
            false,
        )
        .unwrap();
        assert_eq!((t.width, t.height, t.faces.len()), (2, 2, 6));
        // Right is cell 5, left cell 3, up cell 1, front cell 4.
        assert_eq!(
            [t.faces[0][0], t.faces[1][0], t.faces[2][0], t.faces[4][0]],
            [200, 120, 40, 160]
        );
        // Down and back were not given: black.
        assert_eq!(&t.faces[3][0..4], &[0, 0, 0, 255]);
    }
}
