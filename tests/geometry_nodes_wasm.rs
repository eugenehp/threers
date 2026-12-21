//! Geometry node trees in wasm.
//!
//! Each test runs twice from one body: natively as an ordinary `#[test]`,
//! and in wasm as a `#[wasm_bindgen_test]` (under Node). Groups, a Repeat
//! zone, sampling and raycasts all run there, and the shim's binding
//! (`WebGeometry.geometryNodes`) gives the same buffers as the Rust API.
//!
//! ```sh
//! CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
//!   cargo test --target wasm32-unknown-unknown --test geometry_nodes_wasm
//! ```

#[cfg(target_arch = "wasm32")]
use wasm_bindgen_test::wasm_bindgen_test;

/// Run natively and in wasm, from one body.
macro_rules! both {
    ($(#[doc = $doc:expr])* fn $name:ident() $body:block) => {
        $(#[doc = $doc])*
        #[cfg_attr(not(target_arch = "wasm32"), test)]
        #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
        fn $name() $body
    };
}

use threers::geometry_nodes::NodeTree;

/// A sphere grown twice by a group in a Repeat zone, then rocks dropped
/// onto it by raycasts from above and instanced there.
const TREE: &str = r#"{
  "groups": {
    "Grow": {
      "inputs": {"Amount": 0.25},
      "nodes": [
        {"id": "n", "type": "Normal"},
        {"id": "off", "type": "VectorMath", "inputs": {"Operation": "Scale", "A": {"node": "n"}, "Scale": {"group": "Amount"}}},
        {"id": "pos", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"}, "Offset": {"node": "off"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "pos"}]
    }
  },
  "nodes": [
    {"id": "ball", "type": "IcoSphere", "inputs": {"Radius": 1, "Subdivisions": 3}},
    {"id": "grown", "type": "Repeat", "inputs": {"Body": "Grow", "Iterations": 2, "Geometry": {"node": "ball"}}},
    {"id": "sky", "type": "MeshGrid", "inputs": {"Size X": 1, "Size Y": 1, "Vertices X": 3, "Vertices Y": 3}},
    {"id": "up", "type": "Transform", "inputs": {"Geometry": {"node": "sky"}, "Translation": [0, 5, 0]}},
    {"id": "drops", "type": "MeshToPoints", "inputs": {"Mesh": {"node": "up"}}},
    {"id": "ray", "type": "Raycast", "inputs": {"Target Geometry": {"node": "grown"}}},
    {"id": "land", "type": "SetPosition", "inputs": {"Geometry": {"node": "drops"}, "Position": {"node": "ray", "socket": "Hit Position"}}},
    {"id": "rock", "type": "MeshCube", "inputs": {"Size": [0.1, 0.1, 0.1]}},
    {"id": "rocks", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "land"}, "Instance": {"node": "rock"}}},
    {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "grown"}, {"node": "rocks"}]}},
    {"id": "out", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "all"}}}
  ],
  "output": {"node": "out"}
}"#;

both! {
    /// The tree evaluates the same way here: a sphere of radius 1.5 and nine
    /// rocks resting on its top.
    fn groups_repeat_and_raycasts_evaluate() {
        let tree = NodeTree::from_json(TREE).unwrap();
        let g = tree.evaluate().unwrap();
        let m = g.mesh.as_ref().unwrap();
        // 642 sphere points, then 9 cubes of 8.
        assert_eq!(m.positions.len(), 642 + 9 * 8);
        let top = m.positions[..642].iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((top - 1.5).abs() < 1e-3, "top of the grown sphere {top}");
        // Each rock sits on the sphere: its centre is within the sphere's
        // radius plus half its size of the origin, above the equator.
        for k in 0..9 {
            let c = m.positions[642 + k * 8..642 + k * 8 + 8].iter().fold(threers::math::Vector3::ZERO, |a, p| a + *p) * 0.125;
            assert!(c.y > 1.0 && (c.length() - 1.5).abs() < 0.02, "rock {k} at {c:?}");
        }
        // And the tree survives JSON.
        assert_eq!(NodeTree::from_json(&tree.to_json()).unwrap(), tree);
    }
}

