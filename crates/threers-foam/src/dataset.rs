//! Multi-view, multi-light (OLAT) image sets: one point light per image.
//!
//! On disk, a directory with `views.txt` — one line per image:
//!
//! ```text
//! <file> <pose> <light> cam px py pz tx ty tz fov_y light lx ly lz r g b
//! ```
//!
//! — and each `<file>` raw little-endian `f32` RGBA, row-major, linear,
//! with alpha the object's coverage.

use crate::jade::{Camera, PointLight};
use crate::vec::V3;
use std::io;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct View {
    pub file: String,
    pub pose: usize,
    pub light_index: usize,
    pub camera: Camera,
    pub target: V3,
    pub fov_y: f64,
    pub light: PointLight,
    /// Linear RGBA, row-major.
    pub rgba: Vec<f32>,
}

impl View {
    pub fn pixel(&self, x: usize, y: usize) -> [f32; 4] {
        let i = (y * self.camera.width as usize + x) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

#[derive(Clone, Debug, Default)]
pub struct Dataset {
    pub width: u32,
    pub height: u32,
    pub views: Vec<View>,
}

impl Dataset {
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut index = String::new();
        for v in &self.views {
            let c = &v.camera;
            index += &format!(
                "{} {} {} cam {} {} {} {} {} {} {} light {} {} {} {} {} {}\n",
                v.file,
                v.pose,
                v.light_index,
                c.position.x(),
                c.position.y(),
                c.position.z(),
                v.target.x(),
                v.target.y(),
                v.target.z(),
                v.fov_y,
                v.light.position.x(),
                v.light.position.y(),
                v.light.position.z(),
                v.light.intensity[0],
                v.light.intensity[1],
                v.light.intensity[2],
            );
            let bytes: Vec<u8> = v.rgba.iter().flat_map(|f| f.to_le_bytes()).collect();
            std::fs::write(dir.join(&v.file), bytes)?;
        }
        std::fs::write(
            dir.join("views.txt"),
            format!("size {} {}\n{index}", self.width, self.height),
        )
    }

    pub fn load(dir: &Path) -> io::Result<Dataset> {
        let text = std::fs::read_to_string(dir.join("views.txt"))?;
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        let mut lines = text.lines();
        let size: Vec<u32> = lines
            .next()
            .ok_or_else(|| bad("empty views.txt"))?
            .split_whitespace()
            .skip(1)
            .map(|s| s.parse().map_err(|_| bad("size")))
            .collect::<Result<_, _>>()?;
        let (w, h) = (size[0], size[1]);
        let mut views = Vec::new();
        for line in lines {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 18 {
                continue;
            }
            let num = |i: usize| -> io::Result<f64> { f[i].parse().map_err(|_| bad("number")) };
            let pos = V3::new(num(4)?, num(5)?, num(6)?);
            let target = V3::new(num(7)?, num(8)?, num(9)?);
            let fov = num(10)?;
            let light = PointLight {
                position: V3::new(num(12)?, num(13)?, num(14)?),
                intensity: [num(15)?, num(16)?, num(17)?],
            };
            let bytes = std::fs::read(dir.join(f[0]))?;
            let rgba: Vec<f32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            if rgba.len() != (w * h * 4) as usize {
                return Err(bad("image size"));
            }
            views.push(View {
                file: f[0].to_string(),
                pose: f[1].parse().map_err(|_| bad("pose"))?,
                light_index: f[2].parse().map_err(|_| bad("light"))?,
                camera: Camera::look_at(pos, target, V3::new(0.0, 1.0, 0.0), fov, w, h),
                target,
                fov_y: fov,
                light,
                rgba,
            });
        }
        Ok(Dataset {
            width: w,
            height: h,
            views,
        })
    }
}

/// Points spread over a sphere (Fibonacci lattice).
pub fn fibonacci_sphere(n: usize, radius: f64, center: V3) -> Vec<V3> {
    let ga = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    (0..n)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let r = (1.0 - y * y).sqrt();
            let th = ga * i as f64;
            center + V3::new(r * th.cos(), y, r * th.sin()) * radius
        })
        .collect()
}
