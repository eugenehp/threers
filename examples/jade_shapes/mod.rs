//! Signed distance fields shared by the JADE examples.
#![allow(dead_code)]
use threers_foam::V3;

pub fn rounded_box(p: V3, b: V3, r: f64) -> f64 {
    let q = p.map(f64::abs) - b;
    q.max(V3::ZERO).length() + q.max_elem().min(0.0) - r
}

/// A soap bar with a thin fin on top: thick and thin parts in one object.
pub fn soap(p: V3) -> f64 {
    let bar = rounded_box(p, V3::new(0.7, 0.25, 0.45), 0.2);
    let fin = rounded_box(p - V3::new(0.0, 0.55, 0.0), V3::new(0.5, 0.25, 0.02), 0.03);
    bar.min(fin)
}

pub const SOAP_LO: V3 = V3::new(-1.1, -0.7, -0.9);
pub const SOAP_HI: V3 = V3::new(1.1, 1.0, 0.9);