both! {
    /// An invalid tree is an error naming the node, not a panic — a panic
    /// would abort the wasm instance.
    fn bad_trees_are_errors() {
        let unknown = r#"{"nodes": [{"id": "x", "type": "NoSuchNode"}], "output": {"node": "x"}}"#;
        let e = NodeTree::from_json(unknown).unwrap().evaluate().unwrap_err();
        assert!(e.contains("x") && e.contains("NoSuchNode"), "{e}");
        let cycle = r#"{"nodes": [{"id": "a", "type": "Transform", "inputs": {"Geometry": {"node": "a"}}}], "output": {"node": "a"}}"#;
        assert!(NodeTree::from_json(cycle).unwrap().evaluate().is_err());
        let recursive = r#"{"groups": {"G": {"nodes": [{"id": "me", "type": "Group", "inputs": {"Group": "G"}}], "output": {"node": "me"}}},
                            "nodes": [{"id": "x", "type": "Group", "inputs": {"Group": "G"}}], "output": {"node": "x"}}"#;
        assert!(NodeTree::from_json(recursive).unwrap().evaluate().is_err());
        let endless = r#"{"groups": {"G": {"nodes": [{"id": "c", "type": "MeshCube"}], "output": {"node": "c"}}},
                          "nodes": [{"id": "x", "type": "Repeat", "inputs": {"Body": "G", "Iterations": 1e9}}], "output": {"node": "x"}}"#;
        assert!(NodeTree::from_json(endless).unwrap().evaluate().is_err());
        assert!(NodeTree::from_json("{not json").is_err());
    }
}

/// The shim's binding gives what the Rust API does.
#[cfg(all(target_arch = "wasm32", feature = "render"))]
#[wasm_bindgen_test]
fn the_binding_matches_the_rust_api() {
    use threers::wasm::WebGeometry;
    let web = WebGeometry::geometry_nodes(TREE)
        .unwrap()
        .to_buffer_geometry();
    let rust = NodeTree::from_json(TREE)
        .unwrap()
        .evaluate()
        .unwrap()
        .to_buffer_geometry();
    let position = rust.get_attribute("position").unwrap().array.clone();
    assert_eq!(web.get_attribute_array("position").unwrap(), position);
    assert!(WebGeometry::geometry_nodes(r#"{"nodes": [], "output": {"node": "nope"}}"#).is_err());
}

/// A ball rising one unit a second in a Simulation zone; a Voronoi-coloured
/// cube on each point of a line by a For Each zone.
const ZONES: &str = r#"{
  "groups": {
    "Rise": {
      "nodes": [
        {"id": "up", "type": "CombineXYZ", "inputs": {"Y": {"group": "Delta Time"}}},
        {"id": "moved", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"}, "Offset": {"node": "up"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "moved"}]
    },
    "Box": {
      "nodes": [
        {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.5, 0.5, 0.5]}},
        {"id": "inst", "type": "InstanceOnPoints", "inputs": {"Points": {"group": "Element"}, "Instance": {"node": "cube"}}},
        {"id": "real", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "inst"}}},
        {"id": "v", "type": "VoronoiTexture", "inputs": {"Scale": 3}},
        {"id": "ramp", "type": "ColorRamp", "inputs": {"Fac": {"node": "v", "socket": "Distance"}, "Stops": [[0, 1, 0.5, 0, 1], [1, 0, 0.2, 0.6, 1]]}},
        {"id": "col", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "real"}, "Name": "color", "Value": {"node": "ramp"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "col"}]
    }
  },
  "nodes": [
    {"id": "ball", "type": "IcoSphere", "inputs": {"Radius": 0.5, "Subdivisions": 1}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Rise", "Geometry": {"node": "ball"}}},
    {"id": "line", "type": "MeshLine", "inputs": {"Count": 3, "Offset": [2, 0, 0]}},
    {"id": "each", "type": "ForEachElement", "inputs": {"Body": "Box", "Geometry": {"node": "line"}}},
    {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "sim"}, {"node": "each"}]}}
  ],
  "output": {"node": "all"}
}"#;

both! {
    /// Zones run here too: the simulation steps, the For Each makes three
    /// coloured cubes.
    fn simulation_and_for_each_zones() {
        let tree = NodeTree::from_json(ZONES).unwrap();
        let mut sim = tree.simulator();
        let mut g = sim.step(0.5).unwrap();
        for _ in 0..3 {
            g = sim.step(0.5).unwrap();
        }
        let m = g.mesh.as_ref().unwrap();
        // 42 ball points, then 3 cubes.
        assert_eq!(m.positions.len(), 42 + 3 * 8);
        let top = m.positions[..42].iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((top - 2.5).abs() < 1e-4, "{top}");
        let colour = g.to_buffer_geometry();
        assert!(colour.get_attribute("color").is_some());
    }
}

