//! Undo and redo.
//!
//! Every change the editor makes is an [`Edit`] that holds what was there
//! before and what is there after, so undoing it puts the before back. A
//! deleted entity comes back as a new entity; the history follows it, so the
//! edits made to it earlier still undo.

use std::collections::HashMap;
use threers::math::{Quaternion, Vector3};
use threers_ecs::prelude::*;
use threers_ecs::registry::{FieldValue, Prefab};

/// Where something is, how it is turned and how big it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Position.
    pub position: Vector3,
    /// Rotation.
    pub quaternion: Quaternion,
    /// Scale.
    pub scale: Vector3,
}

impl Pose {
    /// An entity's pose, if it is alive.
    pub fn of(w: &World, id: Entity) -> Option<Self> {
        let n = w.node(id)?;
        Some(Self {
            position: n.position,
            quaternion: n.quaternion,
            scale: n.scale,
        })
    }

    /// Puts it on an entity.
    pub fn apply(&self, w: &mut World, id: Entity) {
        if let Some(n) = w.node_mut(id) {
            n.position = self.position;
            n.quaternion = self.quaternion;
            n.scale = self.scale;
        }
    }
}

/// One change, with what undoes it.
pub enum Edit {
    /// Moved, turned or scaled.
    Pose {
        /// What.
        entity: Entity,
        /// Before.
        before: Pose,
        /// After.
        after: Pose,
    },
    /// One field of a registered component.
    Field {
        /// What.
        entity: Entity,
        /// The component's registered name.
        component: String,
        /// The field.
        field: String,
        /// Before.
        before: FieldValue,
        /// After.
        after: FieldValue,
    },
    /// Its name.
    Rename {
        /// What.
        entity: Entity,
        /// Before.
        before: String,
        /// After.
        after: String,
    },
    /// Made (a duplicate, say): undoing removes it, redoing makes it again.
    Spawn {
        /// What, and everything under it.
        entity: Entity,
        /// It and everything under it, breadth first, as the copy holds them:
        /// made again, each gets a new id, and the history follows them all.
        ids: Vec<Entity>,
        /// Its copy, to make it again.
        copy: Prefab,
        /// What it was under.
        parent: Entity,
    },
    /// Removed: undoing makes it again.
    Despawn {
        /// What, and everything under it.
        entity: Entity,
        /// It and everything under it, breadth first, as the copy holds them:
        /// made again, each gets a new id, and the history follows them all.
        ids: Vec<Entity>,
        /// Its copy, to make it again.
        copy: Prefab,
        /// What it was under.
        parent: Entity,
    },
    /// Several edits as one step.
    Group(Vec<Edit>),
}

impl Edit {
    /// Does it (`forward`) or undoes it. Returns the entities made again,
    /// as (old id, new id), for the history to follow.
    fn run(&self, w: &mut World, forward: bool, moved: &mut Vec<(Entity, Entity)>) {
        match self {
            Edit::Pose {
                entity,
                before,
                after,
            } => {
                (if forward { after } else { before }).apply(w, *entity);
            }
            Edit::Field {
                entity,
                component,
                field,
                before,
                after,
            } => {
                w.set_field(
                    *entity,
                    component,
                    field,
                    if forward { after } else { before },
                );
            }
            Edit::Rename {
                entity,
                before,
                after,
            } => {
                if let Some(n) = w.node_mut(*entity) {
                    n.name = if forward { after } else { before }.clone();
                }
            }
            Edit::Spawn {
                entity,
                ids,
                copy,
                parent,
            }
            | Edit::Despawn {
                entity,
                ids,
                copy,
                parent,
            } => {
                let make = forward == matches!(self, Edit::Spawn { .. });
                if make {
                    let parent = if w.is_alive(*parent) {
                        *parent
                    } else {
                        w.scene.root
                    };
                    let id = w.spawn_prefab_under(parent, copy);
                    moved.extend(ids.iter().copied().zip(breadth_first(w, id)));
                } else {
                    w.despawn(*entity);
                }
            }
            Edit::Group(edits) => {
                if forward {
                    for e in edits {
                        let mut here = Vec::new();
                        e.run(w, true, &mut here);
                        moved.extend(here);
                    }
                } else {
                    for e in edits.iter().rev() {
                        let mut here = Vec::new();
                        e.run(w, false, &mut here);
                        moved.extend(here);
                    }
                }
            }
        }
    }

    /// Points every reference to `from` at `to` instead.
    fn follow(&mut self, map: &HashMap<Entity, Entity>) {
        let f = |e: &mut Entity| {
            if let Some(&to) = map.get(e) {
                *e = to;
            }
        };
        match self {
            Edit::Pose { entity, .. }
            | Edit::Field { entity, .. }
            | Edit::Rename { entity, .. } => f(entity),
            Edit::Spawn {
                entity,
                ids,
                parent,
                ..
            }
            | Edit::Despawn {
                entity,
                ids,
                parent,
                ..
            } => {
                f(entity);
                f(parent);
                ids.iter_mut().for_each(f);
            }
            Edit::Group(edits) => edits.iter_mut().for_each(|e| e.follow(map)),
        }
    }

