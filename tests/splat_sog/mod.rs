//! A SOG written by hand to the format, as `splat-transform`'s writer lays
//! one out (`sog_members`): shared by the native splat tests and the browser
//! ones, so neither checks the reader against the reader.

use threers::splats::{sh_rest_coefficients, GaussianSplats, SH_C0};

fn to_u8(x: f32) -> u8 {
    x.round().clamp(0.0, 255.0) as u8
}

fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let l = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    q.map(|v| v / l)
}

pub fn webp(rgba: &[u8], width: usize) -> Vec<u8> {
    let mut out = Vec::new();
    image_webp::WebPEncoder::new(&mut out)
        .encode(
            rgba,
            width as u32,
            (rgba.len() / 4 / width) as u32,
            image_webp::ColorType::Rgba8,
        )
        .unwrap();
    out
}

/// 256 entries evenly over `lo..=hi`, and the nearest entry's index.
pub fn codebook(lo: f32, hi: f32) -> (Vec<f32>, impl Fn(f32) -> u8) {
    let book = (0..256)
        .map(|k| lo + (hi - lo) * k as f32 / 255.0)
        .collect();
    (book, move |v: f32| to_u8((v - lo) / (hi - lo) * 255.0))
}

/// [`sog_file`]'s members, unzipped: `meta.json` and its images, by name.
pub fn sog_members(s: &GaussianSplats, version: u32, file_bands: u32) -> Vec<(String, Vec<u8>)> {
    let n = s.len();
    let log = |v: f32| v.signum() * (v.abs() + 1.0).ln();
    let (mut mins, mut maxs) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &s.positions {
        for k in 0..3 {
            mins[k] = mins[k].min(log(p[k]));
            maxs[k] = maxs[k].max(log(p[k]));
        }
    }
    let (mut lo, mut hi) = (vec![], vec![]);
    for p in &s.positions {
        for k in 0..3 {
            let q = ((log(p[k]) - mins[k]) / (maxs[k] - mins[k]) * 65535.0).round() as u32;
            lo.push(q as u8);
            hi.push((q >> 8) as u8);
        }
        lo.push(255);
        hi.push(255);
    }
    let mut quats = vec![];
    for q in &s.rotations {
        let [x, y, z, w] = normalize_quat(*q);
        if version == 3 {
            let s = if w < 0.0 { -1.0 } else { 1.0 };
            let (w, v) = (w * s, [x * s, y * s, z * s]);
            let sv = v.iter().map(|c| c * c).sum::<f32>().sqrt();
            let k = if sv > 1e-12 { sv.atan2(w) / sv } else { 1.0 } / std::f32::consts::FRAC_PI_2;
            quats.extend(v.map(|c| to_u8(c * k * 127.0 + 128.0)));
            quats.push(255);
        } else {
            let wxyz = [w, x, y, z];
            let largest = (0..4)
                .max_by(|&a, &b| wxyz[a].abs().total_cmp(&wxyz[b].abs()))
                .unwrap();
            let sign = wxyz[largest].signum();
            for (j, &c) in wxyz.iter().enumerate() {
                if j != largest {
                    quats.push(to_u8(
                        (c * sign * std::f32::consts::SQRT_2 * 0.5 + 0.5) * 255.0,
                    ));
                }
            }
            quats.push(252 + largest as u8);
        }
    }
    let (scale_book, scale_q) = codebook(-7.0, 0.5);
    let scales: Vec<u8> = s
        .scales
        .iter()
        .flat_map(|v| {
            [
                scale_q(v[0].ln()),
                scale_q(v[1].ln()),
                scale_q(v[2].ln()),
                255,
            ]
        })
        .collect();
    let (color_book, color_q) = codebook(-2.5, 2.5);
    let sh0: Vec<u8> = (0..n)
        .flat_map(|i| {
            let c = s.colors[i].map(|c| color_q((c - 0.5) / SH_C0));
            let a = s.opacities[i];
            let a = if version == 3 {
                to_u8(a.sqrt() * 204.0)
            } else {
                to_u8(a * 255.0)
            };
            [c[0], c[1], c[2], a]
        })
        .collect();
    let mut files = vec![
        ("means_l.webp", webp(&lo, n)),
        ("means_u.webp", webp(&hi, n)),
        ("quats.webp", webp(&quats, n)),
        ("scales.webp", webp(&scales, n)),
        ("sh0.webp", webp(&sh0, n)),
    ];
    let mut meta = serde_json::json!({
        "version": version,
        "count": n,
        "means": {"mins": mins, "maxs": maxs, "files": ["means_l.webp", "means_u.webp"]},
        "scales": {"codebook": scale_book, "files": ["scales.webp"]},
        "quats": {"files": ["quats.webp"]},
        "sh0": {"codebook": color_book, "files": ["sh0.webp"]},
    });
    if file_bands > 0 {
        let rest = sh_rest_coefficients(s.sh_degree);
        let stored = ((file_bands + 1) * (file_bands + 1) - 1) as usize;
        let (book, q) = codebook(-1.0, 1.0);
        let rows = n.div_ceil(64);
        let mut centroids = vec![0u8; rows * 64 * stored * 4];
        let mut labels = vec![];
        for i in 0..n {
            for j in 0..stored {
                let at = ((i / 64) * 64 * stored + (i % 64) * stored + j) * 4;
                let c: [f32; 3] = if j < rest {
                    std::array::from_fn(|c| s.sh[(i * rest + j) * 3 + c])
                } else {
                    [0.9; 3]
                };
                centroids[at..at + 4].copy_from_slice(&[q(c[0]), q(c[1]), q(c[2]), 255]);
            }
            labels.extend_from_slice(&[i as u8, (i >> 8) as u8, (i >> 16) as u8, 255]);
        }
        files.push(("shN_centroids.webp", webp(&centroids, 64 * stored)));
        files.push(("shN_labels.webp", webp(&labels, n)));
        meta["shN"] = serde_json::json!({
            "count": n, "bands": file_bands, "codebook": book,
            "files": ["shN_centroids.webp", "shN_labels.webp"],
        });
    }
    files.push(("meta.json", serde_json::to_vec(&meta).unwrap()));
    files.into_iter().map(|(n, b)| (n.to_string(), b)).collect()
}
