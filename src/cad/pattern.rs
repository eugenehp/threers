//! Faces of a part laid flat.

use super::history::Part;
use super::snap::triangles;
use crate::brep::Surface;
use crate::flatten::{flatten_with, FlattenError, FlattenOptions, Pattern};
use crate::math::Matrix4;
use crate::nurbs::{v3, V3};
use std::collections::HashMap;

impl Part {
    /// Lays faces that hang together flat, as one pattern to cut.
    ///
    /// Lengths are those along the faces themselves, so a tube comes out as
    /// wide as it is round, however roughly `tolerance` divides it. A seam in
    /// `options` is two points of the mesh this makes, which only
    /// [`flatten`](crate::flatten::flatten) with one's own mesh can know; use
    /// [`FlattenOptions::cut_above`] here.
    ///
    /// ```
    /// use threers::cad::{Feature, Frame, History, Sketch};
    /// use threers::flatten::FlattenOptions;
    /// use threers::Params;
    ///
    /// let mut disc = Sketch::new();
    /// let c = disc.point([0.0, 0.0]);
    /// disc.circle(c, 5.0);
    /// let mut can = History::new(1e-2);
    /// let disc = can.add("disc", Feature::sketch(disc, Frame::XY));
    /// can.add("can", Feature::extrude(disc, 8.0));
    /// let can = can.rebuild(&Params::new())?;
    /// // The side: the one face that is not flat.
    /// let side = (0..can.body.faces().len())
    ///     .find(|&f| can.body.surfaces()[can.body.faces()[f].surface].kind() == "cylinder")
    ///     .unwrap();
    /// let label = can.flatten(&[side], 1e-2, &FlattenOptions::default())?;
    /// let [w, h] = label.size();
    /// assert!((w - 10.0 * std::f64::consts::PI).abs() < 1e-3 && (h - 8.0).abs() < 1e-3);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn flatten(
        &self,
        faces: &[usize],
        tolerance: f64,
        options: &FlattenOptions,
    ) -> Result<Pattern, FlattenError> {
        let (mesh, _, face_of) = self.body.tessellate_faces(tolerance);
        let mut number: HashMap<[u64; 3], usize> = HashMap::new();
        let mut points: Vec<V3> = Vec::new();
        let mut tris: Vec<[usize; 3]> = Vec::new();
        // Whose each edge is: a round face's before a flat one's, whose own
        // edges there are only as good as the round one's.
        let mut whose: HashMap<[usize; 2], usize> = HashMap::new();
        let flat = |f: usize| {
            let surface = self.body.faces()[f].surface;
            matches!(self.body.surfaces()[surface], Surface::Plane { .. })
        };
        for (t, i) in triangles(&mesh, &Matrix4::identity()) {
            let f = face_of[i] as usize;
            if !faces.contains(&f) {
                continue;
            }
            let t = t.map(|p| {
                let bits = p.map(|c| (c + 0.0).to_bits());
                *number.entry(bits).or_insert_with(|| {
                    points.push(p);
                    points.len() - 1
                })
            });
            tris.push(t);
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let own = whose.entry([a.min(b), a.max(b)]).or_insert(f);
                if flat(*own) {
                    *own = f;
                }
            }
        }
        let length = |a: usize, b: usize| {
            let (p, q) = (points[a], points[b]);
            let straight = v3::dist(p, q);
            let f = whose[&[a.min(b), a.max(b)]];
            if flat(f) {
                return straight;
            }
            let surface = &self.body.surfaces()[self.body.faces()[f].surface];
            let middle = v3::scale(v3::add(p, q), 0.5);
            let Some((u, v)) = surface.invert(middle) else {
                return straight;
            };
            let m = surface.point(u, v);
            // By way of the middle it is most of what is missing longer: the
            // rest is a third of that.
            let bent = v3::dist(p, m) + v3::dist(m, q);
            // A middle that is somewhere else is no middle.
            if bent > 1.2 * straight {
                return straight;
            }
            (4.0 * bent - straight) / 3.0
        };
        flatten_with(&points, &tris, options, &length)
    }
}
