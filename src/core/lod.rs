//! Level of detail: three.js's `LOD`. A group whose children are the same
//! thing at decreasing detail, each shown from its own distance outward, so
//! one of them is visible at a time.

use super::{ObjectArena, ObjectId};
use crate::math::Vector3;

/// One level of an [`Lod`]: the child shown from `distance` outward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodLevel {
    pub object: ObjectId,
    /// From how far, in world units, this level replaces the one before it.
    pub distance: f32,
    /// Share of `distance` the camera must come back inside before a level
    /// that is showing gives way again, so one sitting at the boundary does
    /// not swap every frame: 0.1 switches in at 10 and back out at 9.
    pub hysteresis: f32,
}

/// The levels of an LOD node ([`Object3D::lod`](super::Object3D::lod)),
/// three.js r165's `LOD`. The node's world position is where distance is
/// measured from; [`ObjectArena::update_lod`] shows the level for a camera
/// and hides the rest, which a renderer does on its own for every visible LOD
/// with [`auto_update`](Self::auto_update) on, as three.js's does.
#[derive(Debug, Clone, PartialEq)]
pub struct Lod {
    /// Sorted by `distance`, nearest first.
    pub levels: Vec<LodLevel>,
    /// three.js `autoUpdate`: renderers choose the level each frame. Off,
    /// levels change only through [`ObjectArena::update_lod`]. Default `true`.
    pub auto_update: bool,
    current: usize,
}

impl Default for Lod {
    fn default() -> Self {
        Self {
            levels: Vec::new(),
            auto_update: true,
            current: 0,
        }
    }
}

impl Lod {
    /// three.js `getCurrentLevel()`: the index into [`levels`](Self::levels)
    /// of the level the last update showed.
    pub fn current_level(&self) -> usize {
        self.current
    }

    /// Insert a level in distance order, after any at the same distance — as
    /// three.js's `addLevel` does, which also takes the distance's magnitude.
    fn insert(&mut self, object: ObjectId, distance: f32, hysteresis: f32) {
        let distance = distance.abs();
        let at = self
            .levels
            .iter()
            .position(|l| distance < l.distance)
            .unwrap_or(self.levels.len());
        self.levels.insert(
            at,
            LodLevel {
                object,
                distance,
                hysteresis,
            },
        );
    }
}

impl ObjectArena {
    /// three.js `lod.addLevel(object, distance, hysteresis)`: make `object` a
    /// child of `lod` shown from `distance` outward. Does nothing unless `lod`
    /// is an LOD node.
    pub fn add_lod_level(
        &mut self,
        lod: ObjectId,
        object: ObjectId,
        distance: f32,
        hysteresis: f32,
    ) {
        let Some(levels) = self.nodes.get_mut(lod).and_then(|n| n.lod.as_mut()) else {
            return;
        };
        levels.insert(object, distance, hysteresis);
        self.add_child(lod, object);
    }

    /// three.js `lod.getObjectForDistance(distance)`: the level to show at
    /// `distance`, with the hysteresis of the level showing now. `None` for an
    /// LOD without levels, or not an LOD.
    pub fn lod_object_for_distance(&self, lod: ObjectId, distance: f32) -> Option<ObjectId> {
        let levels = &self.nodes.get(lod)?.lod.as_ref()?.levels;
        let first = levels.first()?;
        let mut pick = first.object;
        for level in &levels[1..] {
            if distance < self.switch_distance(level) {
                break;
            }
            pick = level.object;
        }
        Some(pick)
    }

    /// three.js `lod.update(camera)` for a camera at `eye`: show the level
    /// for the distance from `eye` to the LOD's world position and hide the
    /// others. World matrices must be current. With fewer than two levels it
    /// does nothing, as three.js does. three.js divides the distance by the
    /// camera's zoom; threers cameras have none, so it is the distance.
    pub fn update_lod(&mut self, lod: ObjectId, eye: Vector3) {
        if let Some(node) = self.nodes.get(lod) {
            let distance = eye.distance_to(node.world_position());
            self.update_lod_at_distance(lod, distance);
        }
    }

    /// [`update_lod`](Self::update_lod) for a camera `distance` away, for a
    /// caller that has measured it — three.js divides it by the camera's
    /// zoom, which a caller that has one can do first.
    pub fn update_lod_at_distance(&mut self, lod: ObjectId, distance: f32) {
        let Some(levels) = self
            .nodes
            .get(lod)
            .and_then(|n| n.lod.as_ref())
            .map(|l| l.levels.clone())
        else {
            return;
        };
        if levels.len() < 2 {
            return;
        }

        // three.js's loop, reading each level's visibility as it goes: a
        // level just switched on here counts as showing for the next.
        self.set_visible(levels[0].object, true);
        let mut i = 1;
        while i < levels.len() {
            if distance < self.switch_distance(&levels[i]) {
                break;
            }
            self.set_visible(levels[i - 1].object, false);
            self.set_visible(levels[i].object, true);
            i += 1;
        }
        if let Some(l) = self.nodes.get_mut(lod).and_then(|n| n.lod.as_mut()) {
            l.current = i - 1;
        }
        for level in &levels[i..] {
            self.set_visible(level.object, false);
        }
    }