/// The simulator's binding steps as the Rust one does.
#[cfg(all(target_arch = "wasm32", feature = "render"))]
#[wasm_bindgen_test]
fn the_simulator_binding_steps() {
    use threers::wasm::WebGeometryNodesSimulator;
    let mut web = WebGeometryNodesSimulator::new(ZONES).unwrap();
    let mut rust = NodeTree::from_json(ZONES).unwrap().simulator();
    for _ in 0..2 {
        let a = web
            .step(0.25)
            .unwrap()
            .to_buffer_geometry()
            .get_attribute_array("position")
            .unwrap();
        let b = rust
            .step(0.25)
            .unwrap()
            .to_buffer_geometry()
            .get_attribute("position")
            .unwrap()
            .array
            .clone();
        assert_eq!(a, b);
    }
    assert_eq!(web.frame(), 2);
}

const FONT: &str = include_str!("../src/curves/shapes/testdata/helvetiker_subset.typeface.json");

both! {
    /// Volumes, Bézier curves and text run in wasm: a ball of points
    /// meshed through a volume, a tube along an auto-handled Bézier, and
    /// "Ago" filled with its counters as holes.
    fn volumes_curves_and_text() {
        let src = format!(r#"{{
  "fonts": {{"Helvetiker": {FONT}}},
  "nodes": [
    {{"id": "pts", "type": "Points", "inputs": {{"Count": 1, "Radius": 0.5}}}},
    {{"id": "vol", "type": "PointsToVolume", "inputs": {{"Points": {{"node": "pts"}}, "Voxel Size": 0.05, "Radius": 0.5}}}},
    {{"id": "ball", "type": "VolumeToMesh", "inputs": {{"Volume": {{"node": "vol"}}, "Threshold": 0.5}}}},
    {{"id": "line", "type": "CurveLine", "inputs": {{"Start": [2, 0, 0], "End": [5, 0, 0]}}}},
    {{"id": "fine", "type": "ResampleCurve", "inputs": {{"Curve": {{"node": "line"}}, "Count": 4}}}},
    {{"id": "bez", "type": "SetSplineType", "inputs": {{"Curve": {{"node": "fine"}}, "Spline Type": "Bezier"}}}},
    {{"id": "ring", "type": "CurveCircle", "inputs": {{"Resolution": 8, "Radius": 0.1}}}},
    {{"id": "tube", "type": "CurveToMesh", "inputs": {{"Curve": {{"node": "bez"}}, "Profile Curve": {{"node": "ring"}}}}}},
    {{"id": "text", "type": "StringToCurves", "inputs": {{"String": "Ago", "Size": 1}}}},
    {{"id": "fill", "type": "FillCurve", "inputs": {{"Curve": {{"node": "text"}}}}}},
    {{"id": "all", "type": "JoinGeometry", "inputs": {{"Geometry": [{{"node": "ball"}}, {{"node": "tube"}}, {{"node": "fill"}}]}}}}
  ],
  "output": {{"node": "all"}}
}}"#);
        let g = NodeTree::from_json(&src).unwrap().evaluate().unwrap();
        let bg = g.to_buffer_geometry();
        let n = bg.get_attribute("position").unwrap().array.len() / 9;
        assert!(n > 1000, "{n} triangles");
        // The tube reaches the line's end.
        let m = g.mesh.as_ref().unwrap();
        assert!(m.positions.iter().any(|p| p.x > 4.9 && p.x < 5.2));
    }
}

