//! Vertices in one place, made one.

use std::collections::HashMap;

/// For each place, which point it is, and for each point, the first place it
/// was. Places a millionth of the whole apart are one: a sphere's seam does not
/// quite meet in rounding.
pub(crate) fn weld(places: &[[f32; 3]]) -> (Vec<u32>, Vec<u32>) {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in places {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = (0..3)
        .map(|k| f64::from(hi[k]) - f64::from(lo[k]))
        .fold(0.0, f64::max);
    let near = (size * 1e-6).max(f64::from(f32::MIN_POSITIVE));
    let cell = near * 16.0;
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let (mut of, mut first) = (Vec::with_capacity(places.len()), Vec::<u32>::new());
    for (n, p) in places.iter().enumerate() {
        let at = p.map(|c| f64::from(c) / cell);
        let own = at.map(|c| c.floor() as i64);
        // Only beside a wall of its cell can the other be in the next.
        let next = [0, 1, 2].map(|k| {
            let t = at[k] - at[k].floor();
            if t < 1.0 / 16.0 {
                -1
            } else if t > 15.0 / 16.0 {
                1
            } else {
                0
            }
        });
        let mut found = None;
        'cells: for m in 0..8 {
            if (0..3).any(|k| m >> k & 1 == 1 && next[k] == 0) {
                continue;
            }
            let key = [0, 1, 2].map(|k| own[k] + if m >> k & 1 == 1 { next[k] } else { 0 });
            for &i in grid.get(&key).into_iter().flatten() {
                let q = places[first[i as usize] as usize];
                let d = [0, 1, 2].map(|k| f64::from(p[k]) - f64::from(q[k]));
                if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= near * near {
                    found = Some(i);
                    break 'cells;
                }
            }
        }
        of.push(found.unwrap_or_else(|| {
            let i = first.len() as u32;
            first.push(n as u32);
            grid.entry(own).or_default().push(i);
            i
        }));
    }
    (of, first)
}
