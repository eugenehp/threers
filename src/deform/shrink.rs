//! Vertices moved onto another mesh.

use super::{places, unit, with_places, DeformError};
use crate::brush::Surface;
use crate::core::BufferGeometry;
use crate::math::Vector3;

/// How each vertex finds its place on the target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShrinkWrap {
    /// The nearest place on the target.
    Nearest,
    /// The first place the target is met along a direction, or against it
    /// if it is not met along it. A vertex whose line misses stays put.
    Along(Vector3),
    /// Along the vertex's own normal, out or in, whichever is nearer. The
    /// mesh needs normals; a vertex whose line misses stays put.
    Normal,
}

/// `mesh` with its vertices moved onto `target`, then `offset` out from it
/// along the target's face (on the side the vertex came from), and `amount`
/// of the way there: 1 all the way.
pub fn shrink_wrap(
    mesh: &BufferGeometry,
    target: &BufferGeometry,
    how: ShrinkWrap,
    offset: f32,
    amount: f32,
) -> Result<BufferGeometry, DeformError> {
    let on = Surface::new(target).map_err(|e| DeformError(e.0))?;
    let all = places(mesh)?;
    let normals = mesh.get_attribute("normal");
    let both = |p: Vector3, way: Vector3| {
        let way = unit(way)?;
        let (fore, back) = (on.cast(p, way), on.cast(p, way * -1.0));
        match (fore, back) {
            (Some(f), Some(b)) if (b.at - p).length() < (f.at - p).length() => Some(b),
            (Some(f), _) => Some(f),
            (None, b) => b,
        }
    };
    let moved: Vec<Vector3> = (all.iter().enumerate())
        .map(|(v, &p)| {
            let touch = match how {
                ShrinkWrap::Nearest => Some(on.nearest(p)),
                ShrinkWrap::Along(way) => {
                    unit(way).and_then(|w| on.cast(p, w).or_else(|| on.cast(p, w * -1.0)))
                }
                ShrinkWrap::Normal => normals
                    .and_then(|n| n.array.get(v * 3..v * 3 + 3))
                    .and_then(|n| both(p, Vector3::new(n[0], n[1], n[2]))),
            };
            let Some(touch) = touch else { return p };
            // Out on the side the vertex was on; the face's own when on it.
            let side = if (p - touch.at).dot(touch.normal) < 0.0 {
                -1.0
            } else {
                1.0
            };
            p.lerp(touch.at + touch.normal * (offset * side), amount)
        })
        .collect();
    Ok(with_places(mesh, &moved))
}