both! {
    /// Round five in wasm: text as instances filled in place, a UV unwrap,
    /// handle types, a sparse volume, and a bake through bytes.
    fn unwrap_handles_text_and_bakes() {
        let src = format!(r#"{{
  "fonts": {{"Helvetiker": {FONT}}},
  "nodes": [
    {{"id": "text", "type": "StringToCurves", "inputs": {{"String": "Ago\nAgo", "Align X": "Center"}}}},
    {{"id": "fill", "type": "FillCurve", "inputs": {{"Curve": {{"node": "text"}}}}}},
    {{"id": "solid", "type": "ExtrudeMesh", "inputs": {{"Mesh": {{"node": "fill"}}, "Offset Scale": 0.2}}}},
    {{"id": "ball", "type": "UvSphere", "inputs": {{"Segments": 16, "Rings": 8}}}},
    {{"id": "angle", "type": "EdgeAngle"}},
    {{"id": "seam", "type": "Compare", "inputs": {{"Operation": "Greater Than", "A": {{"node": "angle"}}, "B": 10}}}},
    {{"id": "uv", "type": "UVUnwrap", "inputs": {{"Seam": {{"node": "seam"}}, "Margin": 0.01}}}},
    {{"id": "mapped", "type": "StoreNamedAttribute", "inputs": {{"Geometry": {{"node": "ball"}}, "Domain": "Corner", "Name": "uv", "Value": {{"node": "uv"}}}}}},
    {{"id": "line", "type": "CurveLine"}},
    {{"id": "many", "type": "ResampleCurve", "inputs": {{"Curve": {{"node": "line"}}, "Count": 5}}}},
    {{"id": "bez", "type": "SetSplineType", "inputs": {{"Curve": {{"node": "many"}}, "Spline Type": "Bezier"}}}},
    {{"id": "vec", "type": "SetHandleType", "inputs": {{"Curve": {{"node": "bez"}}, "Handle Type": "Vector", "Mode": "Both"}}}},
    {{"id": "ring", "type": "CurveCircle", "inputs": {{"Resolution": 6, "Radius": 0.05}}}},
    {{"id": "tube", "type": "CurveToMesh", "inputs": {{"Curve": {{"node": "vec"}}, "Profile Curve": {{"node": "ring"}}}}}},
    {{"id": "pts", "type": "Points", "inputs": {{"Count": 1, "Position": [50, 0, 0]}}}},
    {{"id": "vol", "type": "PointsToVolume", "inputs": {{"Points": {{"node": "pts"}}, "Voxel Size": 0.05, "Radius": 0.4}}}},
    {{"id": "blob", "type": "VolumeToMesh", "inputs": {{"Volume": {{"node": "vol"}}}}}},
    {{"id": "all", "type": "JoinGeometry", "inputs": {{"Geometry": [{{"node": "solid"}}, {{"node": "mapped"}}, {{"node": "tube"}}, {{"node": "blob"}}]}}}},
    {{"id": "keep", "type": "Bake", "inputs": {{"Geometry": {{"node": "all"}}}}}}
  ],
  "output": {{"node": "keep"}}
}}"#);
        let mut tree = NodeTree::from_json(&src).unwrap();
        let live = tree.evaluate().unwrap();
        // Text stays instances until rendered.
        assert_eq!(live.instances.as_ref().unwrap().len(), 6);
        let bg = live.to_buffer_geometry();
        assert!(bg.get_attribute("uv").is_some());
        // Baked, through bytes, the same.
        tree.bake("keep").unwrap();
        let bytes = tree.bake_bytes("keep").unwrap();
        let mut fresh = NodeTree::from_json(&src).unwrap();
        fresh.load_bake_bytes("keep", &bytes).unwrap();
        assert_eq!(fresh.evaluate().unwrap(), live);
        assert!(threers::geometry_nodes::bake::decode(&bytes[..bytes.len() / 2]).is_err());
    }
}

