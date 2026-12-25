//! The helper objects: AxesHelper/GridHelper/PolarGridHelper and the
//! line helpers (light, camera, arrow, plane, skeleton, box, normals), their
//! update rules and colours.

/// three.js r165 `ArrowHelper`'s head: `headLength` (default a fifth of the
/// length) and `headWidth` (default a fifth of the head's length).
pub fn arrow_head(length: f64, head_length: Option<f64>, head_width: Option<f64>) -> [f64; 2] {
    let head_length = head_length.unwrap_or(length * 0.2);
    [head_length, head_width.unwrap_or(head_length * 0.2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_head_defaults() {
        assert_eq!(arrow_head(1.0, None, None), [0.2, 0.2 * 0.2]);
        assert_eq!(arrow_head(1.0, Some(0.5), None), [0.5, 0.1]);
        assert_eq!(arrow_head(1.0, Some(0.5), Some(0.3)), [0.5, 0.3]);
    }
}
