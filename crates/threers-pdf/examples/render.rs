//! `cargo run --release --example render -- in.pdf out-dir [scale] [first page] [last page]`:
//! pages drawn to PNGs, with how long each took.

use std::io::Write;

fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let crc = |b: &[u8]| {
        let mut c = 0xFFFF_FFFFu32;
        for &x in b {
            c ^= x as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    };
    let chunk = |out: &mut Vec<u8>, kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    };
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for row in rgba.chunks_exact(w as usize * 4) {
        raw.push(0);
        for p in row.as_chunks::<4>().0 {
            raw.extend_from_slice(&p[..3]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(
        &mut out,
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6),
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (input, dir) = (&args[1], std::path::PathBuf::from(&args[2]));
    let scale: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1.5);
    let t = std::time::Instant::now();
    let doc = match threers_pdf::Pdf::open(std::fs::read(input).expect("read")) {
        Ok(d) => d,
        Err(e) => {
            println!("{input}: {e}");
            return;
        }
    };
    println!(
        "{input}: {} pages, opened in {:?}",
        doc.page_count(),
        t.elapsed()
    );
    std::fs::create_dir_all(&dir).unwrap();
    let first: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let last: usize = args
        .get(5)
        .and_then(|s| s.parse().ok())
        .unwrap_or(first + 2)
        .min(doc.page_count().saturating_sub(1));
    for i in first..=last {
        let t = std::time::Instant::now();
        let p = doc.render(i, scale).unwrap();
        let took = t.elapsed();
        let path = dir.join(format!("page-{i:03}.png"));
        std::fs::File::create(&path)
            .unwrap()
            .write_all(&png(p.width, p.height, &p.rgba))
            .unwrap();
        println!("  page {i}: {}×{} in {took:?}", p.width, p.height);
    }
}
