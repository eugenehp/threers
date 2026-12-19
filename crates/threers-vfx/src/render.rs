//! Turning particles into triangles on the CPU: billboards, stretched quads
//! and ribbons.
//!
//! For billboards and stretched quads the GPU can do this itself (see
//! [`gpu::compile_render`](crate::gpu::compile_render), which expands the
//! same corners in a vertex shader); ribbons need the particles in birth
//! order, which only the CPU has.

use crate::effect::{Render, RenderMode};
use crate::kernel::unit;
use crate::particle::Particle;
use threers_math::Vector3;

/// What the builders need to know about the camera. `right` and `up` are the
/// camera's axes in the particles' space, of unit length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub position: Vector3,
    pub right: Vector3,
    pub up: Vector3,
}

impl Camera {
    /// The direction the camera looks along.
    pub fn forward(&self) -> Vector3 {
        self.up.cross(self.right)
    }
}

/// Indexed triangles, wound anticlockwise as the camera sees them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    /// (0, 0) to (1, 1) across a quad; along a ribbon, the second coordinate
    /// runs from 0 at its oldest particle to 1 at its youngest.
    pub uvs: Vec<[f32; 2]>,
    /// RGBA, the particle's colour at every one of its vertices.
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl Mesh {
    fn vertex(&mut self, position: Vector3, uv: [f32; 2], color: [f32; 4]) {
        self.positions.push(position.to_array());
        self.uvs.push(uv);
        self.colors.push(color);
    }

    /// Two triangles over the last four vertices pushed, given in order
    /// around the quad.
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.indices.extend([a, b, c, a, c, d]);
    }
}

/// Builds the geometry of the living particles among `particles` as `render`
/// describes. Dead particles are skipped.
pub fn build(
    render: &Render,
    particles: impl IntoIterator<Item = Particle>,
    camera: &Camera,
) -> Mesh {
    let mut alive: Vec<Particle> = particles.into_iter().filter(Particle::is_alive).collect();
    if render.mode == RenderMode::Ribbon {
        return ribbons(alive, camera);
    }
    if render.sorted {
        // Far first. Ties go by identity so the order is the same every run.
        let forward = camera.forward();
        let depth = |p: &Particle| (p.position - camera.position).dot(forward);
        alive.sort_by(|a, b| {
            depth(b)
                .total_cmp(&depth(a))
                .then((a.tag, a.index).cmp(&(b.tag, b.index)))
        });
    }
    let mut mesh = Mesh::default();
    for p in &alive {
        // The quad's two edge vectors: across it and along it.
        let (across, along) = match render.mode {
            RenderMode::Stretched { velocity_scale } => {
                let speed = p.velocity.length();
                let axis = if speed > 1e-6 {
                    p.velocity * (1.0 / speed)
                } else {
                    camera.up
                };
                let side = axis.cross(camera.position - p.position);
                let len = side.length();
                let side = if len > 1e-6 {
                    side * (1.0 / len)
                } else {
                    camera.right
                };
                (side * p.size, axis * (p.size + speed * velocity_scale))
            }
            _ => (camera.right * p.size, camera.up * p.size),
        };
        let base = mesh.positions.len() as u32;
        for uv in [[0.0f32, 0.0f32], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] {
            mesh.vertex(
                p.position + across * (uv[0] - 0.5) + along * (uv[1] - 0.5),
                uv,
                p.color,
            );
        }
        mesh.quad(base, base + 1, base + 2, base + 3);
    }
    mesh
}

/// One strip per run of consecutively numbered particles from one spawner.
fn ribbons(mut alive: Vec<Particle>, camera: &Camera) -> Mesh {
    alive.sort_by_key(|p| (p.tag, p.index));
    let mut mesh = Mesh::default();
    let mut start = 0;
    while start < alive.len() {
        let mut end = start + 1;
        while end < alive.len()
            && alive[end].tag == alive[start].tag
            && alive[end].index == alive[end - 1].index.wrapping_add(1)
        {
            end += 1;
        }
        strip(&mut mesh, &alive[start..end], camera);
        start = end;
    }
    mesh
}

