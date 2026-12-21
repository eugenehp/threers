//! Times Delaunay construction and foam geometry for a point count.
use std::time::Instant;
use threers_foam::{foam::Foam, V3};

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(200_000);
    let mut s = 1u64;
    let mut r = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let pts: Vec<V3> = (0..n).map(|_| V3::new(r(), r(), r())).collect();
    let t = Instant::now();
    let (foam, _) = Foam::new(&pts);
    println!("foam of {n}: {:.2?}, {} edges", t.elapsed(), foam.adj.len());
    let t = Instant::now();
    let g = foam.geometry();
    println!(
        "geometry: {:.2?}, volume {:.4}",
        t.elapsed(),
        g.volume.iter().sum::<f64>()
    );
}
