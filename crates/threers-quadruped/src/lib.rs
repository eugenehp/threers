//! A 542-part walking quadruped robot, in the browser and on the desktop:
//! exploded level by level through its part tree, or walking under MuJoCo
//! physics.
//!
//! ```text
//! bash web/scripts/site-media.sh fetch     # the model, into web/quadruped/
//! bash crates/threers-quadruped/build.sh   # → web/pkg-quadruped/
//! python3 -m http.server -d web            # then open /quadruped.html
//!
//! QUADRUPED=web/quadruped cargo run --release -p threers-quadruped --example quadruped_robot
//! ```
//!
//! - [`robot`]: the model, its creased normals, the explode, the looks.
//! - [`sim`]: the rig, the MuJoCo model built from it, and the trot.
//! - `web`: the browser shell (wasm only); `examples/quadruped_robot.rs` is
//!   the desktop one. Both drive the same two modules.

pub mod robot;
pub mod sim;

#[cfg(target_arch = "wasm32")]
mod web;

/// Parse the robot natively, as the page does: the test below runs it on the
/// fetched model when there is one.
pub fn summary(
    glb: &[u8],
    meta: Option<&str>,
    hierarchy: Option<&str>,
) -> Result<Vec<String>, String> {
    let robot = robot::Robot::parse(glb, meta, hierarchy)?;
    let mut lines = robot.notes.clone();
    lines.extend(robot.summary());
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::robot::Robot;
    use super::sim::Sim;

    /// The page's model, if `site-media.sh fetch` has put it in `web/quadruped/`.
    fn page_robot() -> Option<Robot> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/quadruped");
        let glb = std::fs::read(dir.join("quadruped-display.glb")).ok()?;
        let meta = std::fs::read_to_string(dir.join("quadruped-display.json")).ok();
        let tree = std::fs::read_to_string(dir.join("quadruped-hierarchy.json")).ok();
        Some(Robot::parse(&glb, meta.as_deref(), tree.as_deref()).unwrap())
    }

    /// Height and uprightness (the body's up axis, CAD +Y, against world up).
    fn stance(sim: &Sim) -> (f32, f32) {
        let poses = sim.part_poses();
        // Any chassis part: the first part is the base plate.
        let (q, _) = poses[0];
        let up = threers::Vector3::new(0.0, 1.0, 0.0).apply_quaternion(q);
        (sim.torso().y, up.y)
    }

    #[test]
    fn stands_still_then_trots_forward() {
        let Some(robot) = page_robot() else {
            eprintln!("skipped: no web/quadruped/quadruped-display.glb (site-media.sh fetch)");
            return;
        };
        let mut sim = Sim::new(&robot).unwrap();
        for line in sim.describe() {
            eprintln!("{line}");
        }
        let start = sim.torso();
        let (h0, _) = stance(&sim);

        for _ in 0..120 {
            sim.advance(1.0 / 60.0);
        }
        let (h, up) = stance(&sim);
        let drift = sim.torso() - start;
        eprintln!("standing 2 s: height {h0:.4} -> {h:.4}, up {up:.4}, drift {drift:?}");
        assert!((h - h0).abs() < 0.02, "sagged or jumped: {h0} -> {h}");
        assert!(up > 0.98, "tipped over standing: up·y = {up}");

        sim.set_walking(true);
        for _ in 0..360 {
            sim.advance(1.0 / 60.0);
        }
        let (h, up) = stance(&sim);
        let moved = sim.torso() - start;
        eprintln!("trotting 6 s: moved {moved:?}, height {h:.4}, up {up:.4}");
        assert!(up > 0.9, "fell over trotting: up·y = {up}");
        assert!(moved.x > 0.1, "did not walk forward: {moved:?}");
    }

    /// The files the page loads, if `site-media.sh fetch` has put them there.
    /// Skips (and says so) without them: the model is not in the repository.
    #[test]
    fn page_files_parse_with_the_full_hierarchy() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/quadruped");
        let Ok(glb) = std::fs::read(dir.join("quadruped-display.glb")) else {
            eprintln!("skipped: no web/quadruped/quadruped-display.glb (site-media.sh fetch)");
            return;
        };
        let meta = std::fs::read_to_string(dir.join("quadruped-display.json")).ok();
        let tree = std::fs::read_to_string(dir.join("quadruped-hierarchy.json")).ok();
        let robot = super::robot::Robot::parse(&glb, meta.as_deref(), tree.as_deref()).unwrap();
        assert!(robot.notes.is_empty(), "{:?}", robot.notes);
        assert_eq!(robot.parts.len(), 542);
        assert_eq!(robot.levels(), 4);
        assert_eq!(robot.hierarchy.names[0].len(), 5);
        assert!(robot.parts.iter().all(|p| !p.material.is_empty()));
    }
}