both! {
    /// Round six in wasm: a Cloner with effectors and a falloff, a
    /// fracture, deformers, a formula and a clip.
    fn mograph_deformers_and_fracture() {
        let src = r#"{"nodes": [
            {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.2, 0.2, 0.2]}},
            {"id": "grid", "type": "Cloner", "inputs": {"Mode": "Grid", "Clones": {"node": "cube"}, "Count X": 5, "Count Y": 1, "Count Z": 5, "Spacing": [0.3, 0.3, 0.3]}},
            {"id": "near", "type": "SphericalField", "inputs": {"Radius": 0.8}},
            {"id": "pop", "type": "PlainEffector", "inputs": {"Instances": {"node": "grid"}, "Position": [0, 0.5, 0], "Scale": [1.5, 1.5, 1.5], "Strength": {"node": "near"}}},
            {"id": "ball", "type": "UvSphere", "inputs": {"Segments": 16, "Rings": 8}},
            {"id": "broken", "type": "VoronoiFracture", "inputs": {"Geometry": {"node": "ball"}, "Count": 5, "Seed": 1}},
            {"id": "apart", "type": "RandomEffector", "inputs": {"Instances": {"node": "broken"}, "Position": [0.3, 0.3, 0.3], "Rotation": [0.5, 0.5, 0.5]}},
            {"id": "col", "type": "Cylinder", "inputs": {"Vertices": 12, "Radius": 0.1, "Depth": 2}},
            {"id": "fine", "type": "SubdivideMesh", "inputs": {"Mesh": {"node": "col"}, "Level": 3}},
            {"id": "twist", "type": "Twist", "inputs": {"Geometry": {"node": "fine"}, "Angle": 2}},
            {"id": "bend", "type": "Bend", "inputs": {"Geometry": {"node": "twist"}, "Angle": 1.2}},
            {"id": "wobble", "type": "Formula", "inputs": {"Formula": "sin(y * 8) * 0.5 + 0.5"}},
            {"id": "puffed", "type": "Displace", "inputs": {"Geometry": {"node": "bend"}, "Height": {"node": "wobble"}, "Strength": 0.05}},
            {"id": "cut", "type": "Clip", "inputs": {"Geometry": {"node": "puffed"}, "Origin": [0, 0.5, 0]}},
            {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "pop"}, {"node": "apart"}, {"node": "cut"}]}}
        ], "output": {"node": "all"}}"#;
        let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
        assert_eq!(g.instances.as_ref().unwrap().len(), 25 + 5);
        let bg = g.to_buffer_geometry();
        assert!(bg.get_attribute("position").unwrap().array.len() / 9 > 1000);
    }
}

both! {
    /// Round seven in wasm: a Volume Builder with a gyroid, a wrangle,
    /// weathered terrain, PCG point thinning, decimation.
    fn sdf_wrangle_terrain_and_pcg() {
        let src = r#"{"nodes": [
            {"id": "lattice", "type": "Formula", "inputs": {"Formula": "max(abs(gyroid(P, 2)) - 0.04, sphere(P, 0.5))"}},
            {"id": "body", "type": "FieldToSDF", "inputs": {"Value": {"node": "lattice"}, "Min": [-0.6, -0.6, -0.6], "Max": [0.6, 0.6, 0.6], "Resolution": 40}},
            {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.9, 0.9, 0.9]}},
            {"id": "frame", "type": "StrutsToSDF", "inputs": {"Geometry": {"node": "cube"}, "Thickness": 0.08, "Voxel Size": 0.03}},
            {"id": "melt", "type": "SDFBoolean", "inputs": {"Grid 1": {"node": "body"}, "Grid 2": {"node": "frame"}, "Smooth": 0.05}},
            {"id": "solid", "type": "VolumeToMesh", "inputs": {"Volume": {"node": "melt"}}},
            {"id": "low", "type": "Decimate", "inputs": {"Mesh": {"node": "solid"}, "Ratio": 0.5}},
            {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 4, "Size Y": 4, "Vertices X": 32, "Vertices Y": 32}},
            {"id": "lift", "type": "AttributeWrangle", "inputs": {"Geometry": {"node": "grid"}, "Snippet": "h = noise(P * 0.7); @P.y = h * 1.5; @height = h;"}},
            {"id": "slump", "type": "ThermalErosion", "inputs": {"Mesh": {"node": "lift"}, "Iterations": 20}},
            {"id": "wash", "type": "HydraulicErosion", "inputs": {"Mesh": {"node": "slump"}, "Droplets": 2000}},
            {"id": "pts", "type": "DistributePointsOnFaces", "inputs": {"Mesh": {"node": "wash"}, "Density": 20}},
            {"id": "thin", "type": "SelfPruning", "inputs": {"Points": {"node": "pts"}, "Radius": 0.15}},
            {"id": "pick", "type": "WeightedRandom", "inputs": {"Weights": [[1], [3]], "Seed": 2}},
            {"id": "a", "type": "MeshCube", "inputs": {"Size": [0.1, 0.1, 0.1]}},
            {"id": "b", "type": "IcoSphere", "inputs": {"Radius": 0.06}},
            {"id": "pool", "type": "GeometryToInstance", "inputs": {"Geometry": [{"node": "a"}, {"node": "b"}]}},
            {"id": "spawn", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "thin"}, "Instance": {"node": "pool"}, "Pick Instance": true, "Instance Index": {"node": "pick"}}},
            {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "low"}, {"node": "wash"}, {"node": "spawn"}]}}
        ], "output": {"node": "all"}}"#;
        let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
        let m = g.mesh.as_ref().unwrap();
        assert!(m.point_attributes.contains_key("flow") && m.point_attributes.contains_key("height"));
        assert!(g.instances.as_ref().unwrap().len() > 20);
        assert!(g.to_buffer_geometry().get_attribute("position").unwrap().array.len() / 9 > 2000);
    }
}

