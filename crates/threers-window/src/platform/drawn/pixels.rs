//! Pictures as both the drawn systems have them, and a PNG of one.

use std::sync::Arc;
use std::time::Duration;

/// A picture's: red first, not premultiplied.
#[derive(Clone, PartialEq)]
pub(in super::super) struct Pixels {
    pub(in super::super) width: u32,
    pub(in super::super) height: u32,
    pub(in super::super) rgba: Arc<[u8]>,
}

impl Pixels {
    /// From premultiplied and blue first, as canvases have it.
    pub(super) fn of_bgra(width: u32, height: u32, stride: usize, data: &[u8]) -> Self {
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for row in data.chunks(stride).take(height as usize) {
            for p in row.as_chunks::<4>().0.iter().take(width as usize) {
                let a = u32::from(p[3]);
                let un = |c: u8| match a {
                    0 => 0,
                    a => ((u32::from(c) * 255 + a / 2) / a).min(255) as u8,
                };
                rgba.extend([un(p[2]), un(p[1]), un(p[0]), p[3]]);
            }
        }
        Self {
            width,
            height,
            rgba: rgba.into(),
        }
    }

    pub(super) fn half(&self) -> Self {
        let (w, h) = (self.width / 2, self.height / 2);
        let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
        let at = |x: u32, y: u32| {
            let i = (y as usize * self.width as usize + x as usize) * 4;
            &self.rgba[i..i + 4]
        };
        for y in 0..h {
            for x in 0..w {
                let (x, y) = (x * 2, y * 2);
                let all = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
                let a: u32 = all.iter().map(|p| u32::from(p[3])).sum();
                for i in 0..3 {
                    let c: u32 = all.iter().map(|p| u32::from(p[i]) * u32::from(p[3])).sum();
                    rgba.push((c / a.max(1)) as u8);
                }
                rgba.push((a / 4) as u8);
            }
        }
        Self {
            width: w,
            height: h,
            rgba: rgba.into(),
        }
    }

    pub(super) fn png(&self) -> Vec<u8> {
        png(self.width, self.height, &self.rgba)
    }
}

/// A PNG that is not compressed: for files of a moment and an icon or two.
pub(super) fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let crc = |data: &[u8]| {
        !data.iter().fold(!0u32, |mut c, b| {
            c ^= u32::from(*b);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            c
        })
    };
    let mut raw = Vec::new();
    for row in rgba.chunks(width as usize * 4) {
        raw.push(0);
        raw.extend(row);
    }
    let mut z = vec![0x78, 1];
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(b) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none()));
        z.extend((b.len() as u16).to_le_bytes());
        z.extend((!(b.len() as u16)).to_le_bytes());
        z.extend(b);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), v| {
        let a = (a + u32::from(*v)) % 65521;
        (a, (b + a) % 65521)
    });
    z.extend((b << 16 | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut head = Vec::new();
    head.extend(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    head.extend([8, 6, 0, 0, 0]);
    for (kind, data) in [(b"IHDR", &head), (b"IDAT", &z), (b"IEND", &Vec::new())] {
        out.extend((data.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend(kind);
        out.extend(data);
        let c = crc(&out[from..]);
        out.extend(c.to_be_bytes());
    }
    out
}

/// A picture that may move: each frame and how long it stays.
pub(in super::super) type Frames = Vec<(Pixels, Duration)>;
