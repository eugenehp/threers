//! What makes a [`FluidSim3d`](super::FluidSim3d) a fire.

use super::volume_config::{FluidConfig3d, Vol};
use crate::fire::{Feed, FireOptions};

/// How the gas of a [`FluidSim3d::fire`](super::FluidSim3d::fire) burns, and
/// what its smoke looks like.
///
/// The burning is [`crate::fire`]'s, by the same [`FireOptions`], each voxel
/// for itself on the GPU. Three of the options are the volume's own instead:
/// [`swirl`](FireOptions::swirl) is
/// [`FluidConfig3d::curl`](super::FluidConfig3d::curl), up is
/// [`buoyancy_axis`](super::FluidConfig3d::buoyancy_axis), and the floor
/// is the face of the box the other way from it.
///
/// The box is open, as [`crate::fire`]'s is: gas leaves through its sides
/// and its top and is gone, air comes in with the
/// [`wind`](FireOptions::wind), and the bottom is a
/// [`floor`](FireOptions::floor) unless that is turned off. [`shut`](Self::shut)
/// closes all six sides instead, for a fire in a room.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Combustion {
    pub fire: FireOptions,
    /// The colour of smoke thick enough to hide what is behind it: its own,
    /// in the light there is.
    pub smoke: [f32; 3],
    /// Whether the box is closed on every side: nothing leaves, and the
    /// smoke fills it. The wind is then not read.
    pub shut: bool,
}

impl Default for Combustion {
    fn default() -> Self {
        Combustion {
            fire: FireOptions::default(),
            smoke: [0.02, 0.02, 0.022],
            shut: false,
        }
    }
}

impl From<FireOptions> for Combustion {
    fn from(fire: FireOptions) -> Self {
        Combustion {
            fire,
            ..Combustion::default()
        }
    }
}

impl Combustion {
    /// The hottest the gas gets over the air around it, which is what its
    /// heat is kept as a share of.
    pub(crate) fn top(&self) -> f32 {
        (self.fire.hottest - self.fire.ambient).max(1.0)
    }

    /// The faces the box leaves open, a bit each (−x, +x, −y, +y, −z, +z):
    /// all of them, but the one under the fire if there is a floor; none in
    /// a box that is shut.
    pub(crate) fn vents(&self, config: &FluidConfig3d) -> u32 {
        if self.shut {
            return 0;
        }
        let a = config.buoyancy_axis;
        let down = (0..3)
            .max_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs()))
            .expect("three axes");
        // The face the other way from up.
        let under = 2 * down as u32 + u32::from(a[down] < 0.0);
        let floor = self.fire.floor && a[down] != 0.0;
        0b11_1111 & !(u32::from(floor) << under)
    }

    /// The air's own movement in voxels of a solver `grid` a side a second,
    /// for a box with `vents` open; none in one that is shut.
    pub(crate) fn wind(&self, config: &FluidConfig3d, grid: u32, vents: u32) -> [f32; 3] {
        if vents == 0 {
            return [0.0; 3];
        }
        let w = self.fire.wind.to_array();
        let per = voxels_a_side(config, grid);
        std::array::from_fn(|i| w[i] * per[i])
    }

    /// What `fs_feed3` reads: fuel, heat and soot for a ball at `at`, for
    /// `time` seconds.
    pub(crate) fn feeding(&self, at: [f32; 3], radius: f32, feed: &Feed, time: f32) -> Vol {
        let hot = ((feed.temperature - self.fire.ambient) / self.top()).max(0.0);
        Vol {
            point: [at[0], at[1], at[2], radius],
            color: [feed.fuel * time, hot, feed.soot * time, 0.0],
            ..Default::default()
        }
    }

    /// What `fs_burn3` reads for a step of `dt`, the `burnt`-th: `half`
    /// says the gas is kept in half floats, which hold ten bits after the
    /// first, so what is smaller than that is rounded by chance.
    pub(crate) fn burning(&self, dt: f32, burnt: u32, half: bool) -> Vol {
        let (o, top) = (self.fire, self.top());
        Vol {
            color: [
                1.0 - (-o.burn * dt).exp(),
                (o.ignition - o.ambient) / top,
                o.heat / top,
                o.soot,
            ],
            // With the heat a share of `top`, the fourth-power law's
            // constant is a third power less of it.
            point: [
                3.0 * o.cooling * dt / top,
                (-o.fade * dt).exp(),
                o.expansion / dt,
                0.0,
            ],
            params: [
                (burnt % 65_521) as f32,
                if half { 1.0 / 1024.0 } else { 0.0 },
                0.0,
                0.0,
            ],
            ..Default::default()
        }
    }

    /// What `fs_fire_force3` reads: how the hot gas rises and the sooty gas
    /// sinks, in voxels of a solver `grid` a side.
    pub(crate) fn lifting(&self, config: &FluidConfig3d, grid: u32, dt: f32) -> Vol {
        let o = self.fire;
        let (up, per) = voxels_a_metre(config, grid);
        Vol {
            texel: [0.0, 0.0, 0.0, dt],
            params: [0.0, 9.81 * o.lift * per, o.weight * per, 0.0],
            color: [up[0], up[1], up[2], 0.0],
            point: [self.top(), o.ambient, 0.0, 0.0],
            ..Default::default()
        }
    }

    /// What the march reads of a fire, as `point` and `color`: the hottest
    /// over the air, the air, and the smoke's colour, with `point.w` saying
    /// that it is one.
    pub(crate) fn lit(&self) -> ([f32; 4], [f32; 4]) {
        (
            [self.top(), self.fire.ambient, 0.0, 1.0],
            [self.smoke[0], self.smoke[1], self.smoke[2], 0.0],
        )
    }
}

/// What `fs_feed_velocity3` reads: a ball at `at` given the speed `v`,
/// metres a second made voxels a second, each along its own side.
pub(crate) fn pushing(
    config: &FluidConfig3d,
    grid: u32,
    at: [f32; 3],
    radius: f32,
    v: [f32; 3],
) -> Vol {
    let per = voxels_a_side(config, grid);
    Vol {
        point: [at[0], at[1], at[2], radius],
        color: [v[0] * per[0], v[1] * per[1], v[2] * per[2], 0.0],
        ..Default::default()
    }
}

/// How many voxels of a solver `grid` a side a metre is, along each side of
/// the box.
fn voxels_a_side(config: &FluidConfig3d, grid: u32) -> [f32; 3] {
    let c = config;
    std::array::from_fn(|i| grid as f32 / (c.bounds_max[i] - c.bounds_min[i]).abs().max(1e-6))
}

/// The way that is up, and how many voxels a metre is along it.
pub(crate) fn voxels_a_metre(config: &FluidConfig3d, grid: u32) -> ([f32; 3], f32) {
    let c = config;
    let a = c.buoyancy_axis;
    let len = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if len <= 1e-6 {
        return ([0.0; 3], 0.0);
    }
    let up = [a[0] / len, a[1] / len, a[2] / len];
    let tall: f32 = (0..3)
        .map(|i| up[i].abs() * (c.bounds_max[i] - c.bounds_min[i]).abs())
        .sum();
    (up, grid as f32 / tall.max(1e-6))
}