both! {
    /// Round eight in wasm: a texture graph sampled onto a grid, a bevel,
    /// a region inset, a curve cloner with a signal, and a particle
    /// fountain stepped by a simulator.
    fn textures_particles_bevel_and_mash() {
        let src = r#"{
  "groups": {"Fountain": {"nodes": [
    {"id": "nozzle", "type": "MeshCircle", "inputs": {"Vertices": 8, "Radius": 0.1, "Fill Type": "NGon"}},
    {"id": "emit", "type": "EmitParticles", "inputs": {"Particles": {"group": "Particles"}, "Source": {"node": "nozzle"}, "Rate": 100, "Velocity": [0, 3, 0], "Delta Time": {"group": "Delta Time"}, "Frame": {"group": "Frame"}}},
    {"id": "push", "type": "ParticleForces", "inputs": {"Particles": {"node": "emit"}, "Delta Time": {"group": "Delta Time"}}},
    {"id": "move", "type": "ParticleIntegrate", "inputs": {"Particles": {"node": "push"}, "Delta Time": {"group": "Delta Time"}}},
    {"id": "land", "type": "ParticleCollide", "inputs": {"Particles": {"node": "move"}}}
  ], "outputs": [{"name": "Particles", "node": "land"}]}},
  "nodes": [
    {"id": "tiles", "type": "TileGenerator", "inputs": {"Resolution": 32}},
    {"id": "normal", "type": "HeightToNormal", "inputs": {"Height": {"node": "tiles"}}},
    {"id": "grid", "type": "MeshGrid", "inputs": {"Vertices X": 16, "Vertices Y": 16}},
    {"id": "n", "type": "ImageTexture", "inputs": {"Image": {"node": "normal"}}},
    {"id": "tinted", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "grid"}, "Name": "color", "Value": {"node": "n"}}},
    {"id": "cube", "type": "MeshCube"},
    {"id": "soft", "type": "Bevel", "inputs": {"Mesh": {"node": "cube"}, "Width": 0.1, "Segments": 3}},
    {"id": "slab", "type": "MeshGrid", "inputs": {"Vertices X": 4, "Vertices Y": 4}},
    {"id": "dish", "type": "InsetFaces", "inputs": {"Mesh": {"node": "slab"}, "Individual": false, "Thickness": 0.1, "Depth": -0.1}},
    {"id": "ring", "type": "CurveCircle", "inputs": {"Radius": 2}},
    {"id": "beads", "type": "Cloner", "inputs": {"Mode": "Curve", "Curve": {"node": "ring"}, "Clones": {"node": "cube"}, "Count": 12}},
    {"id": "shimmer", "type": "SignalEffector", "inputs": {"Instances": {"node": "beads"}, "Position": [0, 0.5, 0], "Time": 1.5}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Fountain"}},
    {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "tinted"}, {"node": "soft"}, {"node": "dish"}, {"node": "shimmer"}, {"node": "sim"}]}}
  ],
  "output": {"node": "all"}
}"#;
        let mut sim = NodeTree::from_json(src).unwrap().simulator();
        let mut g = threers::geometry_nodes::Geometry::default();
        for _ in 0..12 {
            g = sim.step(1.0 / 24.0).unwrap();
        }
        assert!(g.points.as_ref().unwrap().positions.len() > 30);
        assert_eq!(g.instances.as_ref().unwrap().len(), 12);
        assert!(g.to_buffer_geometry().get_attribute("color").is_some());
    }
}

