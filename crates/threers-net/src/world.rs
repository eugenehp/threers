//! The replicated world on the server, and frozen copies of it.

use crate::component::{Blob, Component, EntityState, Registry};
use crate::error::ReplError;
use std::collections::BTreeMap;
use std::sync::Arc;

/// An entity's name on the wire. The server hands them out counting up from
/// one and never reuses one, so an id means the same entity for the whole
/// session on every client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u32);

/// The server's replicated state: entities and their components.
///
/// This is the authoring side. The game writes components here each tick,
/// and [`snapshot`](Self::snapshot) freezes the result for sending. It is
/// not an ECS and does not try to be: it holds only what crosses the wire,
/// already encoded. A game with its own entity storage copies the replicated
/// parts in.
#[derive(Debug, Clone)]
pub struct World {
    registry: Arc<Registry>,
    entities: BTreeMap<EntityId, Arc<EntityState>>,
    next_id: u32,
}

impl World {
    pub fn new(registry: Arc<Registry>) -> Self {
        Self {
            registry,
            entities: BTreeMap::new(),
            next_id: 1,
        }
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// A new entity with no components.
    pub fn spawn(&mut self) -> EntityId {
        let id = EntityId(self.next_id);
        // Four billion entities in; wrapping would reuse ids, saturating
        // makes the last one collide with itself, which insert below absorbs.
        self.next_id = self.next_id.saturating_add(1);
        self.entities.entry(id).or_default();
        id
    }

    /// Removes an entity; `false` if there was none.
    pub fn despawn(&mut self, id: EntityId) -> bool {
        self.entities.remove(&id).is_some()
    }

    pub fn contains(&self, id: EntityId) -> bool {
        self.entities.contains_key(&id)
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Entity ids, ascending.
    pub fn ids(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.entities.keys().copied()
    }

    /// Sets a component, encoding it now. Setting a value that encodes to
    /// the bits already there changes nothing, and costs nothing on the wire.
    pub fn insert<C: Component>(&mut self, id: EntityId, value: &C) -> Result<(), ReplError> {
        let index = self.registry.index_of::<C>()?;
        let entity = self
            .entities
            .get_mut(&id)
            .ok_or(ReplError::UnknownEntity(id.0))?;
        let blob = Blob::encode(value);
        if entity.blob(index) != Some(&blob) {
            Arc::make_mut(entity).set(index, blob);
        }
        Ok(())
    }

    /// Takes a component off an entity; `Ok(false)` if it had none.
    pub fn remove<C: Component>(&mut self, id: EntityId) -> Result<bool, ReplError> {
        let index = self.registry.index_of::<C>()?;
        let entity = self
            .entities
            .get_mut(&id)
            .ok_or(ReplError::UnknownEntity(id.0))?;
        if entity.blob(index).is_none() {
            return Ok(false);
        }
        Ok(Arc::make_mut(entity).remove(index))
    }

    /// A component as the clients will see it: decoded from its wire form,
    /// so already quantised.
    pub fn get<C: Component>(&self, id: EntityId) -> Option<C> {
        self.entities.get(&id)?.get(&self.registry)
    }

    /// The world as it is now. Entities are shared with the world until one
    /// side changes them, so this costs a pointer per entity.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            registry: Arc::clone(&self.registry),
            entities: self.entities.clone(),
        }
    }
}

/// A set of entities and their state at one tick, immutable.
///
/// Two snapshots are equal when they hold the same entities with the same
/// components encoded to the same bits.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub(crate) registry: Arc<Registry>,
    pub(crate) entities: BTreeMap<EntityId, Arc<EntityState>>,
}

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        self.entities == other.entities
    }
}

impl Eq for Snapshot {}

impl Snapshot {
    /// A snapshot of nothing.
    pub fn empty(registry: Arc<Registry>) -> Self {
        Self {
            registry,
            entities: BTreeMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn contains(&self, id: EntityId) -> bool {
        self.entities.contains_key(&id)
    }

    /// Entity ids, ascending.
    pub fn ids(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.entities.keys().copied()
    }

    pub fn entity(&self, id: EntityId) -> Option<&EntityState> {
        self.entities.get(&id).map(Arc::as_ref)
    }

    /// A component of an entity, decoded.
    pub fn get<C: Component>(&self, id: EntityId) -> Option<C> {
        self.entities.get(&id)?.get(&self.registry)
    }

    /// Only the entities `keep` says yes to.
    pub fn filtered(&self, mut keep: impl FnMut(EntityId, &EntityState) -> bool) -> Self {
        Self {
            registry: Arc::clone(&self.registry),
            entities: self
                .entities
                .iter()
                .filter(|(id, state)| keep(**id, state))
                .map(|(id, state)| (*id, Arc::clone(state)))
                .collect(),
        }
    }
}
