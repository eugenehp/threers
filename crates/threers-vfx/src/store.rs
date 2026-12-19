//! Where the CPU simulation keeps its particles: one array per field, a
//! fixed number of slots, and a free list.
//!
//! Struct-of-arrays because the passes that touch every particle — the
//! renderer reading positions, a bounds computation, an upload — each read a
//! few fields and would drag the rest through the cache for nothing. Fixed
//! capacity because an effect's worst case is known when it is authored, and
//! a simulation that never allocates has no frame where it stalls to grow.

use crate::particle::Particle;
use threers_math::Vector3;

/// The particles of a [`Simulation`](crate::Simulation), as columns.
///
/// A slot is alive when its `tag` is not 0. Dead slots are scattered among
/// the living, and the values in their other columns are stale; every reader
/// here skips them.
///
/// Two stores are equal when they hold the same particles in the same slots
/// and would hand out the same slots from here on; what a dead slot's
/// columns were left holding does not count.
#[derive(Clone)]
pub struct Particles {
    position: [Vec<f32>; 3],
    velocity: [Vec<f32>; 3],
    age: Vec<f32>,
    lifetime: Vec<f32>,
    color: [Vec<f32>; 4],
    base_color: [Vec<f32>; 4],
    size: Vec<f32>,
    base_size: Vec<f32>,
    index: Vec<u32>,
    tag: Vec<u32>,
    /// Slots given back by particles that died, reused last-in first-out so
    /// the living stay packed toward the front.
    free: Vec<u32>,
    /// Slots below this have been used at some time; those at and above
    /// never have, and are handed out in order once `free` is empty.
    fresh: u32,
    alive: u32,
}

impl PartialEq for Particles {
    fn eq(&self, other: &Self) -> bool {
        self.capacity() == other.capacity()
            && self.fresh == other.fresh
            && self.free == other.free
            && (0..self.fresh).all(|slot| self.get(slot) == other.get(slot))
    }
}

impl std::fmt::Debug for Particles {
    /// The counts and the living particles, not a hundred thousand zeros.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Particles")
            .field("capacity", &self.capacity())
            .field("alive", &self.alive)
            .field("particles", &self.iter().collect::<Vec<_>>())
            .finish()
    }
}

impl Particles {
    /// `capacity` empty slots.
    pub fn with_capacity(capacity: u32) -> Self {
        let n = capacity as usize;
        let column = || vec![0.0f32; n];
        Self {
            position: std::array::from_fn(|_| column()),
            velocity: std::array::from_fn(|_| column()),
            age: column(),
            lifetime: column(),
            color: std::array::from_fn(|_| column()),
            base_color: std::array::from_fn(|_| column()),
            size: column(),
            base_size: column(),
            index: vec![0; n],
            tag: vec![0; n],
            free: Vec::new(),
            fresh: 0,
            alive: 0,
        }
    }

    pub fn capacity(&self) -> u32 {
        self.tag.len() as u32
    }

    /// How many particles are alive.
    pub fn alive(&self) -> u32 {
        self.alive
    }

    pub fn is_full(&self) -> bool {
        self.alive == self.capacity()
    }

    /// One past the highest slot ever used: every living particle is below
    /// it, so a pass over the slots can stop here.
    pub fn high_water(&self) -> u32 {
        self.fresh
    }

    /// The particle in a slot, or `None` if the slot is empty or out of range.
    pub fn get(&self, slot: u32) -> Option<Particle> {
        let i = slot as usize;
        if *self.tag.get(i)? == 0 {
            return None;
        }
        Some(Particle {
            position: Vector3::new(
                self.position[0][i],
                self.position[1][i],
                self.position[2][i],
            ),
            velocity: Vector3::new(
                self.velocity[0][i],
                self.velocity[1][i],
                self.velocity[2][i],
            ),
            age: self.age[i],
            lifetime: self.lifetime[i],
            color: std::array::from_fn(|k| self.color[k][i]),
            base_color: std::array::from_fn(|k| self.base_color[k][i]),
            size: self.size[i],
            base_size: self.base_size[i],
            index: self.index[i],
            tag: self.tag[i],
        })
    }