both! {
    /// Round nine in wasm: a bevel on chosen edges and an open border, and
    /// particles flocking, as a fluid and repelling, in a simulation.
    fn selective_bevel_and_interacting_particles() {
        let src = r#"{
  "groups": {"Swarm": {"nodes": [
    {"id": "src", "type": "IcoSphere", "inputs": {"Radius": 0.3}},
    {"id": "emit", "type": "EmitParticles", "inputs": {"Particles": {"group": "Particles"}, "Source": {"node": "src"}, "Rate": 300, "Normal Speed": 0.5, "Lifetime Min": 5, "Lifetime Max": 5, "Delta Time": {"group": "Delta Time"}, "Frame": {"group": "Frame"}}},
    {"id": "flock", "type": "ParticleInteract", "inputs": {"Particles": {"node": "emit"}, "Mode": "Flock", "Delta Time": {"group": "Delta Time"}}},
    {"id": "fluid", "type": "ParticleInteract", "inputs": {"Particles": {"node": "flock"}, "Mode": "Fluid", "Radius": 0.15, "Delta Time": {"group": "Delta Time"}}},
    {"id": "repel", "type": "ParticleInteract", "inputs": {"Particles": {"node": "fluid"}, "Mode": "Repel", "Radius": 0.05, "Delta Time": {"group": "Delta Time"}}},
    {"id": "move", "type": "ParticleIntegrate", "inputs": {"Particles": {"node": "repel"}, "Delta Time": {"group": "Delta Time"}}}
  ], "outputs": [{"name": "Particles", "node": "move"}]}},
  "nodes": [
    {"id": "cube", "type": "MeshCube"},
    {"id": "y", "type": "Position"},
    {"id": "sep", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "y"}}},
    {"id": "top", "type": "Compare", "inputs": {"A": {"node": "sep", "socket": "Y"}, "B": 0.4}},
    {"id": "round", "type": "Bevel", "inputs": {"Mesh": {"node": "cube"}, "Selection": {"node": "top"}, "Width": 0.1, "Segments": 3}},
    {"id": "sheet", "type": "MeshGrid", "inputs": {"Vertices X": 6, "Vertices Y": 6}},
    {"id": "faces", "type": "EdgeNeighbors"},
    {"id": "edge", "type": "Compare", "inputs": {"Operation": "Less Than", "A": {"node": "faces"}, "B": 2}},
    {"id": "rim", "type": "Bevel", "inputs": {"Mesh": {"node": "sheet"}, "Selection": {"node": "edge"}, "Width": 0.05, "Segments": 2}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Swarm"}},
    {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "round"}, {"node": "rim"}, {"node": "sim"}]}}
  ],
  "output": {"node": "all"}
}"#;
        let mut sim = NodeTree::from_json(src).unwrap().simulator();
        let mut g = threers::geometry_nodes::Geometry::default();
        for _ in 0..10 {
            g = sim.step(1.0 / 24.0).unwrap();
        }
        let p = g.points.as_ref().unwrap();
        assert!(p.positions.len() > 100 && p.positions.iter().all(|q| q.x.is_finite()));
        assert!(p.attributes.contains_key("density"));
        assert!(g.mesh.as_ref().unwrap().faces_len() > 50);
    }
}

both! {
    /// Houdini's way in wasm: a Detail Wrangle builds a spiral from
    /// nothing with a loop and a parameter, a Point Wrangle sizes and
    /// orients its points, and Copy to Points places cubes by those
    /// attributes.
    fn vex_wrangles_and_copy_to_points() {
        let src = r#"{"nodes": [
            {"id": "spiral", "type": "DetailWrangle", "inputs": {"Count": 60,
             "Snippet": "int pts[];\nfor (int i = 0; i < chi('Count'); i++) {\n    float a = i * 0.3;\n    append(pts, addpoint(0, set(cos(a), i * 0.02, sin(a))));\n}\naddprim(0, 'polyline', pts);"}},
            {"id": "size", "type": "PointWrangle", "inputs": {"Geometry": {"node": "spiral"},
             "Snippet": "@pscale = fit(@ptnum, 0, @numpt - 1, 0.5, 1.5);\np@orient = quaternion(@ptnum * 0.3, {0, 1, 0});\n@Cd = set(rand(@ptnum), 0.5, 1);"}},
            {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.05, 0.05, 0.05]}},
            {"id": "copies", "type": "CopyToPoints", "inputs": {"Geometry": {"node": "cube"}, "Points": {"node": "size"}}}
        ], "output": {"node": "copies"}}"#;
        let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
        let m = g.mesh.as_ref().unwrap();
        assert_eq!(m.faces_len(), 60 * 6);
        assert!(m.point_attributes.contains_key("color"));
        let areas = m.face_areas();
        let first: f32 = areas[..6].iter().sum();
        let last: f32 = areas[59 * 6..].iter().sum();
        assert!((last / first - 9.0).abs() < 1e-3, "pscale 0.5 to 1.5 is 9x the area: {}", last / first);
    }
}