/// A strip through `run`, turned about its own direction to face the camera.
/// A run of one particle has no direction and draws nothing.
fn strip(mesh: &mut Mesh, run: &[Particle], camera: &Camera) {
    if run.len() < 2 {
        return;
    }
    let base = mesh.positions.len() as u32;
    let last = run.len() - 1;
    for (i, p) in run.iter().enumerate() {
        // The direction of the ribbon here: from the neighbour behind to the
        // neighbour ahead, one-sided at the ends.
        let tangent = run[(i + 1).min(last)].position - run[i.saturating_sub(1)].position;
        let side = unit(unit(tangent).cross(camera.position - p.position));
        let side = if side.dot(side) == 0.0 {
            camera.right
        } else {
            side
        };
        let v = i as f32 / last as f32;
        mesh.vertex(p.position - side * (p.size * 0.5), [0.0, v], p.color);
        mesh.vertex(p.position + side * (p.size * 0.5), [1.0, v], p.color);
    }
    for i in 0..last as u32 {
        let (l0, r0, l1, r1) = (
            base + 2 * i,
            base + 2 * i + 1,
            base + 2 * i + 2,
            base + 2 * i + 3,
        );
        mesh.quad(l0, r0, r1, l1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::Blend;
    use threers_math::Rng;

    fn camera() -> Camera {
        // Looking down -z from (0, 0, 10), as three.js cameras do.
        Camera {
            position: Vector3::new(0.0, 0.0, 10.0),
            right: Vector3::RIGHT,
            up: Vector3::UP,
        }
    }

    fn particle(position: Vector3, velocity: Vector3, size: f32, tag: u32, index: u32) -> Particle {
        Particle {
            position,
            velocity,
            size,
            color: [0.1, 0.2, 0.3, 0.4],
            lifetime: 1.0,
            tag,
            index,
            ..Particle::DEAD
        }
    }

    fn at(mesh: &Mesh, i: u32) -> Vector3 {
        let p = mesh.positions[i as usize];
        Vector3::new(p[0], p[1], p[2])
    }

    /// Sum of the triangles' areas, and whether each faces the eye.
    fn area_and_facing(mesh: &Mesh, eye: Vector3) -> (f32, bool) {
        let (mut area, mut facing) = (0.0, true);
        for t in mesh.indices.chunks(3) {
            let (a, b, c) = (at(mesh, t[0]), at(mesh, t[1]), at(mesh, t[2]));
            let n = (b - a).cross(c - a);
            area += n.length() * 0.5;
            facing &= n.dot(eye - a) > 0.0;
        }
        (area, facing)
    }

    fn mode(mode: RenderMode) -> Render {
        Render {
            mode,
            blend: Blend::Additive,
            sorted: false,
        }
    }

    #[test]
    fn a_billboard_is_a_square_of_its_size_facing_the_camera() {
        let cam = camera();
        let p = particle(Vector3::new(1.0, 2.0, 3.0), Vector3::ZERO, 0.5, 1, 0);
        let dead = Particle { tag: 0, ..p };
        let mesh = build(&mode(RenderMode::Billboard), [dead, p], &cam);
        assert_eq!((mesh.positions.len(), mesh.indices.len()), (4, 6));
        for i in 0..4 {
            let offset = at(&mesh, i) - p.position;
            // In the camera's plane, half a diagonal from the centre.
            assert!(offset.dot(cam.forward()).abs() < 1e-6);
            assert!((offset.length() - 0.5 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
            assert_eq!(mesh.colors[i as usize], p.color);
        }
        let (area, facing) = area_and_facing(&mesh, cam.position);
        assert!((area - 0.25).abs() < 1e-6 && facing);
        assert_eq!(
            mesh.uvs,
            vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
        );
    }

    #[test]
    fn a_stretched_quad_lies_along_the_velocity() {
        let cam = camera();
        let mut rng = Rng::new(14);
        for _ in 0..200 {
            let velocity = rng.on_sphere() * rng.range(0.5, 6.0);
            let p = particle(rng.in_sphere() * 3.0, velocity, 0.4, 1, 0);
            let mesh = build(
                &mode(RenderMode::Stretched {
                    velocity_scale: 0.25,
                }),
                [p],
                &cam,
            );
            let (long, wide) = (at(&mesh, 3) - at(&mesh, 0), at(&mesh, 1) - at(&mesh, 0));
            // Length: size plus a quarter of a second of travel. Width: size.
            assert!((long.length() - (0.4 + velocity.length() * 0.25)).abs() < 1e-4);
            assert!((wide.length() - 0.4).abs() < 1e-4);
            assert!(
                long.cross(velocity).length() < 1e-4 * long.length() * velocity.length() + 1e-5
            );
            // As face-on as a quad hinged on the velocity can be: its width
            // is square to the line of sight.
            assert!(wide.dot(cam.position - p.position).abs() < 1e-3);
            let (area, facing) = area_and_facing(&mesh, cam.position);
            assert!((area - long.length() * 0.4).abs() < 1e-3);
            // Edge-on (velocity straight at the eye) has no facing to speak of.
            let to_eye = unit(cam.position - p.position);
            if unit(velocity).cross(to_eye).length() > 0.05 {
                assert!(facing);
            }
        }
        // At rest it is a billboard.
        let p = particle(Vector3::ZERO, Vector3::ZERO, 0.4, 1, 0);
        let still = build(
            &mode(RenderMode::Stretched {
                velocity_scale: 0.25,
            }),
            [p],
            &cam,
        );
        assert_eq!(still, build(&mode(RenderMode::Billboard), [p], &cam));
    }

    #[test]
    fn sorting_draws_the_far_side_first() {
        let cam = camera();
        let mut rng = Rng::new(15);
        let particles: Vec<Particle> = (0..100)
            .map(|i| particle(rng.in_sphere() * 5.0, Vector3::ZERO, 0.1, 1, i))
            .collect();
        let render = Render {
            mode: RenderMode::Billboard,
            blend: Blend::Alpha,
            sorted: true,
        };
        let mesh = build(&render, particles.iter().copied(), &cam);
        let depths: Vec<f32> = mesh
            .positions
            .chunks(4)
            .map(|q| cam.position.z - (q[0][2] + q[2][2]) * 0.5)
            .collect();
        assert_eq!(depths.len(), 100);
        assert!(depths.windows(2).all(|w| w[0] >= w[1]), "not far-to-near");
    }

    #[test]
    fn a_ribbon_follows_birth_order_and_breaks_at_gaps() {
        let cam = camera();
        // Spawner 1: particles 0..5 along x, with 3 missing. Spawner 2: two
        // particles. Given shuffled.
        let on_x = |tag, index: u32| {
            particle(
                Vector3::new(index as f32, 0.0, 0.0),
                Vector3::ZERO,
                0.5,
                tag,
                index,
            )
        };
        let particles = [
            on_x(1, 4),
            on_x(2, 1),
            on_x(1, 0),
            on_x(1, 2),
            on_x(2, 0),
            on_x(1, 1),
            on_x(1, 5),
        ];
        let mesh = build(&mode(RenderMode::Ribbon), particles, &cam);
        // Runs: [0, 1, 2] and [4, 5] of spawner 1, [0, 1] of spawner 2:
        // 7 points, 2 + 1 + 1 quads.
        assert_eq!((mesh.positions.len(), mesh.indices.len()), (14, 24));
        // The first run's centre line is x = 0, 1, 2 in order.
        for i in 0..3u32 {
            let (l, r) = (at(&mesh, 2 * i), at(&mesh, 2 * i + 1));
            assert!(((l + r) * 0.5 - Vector3::new(i as f32, 0.0, 0.0)).length() < 1e-6);
            assert!(((r - l).length() - 0.5).abs() < 1e-6);
            // Across the ribbon is square to its direction and to the view.
            assert!((r - l).dot(Vector3::RIGHT).abs() < 1e-6);
            assert!(
                (r - l)
                    .dot(cam.position - Vector3::new(i as f32, 0.0, 0.0))
                    .abs()
                    < 1e-5
            );
            assert_eq!(mesh.uvs[2 * i as usize], [0.0, i as f32 / 2.0]);
        }
        // No triangle spans the gap between particles 2 and 4.
        for t in mesh.indices.chunks(3) {
            let xs: Vec<f32> = t.iter().map(|&i| mesh.positions[i as usize][0]).collect();
            let spread = xs.iter().cloned().fold(f32::MIN, f32::max)
                - xs.iter().cloned().fold(f32::MAX, f32::min);
            assert!(spread <= 1.0 + 1e-6);
        }
        let (area, facing) = area_and_facing(&mesh, cam.position);
        assert!((area - 4.0 * 0.5).abs() < 1e-5 && facing);
        // One particle alone draws nothing.
        assert_eq!(
            build(&mode(RenderMode::Ribbon), [on_x(1, 0)], &cam),
            Mesh::default()
        );
    }
}