    /// The living particles with their slots, in slot order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, Particle)> + '_ {
        (0..self.fresh).filter_map(|slot| self.get(slot).map(|p| (slot, p)))
    }

    /// Puts a living particle in a free slot and returns the slot, or `None`
    /// if there is none, or if the particle is dead.
    pub fn insert(&mut self, p: &Particle) -> Option<u32> {
        if !p.is_alive() {
            return None;
        }
        let slot = match self.free.pop() {
            Some(slot) => slot,
            None if self.fresh < self.capacity() => {
                self.fresh += 1;
                self.fresh - 1
            }
            None => return None,
        };
        self.alive += 1;
        self.write(slot as usize, p);
        Some(slot)
    }

    /// Overwrites the living particle in `slot` with another living one.
    /// Returns `false`, changing nothing, if the slot is empty or out of
    /// range or `p` is dead — use [`remove`](Self::remove) for a death.
    pub fn replace(&mut self, slot: u32, p: &Particle) -> bool {
        let i = slot as usize;
        if !p.is_alive() || self.tag.get(i).is_none_or(|&t| t == 0) {
            return false;
        }
        self.write(i, p);
        true
    }

    /// Empties a slot. Returns whether a particle was there.
    pub fn remove(&mut self, slot: u32) -> bool {
        match self.tag.get_mut(slot as usize) {
            Some(tag) if *tag != 0 => {
                *tag = 0;
                self.free.push(slot);
                self.alive -= 1;
                true
            }
            _ => false,
        }
    }

    /// Empties every slot.
    pub fn clear(&mut self) {
        self.tag.fill(0);
        self.free.clear();
        self.fresh = 0;
        self.alive = 0;
    }

    fn write(&mut self, i: usize, p: &Particle) {
        let (x, v) = (
            p.position.to_array(),
            [p.velocity.x, p.velocity.y, p.velocity.z],
        );
        for k in 0..3 {
            self.position[k][i] = x[k];
            self.velocity[k][i] = v[k];
        }
        for k in 0..4 {
            self.color[k][i] = p.color[k];
            self.base_color[k][i] = p.base_color[k];
        }
        self.age[i] = p.age;
        self.lifetime[i] = p.lifetime;
        self.size[i] = p.size;
        self.base_size[i] = p.base_size;
        self.index[i] = p.index;
        self.tag[i] = p.tag;
    }

    /// The x, y and z columns of position, each [`capacity`](Self::capacity)
    /// long. Check [`tags`](Self::tags) for which entries are alive.
    pub fn positions(&self) -> [&[f32]; 3] {
        [&self.position[0], &self.position[1], &self.position[2]]
    }

    /// The x, y and z columns of velocity.
    pub fn velocities(&self) -> [&[f32]; 3] {
        [&self.velocity[0], &self.velocity[1], &self.velocity[2]]
    }

    /// The r, g, b and a columns of the colour as drawn.
    pub fn colors(&self) -> [&[f32]; 4] {
        [
            &self.color[0],
            &self.color[1],
            &self.color[2],
            &self.color[3],
        ]
    }

    /// The diameter as drawn.
    pub fn sizes(&self) -> &[f32] {
        &self.size
    }

    pub fn ages(&self) -> &[f32] {
        &self.age
    }

    pub fn lifetimes(&self) -> &[f32] {
        &self.lifetime
    }

    /// Each particle's number among its spawner's.
    pub fn indices(&self) -> &[u32] {
        &self.index
    }

    /// 0 for an empty slot, else one more than the spawner's position.
    pub fn tags(&self) -> &[u32] {
        &self.tag
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    fn particle(index: u32) -> Particle {
        Particle {
            position: Vector3::new(index as f32, 1.0, 2.0),
            velocity: Vector3::new(3.0, index as f32, 5.0),
            age: 0.25,
            lifetime: 2.0,
            color: [0.1, 0.2, 0.3, 0.4],
            base_color: [0.5, 0.6, 0.7, 0.8],
            size: 1.5,
            base_size: 3.0,
            index,
            tag: 2,
        }
    }

    #[test]
    fn what_goes_in_comes_out() {
        let mut s = Particles::with_capacity(4);
        let slot = s.insert(&particle(9)).unwrap();
        assert_eq!(s.get(slot), Some(particle(9)));
        assert_eq!(s.positions()[0][slot as usize], 9.0);
        assert_eq!(s.velocities()[1][slot as usize], 9.0);
        assert_eq!(s.colors()[3][slot as usize], 0.4);
        assert_eq!(
            (
                s.sizes()[0],
                s.ages()[0],
                s.lifetimes()[0],
                s.indices()[0],
                s.tags()[0]
            ),
            (1.5, 0.25, 2.0, 9, 2)
        );
        assert_eq!(s.get(1), None);
        assert_eq!(s.get(400), None);
    }

    #[test]
    fn capacity_is_a_hard_limit_and_dead_particles_take_no_slot() {
        let mut s = Particles::with_capacity(3);
        assert_eq!(s.insert(&Particle::DEAD), None);
        for i in 0..3 {
            assert_eq!(s.insert(&particle(i)), Some(i));
        }
        assert!(s.is_full());
        assert_eq!(s.insert(&particle(3)), None);
        assert!(s.remove(1));
        assert!(!s.remove(1));
        assert!(!s.remove(77));
        // The freed slot is the one reused.
        assert_eq!(s.insert(&particle(4)), Some(1));
        assert!(!s.replace(0, &Particle::DEAD));
        assert!(s.replace(0, &particle(8)));
        assert_eq!(s.get(0).map(|p| p.index), Some(8));
    }

    #[test]
    fn the_free_list_agrees_with_a_model() {
        // Random inserts and removes against a plain Vec<Option<Particle>>.
        let mut rng = Rng::new(3);
        let mut s = Particles::with_capacity(50);
        let mut model: Vec<Option<Particle>> = vec![None; 50];
        for step in 0..20_000u32 {
            if rng.chance(0.55) {
                let p = particle(step);
                match s.insert(&p) {
                    Some(slot) => {
                        assert!(
                            model[slot as usize].is_none(),
                            "slot {slot} handed out twice"
                        );
                        model[slot as usize] = Some(p);
                    }
                    None => assert!(model.iter().all(Option::is_some)),
                }
            } else {
                let slot = rng.below(50) as u32;
                assert_eq!(s.remove(slot), model[slot as usize].take().is_some());
            }
            assert_eq!(s.alive() as usize, model.iter().flatten().count());
        }
        let alive: Vec<(u32, Particle)> = s.iter().collect();
        let expected: Vec<(u32, Particle)> = model
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.map(|p| (i as u32, p)))
            .collect();
        assert_eq!(alive, expected);
        s.clear();
        assert_eq!((s.alive(), s.iter().count(), s.high_water()), (0, 0, 0));
    }
}