    /// Update every LOD with [`auto_update`](Lod::auto_update) under `root`
    /// that a render would reach, for a camera at `eye` with three.js's
    /// `zoom` ([`Camera::zoom`](crate::cameras::Camera::zoom)): each picks its
    /// level for its distance from `eye` divided by `zoom`, as three.js's
    /// renderer has every LOD do as it walks the scene. Each LOD is updated
    /// before its children are walked, so a level hidden here takes the LODs
    /// inside it out of this update.
    pub fn update_lods(&mut self, root: ObjectId, eye: Vector3, zoom: f32) {
        let zoom = if zoom > 0.0 { zoom } else { 1.0 };
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(node) = self.nodes.get(id) else {
                continue;
            };
            if !node.visible {
                continue;
            }
            if node.lod.as_ref().is_some_and(|l| l.auto_update) {
                let distance = eye.distance_to(node.world_position()) / zoom;
                self.update_lod_at_distance(id, distance);
            }
            // Reversed, so children pop in order.
            stack.extend(self.nodes[id].children.iter().rev().copied());
        }
    }

    /// The distance from which `level` shows, less its hysteresis while it
    /// is showing. A level whose object is gone counts as hidden.
    fn switch_distance(&self, level: &LodLevel) -> f32 {
        let showing = self.nodes.get(level.object).is_some_and(|n| n.visible);
        if showing {
            level.distance - level.distance * level.hysteresis
        } else {
            level.distance
        }
    }

    fn set_visible(&mut self, id: ObjectId, visible: bool) {
        if let Some(n) = self.nodes.get_mut(id) {
            n.visible = visible;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;

    /// An LOD at the origin with levels at 0, 10 and 50.
    fn three_levels() -> (ObjectArena, ObjectId, [ObjectId; 3]) {
        let mut arena = ObjectArena::new();
        let lod = arena.insert(Object3D::lod());
        let near = arena.insert(Object3D::group());
        let mid = arena.insert(Object3D::group());
        let far = arena.insert(Object3D::group());
        // Out of order, and one negative: sorted by magnitude, as three.js does.
        arena.add_lod_level(lod, far, -50.0, 0.0);
        arena.add_lod_level(lod, near, 0.0, 0.0);
        arena.add_lod_level(lod, mid, 10.0, 0.0);
        arena.update_world_matrices(lod, crate::math::Matrix4::identity());
        (arena, lod, [near, mid, far])
    }

    fn shown(arena: &ObjectArena, ids: [ObjectId; 3]) -> [bool; 3] {
        ids.map(|id| arena.get(id).unwrap().visible)
    }

    fn at(z: f32) -> Vector3 {
        Vector3::new(0.0, 0.0, z)
    }

    /// Exactly one level shows, the one whose range holds the distance, and
    /// each is a child of the LOD.
    #[test]
    fn shows_the_level_for_the_distance() {
        let (mut arena, lod, ids) = three_levels();
        let levels = &arena.get(lod).unwrap().lod.as_ref().unwrap().levels;
        assert_eq!(
            levels.iter().map(|l| l.distance).collect::<Vec<_>>(),
            [0.0, 10.0, 50.0]
        );
        assert_eq!(arena.get(lod).unwrap().children.len(), 3);

        for (z, want, level) in [
            (5.0, [true, false, false], 0),
            (10.0, [false, true, false], 1), // the boundary belongs to the far side
            (49.0, [false, true, false], 1),
            (80.0, [false, false, true], 2),
            (1.0, [true, false, false], 0),
        ] {
            arena.update_lod(lod, at(z));
            assert_eq!(shown(&arena, ids), want, "at {z}");
            assert_eq!(
                arena
                    .get(lod)
                    .unwrap()
                    .lod
                    .as_ref()
                    .unwrap()
                    .current_level(),
                level
            );
        }
    }

    /// Distance is from the LOD's world position, not its local one.
    #[test]
    fn measures_from_the_world_position() {
        let (mut arena, lod, ids) = three_levels();
        let parent = arena.insert(Object3D::group());
        arena.get_mut(parent).unwrap().position = at(100.0);
        arena.add_child(parent, lod);
        arena.update_world_matrices(parent, crate::math::Matrix4::identity());
        arena.update_lod(lod, at(105.0));
        assert_eq!(shown(&arena, ids), [true, false, false]);
    }

    /// A showing level holds until the camera comes back inside its
    /// distance less the hysteresis share; a hidden one switches in at its
    /// distance.
    #[test]
    fn hysteresis_holds_a_showing_level() {
        let mut arena = ObjectArena::new();
        let lod = arena.insert(Object3D::lod());
        let [a, b] = [(); 2].map(|_| arena.insert(Object3D::group()));
        arena.add_lod_level(lod, a, 0.0, 0.0);
        arena.add_lod_level(lod, b, 10.0, 0.1);
        arena.update_world_matrices(lod, crate::math::Matrix4::identity());

        // Every level starts visible, so the first update already applies
        // b's band (as in three.js); start from near to hide it.
        arena.update_lod(lod, at(1.0));
        arena.update_lod(lod, at(9.5));
        assert!(arena.get(a).unwrap().visible && !arena.get(b).unwrap().visible);
        arena.update_lod(lod, at(10.0));
        assert!(arena.get(b).unwrap().visible, "switches in at its distance");
        arena.update_lod(lod, at(9.5));
        assert!(arena.get(b).unwrap().visible, "held inside the band");
        arena.update_lod(lod, at(8.9));
        assert!(arena.get(a).unwrap().visible && !arena.get(b).unwrap().visible);

        assert_eq!(arena.lod_object_for_distance(lod, 9.5), Some(a));
    }

    /// One level is left alone, as in three.js; an LOD whose levels are all
    /// hidden by the caller is not, and none is updated under a hidden parent
    /// or with auto-update off.
    #[test]
    fn update_lods_follows_what_a_render_reaches() {
        let (mut arena, lod, ids) = three_levels();
        let root = arena.insert(Object3D::group());
        arena.add_child(root, lod);
        arena.update_world_matrices(root, crate::math::Matrix4::identity());

        arena.update_lods(root, at(80.0), 1.0);
        assert_eq!(shown(&arena, ids), [false, false, true]);

        arena
            .get_mut(lod)
            .unwrap()
            .lod
            .as_mut()
            .unwrap()
            .auto_update = false;
        arena.update_lods(root, at(1.0), 1.0);
        assert_eq!(shown(&arena, ids), [false, false, true], "auto-update off");

        arena
            .get_mut(lod)
            .unwrap()
            .lod
            .as_mut()
            .unwrap()
            .auto_update = true;
        arena.get_mut(root).unwrap().visible = false;
        arena.update_lods(root, at(1.0), 1.0);
        assert_eq!(
            shown(&arena, ids),
            [false, false, true],
            "under a hidden parent"
        );

        let mut single = ObjectArena::new();
        let l = single.insert(Object3D::lod());
        let only = single.insert(Object3D::group());
        single.add_lod_level(l, only, 0.0, 0.0);
        single.get_mut(only).unwrap().visible = false;
        single.update_lod(l, at(1.0));
        assert!(!single.get(only).unwrap().visible, "one level: untouched");
    }

    /// A render divides the distance by the camera's zoom, as three.js's
    /// `lod.update(camera)` does: zoomed in 2x from 80, the LOD picks the
    /// level for 40; a zoom of 0 or less is taken as 1.
    #[test]
    fn update_lods_divides_by_zoom() {
        let (mut arena, lod, ids) = three_levels();
        let root = arena.insert(Object3D::group());
        arena.add_child(root, lod);
        arena.update_world_matrices(root, crate::math::Matrix4::identity());

        arena.update_lods(root, at(80.0), 2.0);
        assert_eq!(shown(&arena, ids), [false, true, false]);
        arena.update_lods(root, at(80.0), 1.0);
        assert_eq!(shown(&arena, ids), [false, false, true]);
        arena.update_lods(root, at(30.0), 0.5);
        assert_eq!(
            shown(&arena, ids),
            [false, false, true],
            "zoomed out: farther"
        );
        arena.update_lods(root, at(80.0), 0.0);
        assert_eq!(shown(&arena, ids), [false, false, true], "no zoom: 1");
    }

    /// A nested LOD inside a level the outer one hides is not updated.
    #[test]
    fn nested_lod_under_a_hidden_level_is_skipped() {
        let (mut arena, outer, [near, _, _]) = three_levels();
        let inner = arena.insert(Object3D::lod());
        let [x, y] = [(); 2].map(|_| arena.insert(Object3D::group()));
        arena.add_lod_level(inner, x, 0.0, 0.0);
        arena.add_lod_level(inner, y, 1.0, 0.0);
        arena.add_child(near, inner);
        arena.update_world_matrices(outer, crate::math::Matrix4::identity());

        arena.update_lods(outer, at(80.0), 1.0);
        assert!(!arena.get(near).unwrap().visible);
        assert!(
            arena.get(x).unwrap().visible && arena.get(y).unwrap().visible,
            "inner untouched"
        );
        arena.update_lods(outer, at(5.0), 1.0);
        assert!(!arena.get(x).unwrap().visible && arena.get(y).unwrap().visible);
    }

    /// A level whose object was deleted is skipped, not a panic.
    #[test]
    fn deleted_level_is_harmless() {
        let (mut arena, lod, [near, mid, far]) = three_levels();
        arena.remove_subtree(mid);
        arena.update_lod(lod, at(20.0));
        assert!(!arena.get(near).unwrap().visible && !arena.get(far).unwrap().visible);
        arena.update_lod(lod, at(60.0));
        assert!(arena.get(far).unwrap().visible);
    }
}