    /// A pose edit to the same entity as `self`, so a drag makes one step.
    fn merges_with(&self, next: &Edit) -> bool {
        matches!((self, next), (Edit::Pose { entity: a, .. }, Edit::Pose { entity: b, .. }) if a == b)
    }
}

/// The steps made, and those undone that can be made again.
#[derive(Default)]
pub struct History {
    done: Vec<Edit>,
    undone: Vec<Edit>,
    /// Pose edits pushed while this is set join the last step, if it is a
    /// pose edit of the same entity: one drag, one undo.
    pub merging: bool,
}

impl History {
    /// Nothing done.
    pub fn new() -> Self {
        Self::default()
    }

    /// Does `edit` and records it. Anything undone can no longer be redone.
    pub fn apply(&mut self, w: &mut World, edit: Edit) {
        let mut moved = Vec::new();
        edit.run(w, true, &mut moved);
        self.follow(&moved);
        self.record(edit);
    }

    /// Records `edit`, already done by hand (a drag, a delete).
    pub fn record(&mut self, edit: Edit) {
        self.undone.clear();
        if self.merging
            && let Some(last) = self.done.last_mut()
            && last.merges_with(&edit)
            && let (Edit::Pose { after, .. }, Edit::Pose { after: next, .. }) = (last, &edit)
        {
            *after = *next;
            return;
        }
        self.done.push(edit);
    }

    /// Undoes the last step. False if there was none.
    pub fn undo(&mut self, w: &mut World) -> bool {
        let Some(edit) = self.done.pop() else {
            return false;
        };
        let mut moved = Vec::new();
        edit.run(w, false, &mut moved);
        self.undone.push(edit);
        self.follow(&moved);
        true
    }

    /// Does the last undone step again. False if there was none.
    pub fn redo(&mut self, w: &mut World) -> bool {
        let Some(edit) = self.undone.pop() else {
            return false;
        };
        let mut moved = Vec::new();
        edit.run(w, true, &mut moved);
        self.done.push(edit);
        self.follow(&moved);
        true
    }

    /// Steps that can be undone.
    pub fn undo_steps(&self) -> usize {
        self.done.len()
    }

    /// Steps that can be redone.
    pub fn redo_steps(&self) -> usize {
        self.undone.len()
    }

    /// Forgets everything: after a load, say, which no step can undo.
    pub fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
    }

    fn follow(&mut self, moved: &[(Entity, Entity)]) {
        if moved.is_empty() {
            return;
        }
        let map: HashMap<Entity, Entity> = moved.iter().copied().collect();
        for e in self.done.iter_mut().chain(self.undone.iter_mut()) {
            e.follow(&map);
        }
    }
}

/// The edit that deletes `id` and everything under it, with what brings it
/// back. Despawns it.
pub fn despawn(w: &mut World, id: Entity) -> Option<Edit> {
    let copy = w.capture_prefab(id)?;
    let parent = w.node(id)?.parent.unwrap_or(w.scene.root);
    let ids = breadth_first(w, id);
    w.despawn(id);
    Some(Edit::Despawn {
        entity: id,
        ids,
        copy,
        parent,
    })
}

/// The edit that duplicates `id` and everything under it beside it, named
/// as copies. Makes the duplicate, and returns it with the edit.
pub fn duplicate(w: &mut World, id: Entity) -> Option<(Entity, Edit)> {
    let copy = w.capture_prefab(id)?;
    let parent = w.node(id)?.parent.unwrap_or(w.scene.root);
    let new = w.spawn_prefab_under(parent, &copy);
    // Different names, the copy's and those under it, so a save (which finds
    // entities by name) tells them apart.
    let mut taken: Vec<String> = Vec::new();
    w.scene
        .arena
        .traverse(w.scene.root, &mut |_, n| taken.push(n.name.clone()));
    let mut copies = Vec::new();
    w.scene.arena.traverse(new, &mut |id, _| copies.push(id));
    for at in copies {
        if let Some(n) = w.node_mut(at)
            && !n.name.is_empty()
        {
            n.name = copy_name(&n.name, &taken);
            taken.push(n.name.clone());
        }
    }
    let copy = w.capture_prefab(new)?;
    Some((
        new,
        Edit::Spawn {
            entity: new,
            ids: breadth_first(w, new),
            copy,
            parent,
        },
    ))
}

/// `id` and everything under it, breadth first, children in order: the order
/// [`World::capture_prefab`] keeps and [`World::spawn_prefab_under`] makes.
fn breadth_first(w: &World, id: Entity) -> Vec<Entity> {
    let mut order = vec![id];
    let mut next = 0;
    while next < order.len() {
        if let Some(n) = w.node(order[next]) {
            order.extend(n.children.iter().copied());
        }
        next += 1;
    }
    order
}

/// "crate" → "crate 2", "crate 2" → "crate 3", skipping names in use.
fn copy_name(name: &str, taken: &[String]) -> String {
    if name.is_empty() {
        return String::new();
    }
    let (stem, mut n) = match name.rsplit_once(' ') {
        Some((stem, num)) if num.parse::<u32>().is_ok() => (stem, num.parse::<u32>().unwrap_or(1)),
        _ => (name, 1),
    };
    loop {
        n += 1;
        let candidate = format!("{stem} {n}");
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
}
