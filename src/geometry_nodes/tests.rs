use super::field::Compare;
use super::*;
use crate::math::Vector3;

fn mesh(g: &Geometry) -> &Mesh {
    g.mesh.as_ref().expect("a mesh")
}

/// Total area of a mesh's faces.
fn area(m: &Mesh) -> f32 {
    m.face_areas().iter().sum()
}

/// Volume enclosed by a closed mesh (divergence theorem over the fan
/// triangles); positive when its faces face out.
fn volume(m: &Mesh) -> f32 {
    m.triangle_corners()
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[m.corner_verts[i] as usize]);
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

#[test]
fn primitives_have_the_right_shape_and_face_out() {
    let grid = nodes::mesh_grid(2.0, 3.0, 5, 4);
    let g = mesh(&grid);
    assert_eq!((g.positions.len(), g.faces_len()), (20, 12));
    assert!((area(g) - 6.0).abs() < 1e-4);
    assert!(
        g.face_normals().iter().all(|n| n.y > 0.99),
        "the grid does not face +Y"
    );

    let cube = nodes::mesh_cube(Vector3::new(2.0, 2.0, 2.0));
    let c = mesh(&cube);
    assert_eq!(c.faces_len(), 6);
    assert!((volume(c) - 8.0).abs() < 1e-4, "cube volume {}", volume(c));

    let sphere = nodes::uv_sphere(32, 16, 1.0);
    let v = volume(mesh(&sphere));
    assert!(
        v > 4.0 && v < 4.2,
        "uv sphere volume {v}, 4.19 for the true sphere"
    );
    let ico = nodes::ico_sphere(1.0, 3);
    let vi = volume(mesh(&ico));
    assert!(vi > 4.1 && vi < 4.2, "icosphere volume {vi}");
    assert_eq!(mesh(&ico).faces_len(), 20 * 64);

    let cyl = nodes::cylinder(64, 1.0, 2.0, true);
    let vc = volume(mesh(&cyl));
    assert!(
        (vc - std::f32::consts::PI * 2.0).abs() < 0.02,
        "cylinder volume {vc}"
    );
    let cone = nodes::cone(64, 0.0, 1.0, 3.0, true);
    let vk = volume(mesh(&cone));
    assert!((vk - std::f32::consts::PI).abs() < 0.02, "cone volume {vk}");

    let line = nodes::mesh_line(5, Vector3::ZERO, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(mesh(&line).edges().len(), 4);
}

#[test]
fn fields_evaluate_per_element() {
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let m = mesh(&grid);
    let ctx = field::MeshContext {
        mesh: m,
        domain: Domain::Point,
    };
    // Index, position, arithmetic broadcasting a float over a vector.
    let f = Field::Position.mul(2.0).add(Field::vector(0.0, 1.0, 0.0));
    let v = f.evaluate(&ctx);
    assert_eq!(v[0].as_vector(), Vector3::new(-2.0, 1.0, -2.0));
    let idx = Field::Index.evaluate(&ctx);
    assert_eq!(idx[8].as_int(), 8);
    // Faces see their centres.
    let faces = Field::Position.evaluate(&field::MeshContext {
        mesh: m,
        domain: Domain::Face,
    });
    assert_eq!(faces.len(), 4);
    assert_eq!(faces[0].as_vector(), Vector3::new(-0.5, 0.0, -0.5));
    // Random values: stable, in range, differing.
    let r = Field::random_float(2.0, 3.0, 5).evaluate(&ctx);
    assert!(r.iter().all(|x| (2.0..3.0).contains(&x.as_float())));
    assert_ne!(r[0].as_float(), r[1].as_float());
    assert_eq!(r, Field::random_float(2.0, 3.0, 5).evaluate(&ctx));
    // A comparison.
    let right = Field::Position.x().gt(0.5).evaluate(&ctx);
    assert_eq!(right.iter().filter(|b| b.as_bool()).count(), 3);
}

#[test]
fn set_position_moves_only_the_selection() {
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let lifted = nodes::set_position(
        &grid,
        &Field::Position.x().gt(0.5),
        None,
        &Field::vector(0.0, 1.0, 0.0),
    );
    let m = mesh(&lifted);
    let raised = m.positions.iter().filter(|p| p.y == 1.0).count();
    assert_eq!(raised, 3);
    assert!(m.positions.iter().all(|p| p.y == 0.0 || p.x > 0.5));
}

#[test]
fn extrude_subdivide_and_delete() {
    // A cube's top face extruded up one: one more unit of volume, four
    // walls more.
    let cube = nodes::mesh_cube(Vector3::new(2.0, 2.0, 2.0));
    let top = Field::Normal.y().gt(0.5);
    let tall = nodes::extrude_mesh(&cube, &top, None, 1.0, false);
    let m = mesh(&tall);
    assert_eq!(m.faces_len(), 10);
    assert!(
        (volume(m) - 12.0).abs() < 1e-3,
        "extruded volume {}",
        volume(m)
    );

    // Linear subdivision keeps the shape; Catmull–Clark shrinks a cube
    // toward a sphere.
    let sub = nodes::subdivide_mesh(&cube, 2);
    assert_eq!(mesh(&sub).faces_len(), 6 * 16);
    assert!((volume(mesh(&sub)) - 8.0).abs() < 1e-3);
    // One Catmull–Clark step moves a cube's corner from (1, 1, 1) to
    // (F + 2R)/3 with F = (1/3, 1/3, 1/3), R = (2/3, 2/3, 2/3): 5/9 each.
    let once = nodes::subdivision_surface(&cube, 1);
    let corner = mesh(&cube)
        .positions
        .iter()
        .position(|p| *p == Vector3::new(1.0, 1.0, 1.0))
        .unwrap();
    let moved = mesh(&once).positions[corner];
    assert!(
        (moved - Vector3::new(5.0 / 9.0, 5.0 / 9.0, 5.0 / 9.0)).length() < 1e-5,
        "corner at {moved:?}"
    );
    // Its limit is a rounded blob about 0.85 across the half-width.
    let smooth = nodes::subdivision_surface(&cube, 3);
    let vs = volume(mesh(&smooth));
    assert!(vs > 2.2 && vs < 3.2, "Catmull–Clark cube volume {vs}");
    // Every point of the smooth cube inside the original.
    assert!(mesh(&smooth)
        .positions
        .iter()
        .all(|p| p.x.abs() <= 1.0 + 1e-4));

    // Deleting the grid's right half.
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let left = nodes::delete_geometry(&grid, Domain::Face, &Field::Position.x().gt(0.0));
    assert_eq!(mesh(&left).faces_len(), 8);
}

#[test]
fn scatter_and_instance() {
    let grid = nodes::mesh_grid(4.0, 4.0, 2, 2);
    let pts = nodes::distribute_points_on_faces(&grid, 20.0, None, 3);
    let n = pts.points.as_ref().unwrap().positions.len();
    // 16 square units at 20 a unit: about 320.
    assert!((250..390).contains(&n), "{n} points");
    assert!(pts
        .points
        .as_ref()
        .unwrap()
        .positions
        .iter()
        .all(|p| p.x.abs() <= 2.0 && p.z.abs() <= 2.0 && p.y == 0.0));
    // Same seed, same points.
    assert_eq!(pts, nodes::distribute_points_on_faces(&grid, 20.0, None, 3));

    let cube = nodes::mesh_cube(Vector3::new(0.1, 0.1, 0.1));
    let scale = Field::random_float(1.0, 2.0, 1);
    let inst = nodes::instance_on_points(
        &pts,
        &true.into(),
        &cube,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::combine(scale.clone(), scale.clone(), scale),
    );
    assert_eq!(inst.instances.as_ref().unwrap().len(), n);
    let real = nodes::realize_instances(&inst);
    assert_eq!(mesh(&real).faces_len(), 6 * n);
    let per_ref = inst.instanced_meshes();
    assert_eq!(per_ref.len(), 1);
    assert_eq!(per_ref[0].1.len(), n);
}

#[test]
fn curves_sweep_into_tubes() {
    let path = nodes::curve_spiral(16, 2.0, 1.0, 1.0, 2.0);
    let profile = nodes::curve_circle(12, 0.1);
    let tube = nodes::curve_to_mesh(&path, Some(&profile), false);
    let m = mesh(&tube);
    let rings = path.curves.as_ref().unwrap().positions.len();
    assert_eq!(m.positions.len(), rings * 12);
    assert_eq!(m.faces_len(), (rings - 1) * 12);
    // The tube faces out: its normals point away from the path.
    let path_pts = &path.curves.as_ref().unwrap().positions;
    let normals = m.face_normals();
    let centres = m.face_centers();
    let outward = (0..m.faces_len())
        .filter(|&f| {
            let near = path_pts
                .iter()
                .min_by(|a, b| {
                    a.distance_to(centres[f])
                        .partial_cmp(&b.distance_to(centres[f]))
                        .unwrap()
                })
                .unwrap();
            normals[f].dot(centres[f] - *near) > 0.0
        })
        .count();
    assert!(
        outward > m.faces_len() * 9 / 10,
        "{outward} of {} faces face out",
        m.faces_len()
    );

    let resampled = nodes::resample_curve(
        &nodes::curve_line(Vector3::ZERO, Vector3::new(0.0, 3.0, 0.0)),
        4,
    );
    let c = resampled.curves.unwrap();
    assert_eq!(
        c.positions,
        vec![
            Vector3::ZERO,
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 2.0, 0.0),
            Vector3::new(0.0, 3.0, 0.0)
        ]
    );

    let disc = nodes::fill_curve(&nodes::curve_circle(64, 1.0));
    assert!((area(mesh(&disc)) - std::f32::consts::PI).abs() < 0.01);
}

#[test]
fn attributes_store_capture_and_render() {
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let stored = nodes::store_named_attribute(&grid, Domain::Point, "height", &Field::Position.x());
    let (moved, captured) = nodes::capture_attribute(&stored, Domain::Point, &Field::Position.x());
    // Moved after the capture: the captured value is still the old x.
    let moved = nodes::set_position(&moved, &true.into(), None, &Field::vector(5.0, 0.0, 0.0));
    let m = mesh(&moved);
    let ctx = field::MeshContext {
        mesh: m,
        domain: Domain::Point,
    };
    let old = captured.evaluate(&ctx);
    assert_eq!(old[0].as_float(), -1.0);
    assert_eq!(m.positions[0].x, 4.0);
    // Renders with the attribute along.
    let bg = moved.to_buffer_geometry();
    assert_eq!(bg.get_attribute("position").unwrap().array.len(), 8 * 3 * 3);
    assert_eq!(bg.get_attribute("height").unwrap().item_size, 1);
    // Merge by distance welds a doubled grid back to one.
    let doubled = nodes::join(&[grid.clone(), grid.clone()]);
    let welded = nodes::merge_by_distance(&doubled, 1e-4);
    assert_eq!(mesh(&welded).positions.len(), 9);
}

#[test]
fn a_node_tree_from_json_round_trips_and_evaluates() {
    let src = r#"{
        "inputs": {"Density": 12},
        "nodes": [
            {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 3, "Size Y": 3, "Vertices X": 4, "Vertices Y": 4}},
            {"id": "pts", "type": "DistributePointsOnFaces", "inputs": {"Mesh": {"node": "grid"}, "Density": {"group": "Density"}, "Seed": 4}},
            {"id": "rand", "type": "RandomValue", "inputs": {"Min": 0.5, "Max": 2, "Seed": 9}},
            {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.05, 0.05, 0.05]}},
            {"id": "inst", "type": "InstanceOnPoints", "inputs": {"Points": {"node": "pts", "socket": "Points"}, "Instance": {"node": "cube"}, "Rotation": {"node": "pts", "socket": "Rotation"}, "Scale": {"node": "rand"}}},
            {"id": "real", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "inst"}}},
            {"id": "out", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "grid"}, {"node": "real"}]}}
        ],
        "output": {"node": "out"}
    }"#;
    let tree = NodeTree::from_json(src).unwrap();
    let g = tree.evaluate().unwrap();
    let m = g.mesh.as_ref().unwrap();
    assert!(m.faces_len() > 9 + 6 * 60, "{} faces", m.faces_len());
    let again = NodeTree::from_json(&tree.to_json()).unwrap();
    assert_eq!(again, tree);
    assert_eq!(again.evaluate().unwrap(), g);
    // A bad link is an error, not a panic.
    let mut broken = tree.clone();
    broken.output = Some(("nope".into(), None));
    assert!(broken.evaluate().is_err());
}

/// Extruding faces individually by a random offset raises each face as a
/// whole: every top stays flat (its corners moved alike), and the tops
/// differ from one another.
#[test]
fn individual_extrude_offsets_are_per_face() {
    let grid = nodes::mesh_grid(2.0, 2.0, 4, 4);
    let up = Field::combine(0.0.into(), Field::random_float(0.1, 1.0, 6), 0.0.into());
    let towers = nodes::extrude_mesh(&grid, &true.into(), Some(&up), 1.0, true);
    let m = mesh(&towers);
    let top = match m.face_attributes.get("top") {
        Some(Column::Bool(v)) => v.clone(),
        _ => panic!("no top attribute"),
    };
    let mut heights = Vec::new();
    for f in 0..m.faces_len() {
        if top[f] {
            let ys: Vec<f32> = m
                .face(f)
                .iter()
                .map(|&v| m.positions[v as usize].y)
                .collect();
            assert!(
                ys.iter().all(|y| (y - ys[0]).abs() < 1e-6),
                "a tilted top: {ys:?}"
            );
            heights.push(ys[0]);
        }
    }
    assert_eq!(heights.len(), 9);
    heights.sort_by(|a, b| a.partial_cmp(b).unwrap());
    heights.dedup();
    assert!(
        heights.len() > 5,
        "the tops are not each their own height: {heights:?}"
    );
}

/// A smooth face's corner normals average only the smooth faces around
/// its point: a cone's smooth sides are not tipped over by its flat cap,
/// so every side normal points outward and upward.
#[test]
fn smooth_normals_stop_at_flat_faces() {
    let cone = nodes::cone(16, 0.0, 0.5, 1.0, true);
    let bg = cone.to_buffer_geometry();
    let n = &bg.get_attribute("normal").unwrap().array;
    let p = &bg.get_attribute("position").unwrap().array;
    let mut down = 0;
    for (nv, pv) in n.chunks(3).zip(p.chunks(3)) {
        // Corners on the cap face straight down; on the sides, up and out.
        let on_cap = nv[1] < -0.99;
        if !on_cap && (nv[1] < 0.0 || nv[0] * pv[0] + nv[2] * pv[2] < 0.0) {
            down += 1;
        }
    }
    assert_eq!(down, 0, "{down} side corners face down or in");
}

/// Joined meshes keep one value per element in every attribute, whether
/// both, one or neither side had it — over many joins, as realising
/// instances does.
#[test]
fn joined_attributes_stay_aligned() {
    let a = nodes::store_named_attribute(
        &nodes::mesh_cube(Vector3::ONE),
        Domain::Point,
        "color",
        &Field::vector(1.0, 0.0, 0.0),
    );
    let b = nodes::store_named_attribute(
        &nodes::cone(8, 0.0, 0.5, 1.0, true),
        Domain::Point,
        "color",
        &Field::vector(0.0, 1.0, 0.0),
    );
    let plain = nodes::mesh_grid(1.0, 1.0, 3, 3);
    let joined = nodes::join(&[a.clone(), b.clone(), plain, a, b]);
    let m = mesh(&joined);
    for (name, col) in &m.point_attributes {
        assert_eq!(col.len(), m.positions.len(), "point attribute {name}");
    }
    for (name, col) in &m.face_attributes {
        assert_eq!(col.len(), m.faces_len(), "face attribute {name}");
    }
    // The cone's points (after the cube's 8) are green.
    match m.point_attributes.get("color") {
        Some(Column::Vector(v)) => {
            assert_eq!(v[0], Vector3::new(1.0, 0.0, 0.0));
            assert_eq!(v[8], Vector3::new(0.0, 1.0, 0.0));
        }
        other => panic!("colour column {other:?}"),
    }
}

fn floats_of(field: &Field, ctx: &dyn FieldContext) -> Vec<f32> {
    field.evaluate(ctx).iter().map(|v| v.as_float()).collect()
}

fn points_of(g: &Geometry) -> &PointCloud {
    g.points.as_ref().expect("points")
}

#[test]
fn sample_index_and_nearest_read_another_geometry() {
    // A line of five points, x = 0..4, each with its own "w" = 10 × index.
    let line = nodes::mesh_line(5, Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0));
    let line = nodes::store_named_attribute(&line, Domain::Point, "w", &Field::Index.mul(10.0f32));
    let probe = nodes::points(
        3,
        &Field::combine(Field::Index.mul(1.6f32), 0.3.into(), 0.0.into()),
        &0.1.into(),
    );
    let ctx = field::PointContext(points_of(&probe));
    // Index 0, 1, 2 read w at those indices; out of range is zero, or the
    // last when clamped.
    let by_index = Field::sample_index(
        &line,
        Domain::Point,
        Field::attribute("w"),
        Field::Index.mul(2i32),
        false,
    );
    assert_eq!(floats_of(&by_index, &ctx), [0.0, 20.0, 40.0]);
    let far = Field::sample_index(&line, Domain::Point, Field::attribute("w"), 9.into(), false);
    assert_eq!(floats_of(&far, &ctx), [0.0; 3]);
    let clamped = Field::sample_index(&line, Domain::Point, Field::attribute("w"), 9.into(), true);
    assert_eq!(floats_of(&clamped, &ctx), [40.0; 3]);
    // Probes at x = 0, 1.6, 3.2 are nearest points 0, 2, 3.
    let nearest =
        Field::sample_nearest(&line, Domain::Point, Field::attribute("w"), Field::Position);
    assert_eq!(floats_of(&nearest, &ctx), [0.0, 20.0, 30.0]);
}

#[test]
fn nearest_point_grid_agrees_with_a_full_scan() {
    let cloud = nodes::distribute_points_on_faces(&nodes::ico_sphere(1.0, 3), 40.0, None, 3);
    let probes = nodes::distribute_points_on_faces(
        &nodes::mesh_cube(Vector3::new(3.0, 3.0, 3.0)),
        30.0,
        None,
        8,
    );
    let src = &points_of(&cloud).positions;
    let ctx = field::PointContext(points_of(&probes));
    let got =
        Field::sample_nearest(&cloud, Domain::Point, Field::Index, Field::Position).evaluate(&ctx);
    for (q, g) in points_of(&probes).positions.iter().zip(got) {
        let best = src
            .iter()
            .map(|p| p.distance_to(*q))
            .fold(f32::INFINITY, f32::min);
        let d = src[g.as_int() as usize].distance_to(*q);
        assert!(d <= best + 1e-6, "grid found {d}, the scan {best}");
    }
}

#[test]
fn proximity_and_raycast_measure_against_faces() {
    // The unit-size cube's faces are 0.5 from its centre.
    let cube = nodes::mesh_cube(Vector3::ONE);
    let probe = nodes::points(
        2,
        &Field::combine(0.0.into(), Field::Index.mul(2.0f32).add(0.1f32), 0.0.into()),
        &0.1.into(),
    );
    let ctx = field::PointContext(points_of(&probe));
    // From (0, 0.1, 0), inside: the nearest face is the top or bottom at
    // 0.4; from (0, 2.1, 0) the top is 1.6 away.
    let d = floats_of(
        &Field::proximity(
            &cube,
            ProximityTarget::Faces,
            Field::Position,
            ProximityOutput::Distance,
        ),
        &ctx,
    );
    assert!(
        (d[0] - 0.4).abs() < 1e-5 && (d[1] - 1.6).abs() < 1e-5,
        "{d:?}"
    );
    // To the corners: from (0, 2.1, 0) the nearest is a top corner.
    let pd = floats_of(
        &Field::proximity(
            &cube,
            ProximityTarget::Points,
            Field::Position,
            ProximityOutput::Distance,
        ),
        &ctx,
    );
    let corner = Vector3::new(0.5, 0.5, 0.5).distance_to(Vector3::new(0.0, 2.1, 0.0));
    assert!((pd[1] - corner).abs() < 1e-5, "{pd:?}");
    // To the edges: the top edges are 0.5 across and 1.6 up.
    let ed = floats_of(
        &Field::proximity(
            &cube,
            ProximityTarget::Edges,
            Field::Position,
            ProximityOutput::Distance,
        ),
        &ctx,
    );
    assert!((ed[1] - (0.25f32 + 2.56).sqrt()).abs() < 1e-5, "{ed:?}");

    // Straight down from (0, 2.1, 0) hits the top at y = 0.5, facing up.
    let down = Field::vector(0.0, -1.0, 0.0);
    let hit = Field::raycast(
        &cube,
        Field::Position,
        down.clone(),
        100.0,
        RaycastOutput::HitPosition,
    )
    .evaluate(&ctx);
    assert!(
        hit[1].as_vector().distance_to(Vector3::new(0.0, 0.5, 0.0)) < 1e-5,
        "{:?}",
        hit[1]
    );
    let n = Field::raycast(
        &cube,
        Field::Position,
        down.clone(),
        100.0,
        RaycastOutput::HitNormal,
    )
    .evaluate(&ctx);
    assert!(n[1].as_vector().y > 0.999, "{:?}", n[1]);
    // Too short a ray, or one pointing away, misses.
    let short =
        Field::raycast(&cube, Field::Position, down, 1.0, RaycastOutput::IsHit).evaluate(&ctx);
    assert!(!short[1].as_bool());
    let up = Field::raycast(
        &cube,
        Field::Position,
        Field::vector(0.0, 1.0, 0.0),
        100.0,
        RaycastOutput::IsHit,
    )
    .evaluate(&ctx);
    assert!(!up[1].as_bool());
}

#[test]
fn accumulate_sums_in_order_per_group() {
    let pts = nodes::points(6, &Field::vector(0.0, 0.0, 0.0), &0.1.into());
    let ctx = field::PointContext(points_of(&pts));
    // Values 1..=6; groups 0,0,0,1,1,1.
    let v = Field::Index.add(1i32);
    let group = Field::compare(Compare::Greater, Field::Index, 2.into());
    let lead = floats_of(
        &Field::accumulate(v.clone(), Some(group.clone()), AccumulateMode::Leading),
        &ctx,
    );
    assert_eq!(lead, [1.0, 3.0, 6.0, 4.0, 9.0, 15.0]);
    let trail = floats_of(
        &Field::accumulate(v.clone(), Some(group.clone()), AccumulateMode::Trailing),
        &ctx,
    );
    assert_eq!(trail, [0.0, 1.0, 3.0, 0.0, 4.0, 9.0]);
    let total = floats_of(
        &Field::accumulate(v, Some(group), AccumulateMode::Total),
        &ctx,
    );
    assert_eq!(total, [6.0, 6.0, 6.0, 15.0, 15.0, 15.0]);
}

#[test]
fn statistics_bounds_and_sizes() {
    let grid = nodes::mesh_grid(2.0, 4.0, 3, 5);
    let st = nodes::attribute_statistic(&grid, Domain::Point, &Field::Position.x(), &true.into());
    assert_eq!(st.count, 15);
    assert!(
        (st.min.x + 1.0).abs() < 1e-6 && (st.max.x - 1.0).abs() < 1e-6 && st.mean.x.abs() < 1e-6
    );
    assert!((st.range.x - 2.0).abs() < 1e-6);
    // Three columns at −1, 0, 1: deviation √(2/3).
    assert!((st.standard_deviation.x - (2.0f32 / 3.0).sqrt()).abs() < 1e-5);
    let (bbox, min, max) = nodes::bounding_box(&grid);
    assert_eq!(
        (min, max),
        (Vector3::new(-1.0, 0.0, -2.0), Vector3::new(1.0, 0.0, 2.0))
    );
    assert_eq!(mesh(&bbox).faces_len(), 6);
    // 15 points, 22 edges, 8 faces, 32 corners.
    assert_eq!(nodes::domain_size(&grid)[..4], [15, 22, 8, 32]);
}

#[test]
fn curve_radius_scales_the_profile() {
    let path = nodes::curve_line(Vector3::ZERO, Vector3::new(0.0, 2.0, 0.0));
    let path = nodes::resample_curve(&path, 3);
    // Radius 1, 2, 3 along the curve.
    let path = nodes::set_curve_radius(&path, &true.into(), &Field::Index.add(1i32));
    let tube = nodes::curve_to_mesh(&path, Some(&nodes::curve_circle(16, 0.1)), false);
    let m = mesh(&tube);
    for (ring, want) in [(0, 0.1), (1, 0.2), (2, 0.3)] {
        let p = m.positions[ring * 16];
        let r = (p.x * p.x + p.z * p.z).sqrt();
        assert!((r - want).abs() < 1e-5, "ring {ring}: {r}");
    }
}

#[test]
fn curve_to_points_and_mesh_to_curve() {
    let circle = nodes::curve_circle(12, 1.0);
    let pts = nodes::curve_to_points(&circle, 0);
    let p = points_of(&pts);
    assert_eq!(p.positions.len(), 12);
    // Tangents run around the circle: perpendicular to the radius.
    match p.attributes.get("tangent") {
        Some(Column::Vector(t)) => {
            for (t, q) in t.iter().zip(&p.positions) {
                assert!(t.dot(*q).abs() < 1e-4 && (t.length() - 1.0).abs() < 1e-4);
            }
        }
        other => panic!("{other:?}"),
    }
    // A circle of edges becomes one closed curve; a line, one open one.
    let ring = nodes::mesh_to_curve(&nodes::mesh_circle(10, 1.0, false), &true.into());
    let c = ring.curves.as_ref().unwrap();
    assert_eq!(
        (c.curves_len(), c.positions.len(), c.cyclic[0]),
        (1, 10, true)
    );
    let line = nodes::mesh_to_curve(
        &nodes::mesh_line(6, Vector3::ZERO, Vector3::new(0.0, 0.0, 1.0)),
        &true.into(),
    );
    let c = line.curves.as_ref().unwrap();
    assert_eq!(
        (c.curves_len(), c.positions.len(), c.cyclic[0]),
        (1, 6, false)
    );
    // A grid's boundary edges (two faces' worth missing) chain into curves
    // that use every boundary edge once.
    let grid = nodes::mesh_grid(1.0, 1.0, 3, 3);
    let curve = nodes::mesh_to_curve(&grid, &true.into());
    let c = curve.curves.as_ref().unwrap();
    let segments: usize = (0..c.curves_len())
        .map(|k| c.points(k).len() - 1 + c.cyclic[k] as usize)
        .sum();
    assert_eq!(segments, 12);
}

#[test]
fn duplicate_scale_and_split() {
    let pts = nodes::points(
        3,
        &Field::combine(Field::Index.mul(1.0f32), 0.0.into(), 0.0.into()),
        &0.1.into(),
    );
    // Point i copied i + 1 times: 1 + 2 + 3.
    let dup = nodes::duplicate_elements(&pts, Domain::Point, &true.into(), &Field::Index.add(1i32));
    let p = points_of(&dup);
    assert_eq!(p.positions.len(), 6);
    assert_eq!(
        p.attributes.get("duplicate_index"),
        Some(&Column::Int(vec![0, 0, 1, 0, 1, 2].into()))
    );

    let cube = nodes::mesh_cube(Vector3::ONE);
    let faces = nodes::duplicate_elements(&cube, Domain::Face, &Field::Index.lt(2i32), &2.into());
    assert_eq!(
        (mesh(&faces).faces_len(), mesh(&faces).positions.len()),
        (4, 16)
    );

    // Each face of a cube split apart, then shrunk to half about its centre.
    let split = nodes::split_edges(&cube, &true.into());
    assert_eq!(mesh(&split).positions.len(), 24);
    let shrunk = nodes::scale_elements(&split, &true.into(), &0.5.into(), None);
    assert!(
        (area(mesh(&shrunk)) - 1.5).abs() < 1e-5,
        "area {}",
        area(mesh(&shrunk))
    );
    // Unsplit, the faces are one island: the cube scales about its centre.
    let small = nodes::scale_elements(&cube, &true.into(), &0.5.into(), None);
    assert!((volume(mesh(&small)) - 0.125).abs() < 1e-5);

    // Splitting only the grid's middle column of edges leaves two halves.
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let mid = Field::unary(Unary::Abs, Field::Position.x()).lt(0.01f32);
    let cut = nodes::split_edges(&grid, &mid);
    assert_eq!(mesh(&cut).positions.len(), 12);
}

#[test]
fn instances_translate_rotate_scale() {
    let pts = nodes::points(
        2,
        &Field::combine(Field::Index.mul(1.0f32), 0.0.into(), 0.0.into()),
        &0.1.into(),
    );
    let inst = nodes::instance_on_points(
        &pts,
        &true.into(),
        &nodes::mesh_cube(Vector3::ONE),
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    // Quarter turn about Y, then one unit along the instance's own +X —
    // which is now the geometry's −Z.
    let turned = nodes::rotate_instances(
        &inst,
        &true.into(),
        &Field::vector(0.0, std::f32::consts::FRAC_PI_2, 0.0),
        true,
    );
    let moved =
        nodes::translate_instances(&turned, &true.into(), &Field::vector(1.0, 0.0, 0.0), true);
    let (t, _, _) = moved.instances.as_ref().unwrap().transforms[1].decompose();
    assert!(t.distance_to(Vector3::new(1.0, 0.0, -1.0)) < 1e-5, "{t:?}");
    let world =
        nodes::translate_instances(&turned, &true.into(), &Field::vector(1.0, 0.0, 0.0), false);
    let (t, _, _) = world.instances.as_ref().unwrap().transforms[1].decompose();
    assert!(t.distance_to(Vector3::new(2.0, 0.0, 0.0)) < 1e-5, "{t:?}");
    let big = nodes::scale_instances(&inst, &Field::Index.gt(0i32), &Field::vector(2.0, 2.0, 2.0));
    let real = nodes::realize_instances(&big);
    assert!(
        (volume(mesh(&real)) - 9.0).abs() < 1e-4,
        "volume {}",
        volume(mesh(&real))
    );
}

#[test]
fn node_groups_and_repeat_zones() {
    let src = r#"{
  "groups": {
    "Grow": {
      "inputs": {"Amount": 0.1},
      "nodes": [
        {"id": "pos", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"},
                                                     "Offset": {"node": "off"}}},
        {"id": "off", "type": "VectorMath", "inputs": {"Operation": "Scale", "A": {"node": "n"}, "Scale": {"group": "Amount"}}},
        {"id": "n", "type": "Normal"}
      ],
      "outputs": [{"name": "Geometry", "node": "pos"}]
    },
    "Step": {
      "nodes": [
        {"id": "grow", "type": "Group", "inputs": {"Group": "Grow", "Geometry": {"group": "Geometry"}, "Amount": 0.25}},
        {"id": "count", "type": "DomainSize", "inputs": {"Geometry": {"node": "grow"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "grow"}, {"name": "Points", "node": "count", "socket": "Point Count"}]
    }
  },
  "nodes": [
    {"id": "sphere", "type": "IcoSphere", "inputs": {"Radius": 1, "Subdivisions": 2}},
    {"id": "loop", "type": "Repeat", "inputs": {"Body": "Step", "Iterations": 4, "Geometry": {"node": "sphere"}}}
  ],
  "output": {"node": "loop"}
}"#;
    let tree = NodeTree::from_json(src).unwrap();
    // Four steps of a quarter along the normal: radius 2.
    let g = tree.evaluate().unwrap();
    let r: Vec<f32> = mesh(&g).positions.iter().map(|p| p.length()).collect();
    // Area-weighted point normals of an icosphere are not quite radial,
    // so four steps drift ~1e-4.
    let worst = r.iter().fold(0.0f32, |m, r| m.max((r - 2.0).abs()));
    assert!(worst < 1e-3, "worst radius error {worst}");
    // The tree survives JSON, groups and named outputs included.
    let again = NodeTree::from_json(&tree.to_json()).unwrap();
    assert_eq!(again, tree);
    // A group called directly, its default Amount used.
    let mut given = std::collections::BTreeMap::new();
    given.insert(
        "Geometry".to_string(),
        Socket::Geometry(Box::new(nodes::ico_sphere(1.0, 1))),
    );
    let out = tree.groups["Grow"].evaluate_group(&given).unwrap();
    match &out[0].1 {
        Socket::Geometry(g) => assert!((mesh(g).positions[0].length() - 1.1).abs() < 1e-5),
        _ => panic!("not geometry"),
    }
    // A group calling itself is an error, not a hang.
    let bad = r#"{"groups": {"Loop": {"nodes": [{"id": "me", "type": "Group", "inputs": {"Group": "Loop"}}], "output": {"node": "me"}}},
                  "nodes": [{"id": "x", "type": "Group", "inputs": {"Group": "Loop"}}], "output": {"node": "x"}}"#;
    assert!(NodeTree::from_json(bad).unwrap().evaluate().is_err());
}

#[test]
fn repeat_zones_pass_the_iteration() {
    // Each run adds a cube raised by its iteration number: 0, 1, 2.
    let src = r#"{
  "groups": {
    "Stack": {
      "nodes": [
        {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.5, 0.5, 0.5]}},
        {"id": "up", "type": "CombineXYZ", "inputs": {"Y": {"group": "Iteration"}}},
        {"id": "moved", "type": "SetPosition", "inputs": {"Geometry": {"node": "cube"}, "Offset": {"node": "up"}}},
        {"id": "join", "type": "JoinGeometry", "inputs": {"Geometry": [{"group": "Geometry"}, {"node": "moved"}]}}
      ],
      "outputs": [{"name": "Geometry", "node": "join"}]
    }
  },
  "nodes": [{"id": "loop", "type": "Repeat", "inputs": {"Body": "Stack", "Iterations": 3}}],
  "output": {"node": "loop"}
}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    let m = mesh(&g);
    assert_eq!(m.faces_len(), 18);
    let top = m.positions.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    assert!((top - 2.25).abs() < 1e-5, "top {top}");
}

/// A chain of thousands of nodes evaluates without running the stack out:
/// nodes are ordered on an explicit stack, not by recursion.
#[test]
fn long_chains_do_not_recurse() {
    let mut tree = NodeTree::new();
    tree.add("n0", "MeshCube", &[]);
    for k in 1..5000 {
        tree.add(
            &format!("n{k}"),
            "Transform",
            &[
                (
                    "Geometry",
                    Input::Link {
                        node: format!("n{}", k - 1),
                        socket: None,
                    },
                ),
                (
                    "Translation",
                    Input::Value(Value::Vector(Vector3::new(0.001, 0.0, 0.0))),
                ),
            ],
        );
    }
    tree.set_output("n4999", None);
    let g = tree.evaluate().unwrap();
    let x = mesh(&g)
        .positions
        .iter()
        .map(|p| p.x)
        .fold(f32::MIN, f32::max);
    assert!((x - 5.499).abs() < 1e-2, "{x}");
}

fn values_on(field: &Field, g: &Geometry, domain: Domain) -> Vec<Value> {
    let ctx = sample::context_for(g, domain).expect("a component with that domain");
    field.evaluate(ctx.as_ref())
}

#[test]
fn textures_ramps_and_curves() {
    let pts = nodes::points(200, &Field::random_vector(-3.0, 3.0, 4), &0.1.into());
    // Voronoi: the distance to the nearest feature is at most a cell's
    // diagonal; its colour is one per cell, so nearby points mostly share.
    let d = values_on(
        &Field::texture(
            TextureKind::Voronoi,
            Field::Position,
            1.0,
            1.0,
            TextureOutput::Fac,
        ),
        &pts,
        Domain::Point,
    );
    assert!(
        d.iter().all(|v| (0.0..=1.8).contains(&v.as_float())),
        "{d:?}"
    );
    let wave = values_on(
        &Field::texture(
            TextureKind::WaveBands,
            Field::Position,
            1.0,
            0.0,
            TextureOutput::Fac,
        ),
        &pts,
        Domain::Point,
    );
    assert!(wave.iter().all(|v| (0.0..=1.0).contains(&v.as_float())));
    let line = nodes::points(
        3,
        &Field::combine(Field::Index.mul(0.5f32), 0.0.into(), 0.0.into()),
        &0.1.into(),
    );
    let grad = values_on(
        &Field::texture(
            TextureKind::GradientLinear,
            Field::Position,
            1.0,
            0.0,
            TextureOutput::Fac,
        ),
        &line,
        Domain::Point,
    );
    assert_eq!(
        grad.iter().map(|v| v.as_float()).collect::<Vec<_>>(),
        [0.0, 0.5, 1.0]
    );

    // A ramp from red to blue, halfway purple; a curve squaring by points.
    let ramp = Field::color_ramp(
        Field::Position.x(),
        vec![(1.0, [0.0, 0.0, 1.0, 1.0]), (0.0, [1.0, 0.0, 0.0, 1.0])],
    );
    let c = values_on(&ramp, &line, Domain::Point);
    assert_eq!(c[1].as_vector(), Vector3::new(0.5, 0.0, 0.5));
    let curve = Field::float_curve(
        Field::Position.x(),
        vec![(0.0, 0.0), (0.5, 0.25), (1.0, 1.0)],
    );
    let y: Vec<f32> = values_on(&curve, &line, Domain::Point)
        .iter()
        .map(|v| v.as_float())
        .collect();
    assert_eq!(y, [0.0, 0.25, 1.0]);
    let clamped: Vec<f32> = values_on(
        &Field::Position.x().clamp(0.2f32, 0.6f32),
        &line,
        Domain::Point,
    )
    .iter()
    .map(|v| v.as_float())
    .collect();
    assert_eq!(clamped, [0.2, 0.5, 0.6]);

    // +X turned a quarter about +Y is −Z, by axis and angle or by Euler.
    let one = nodes::points(1, &Field::vector(1.0, 0.0, 0.0), &0.1.into());
    let q = std::f32::consts::FRAC_PI_2;
    for f in [
        Field::vector_rotate(
            Field::Position,
            Field::vector(0.0, 0.0, 0.0),
            Field::vector(0.0, 1.0, 0.0),
            q.into(),
            RotateMode::AxisAngle,
        ),
        Field::vector_rotate(
            Field::Position,
            Field::vector(0.0, 0.0, 0.0),
            Field::vector(0.0, q, 0.0),
            0.0.into(),
            RotateMode::Euler,
        ),
    ] {
        let v = values_on(&f, &one, Domain::Point)[0].as_vector();
        assert!(v.distance_to(Vector3::new(0.0, 0.0, -1.0)) < 1e-5, "{v:?}");
    }
}

#[test]
fn inputs_read_topology() {
    // A 2 m line resampled to 5 points: factors 0, ¼ … 1.
    let line = nodes::resample_curve(
        &nodes::curve_line(Vector3::ZERO, Vector3::new(2.0, 0.0, 0.0)),
        5,
    );
    let f: Vec<f32> = values_on(&Field::input(InputKind::SplineFactor), &line, Domain::Point)
        .iter()
        .map(|v| v.as_float())
        .collect();
    assert_eq!(f, [0.0, 0.25, 0.5, 0.75, 1.0]);
    let l = values_on(&Field::input(InputKind::SplineLength), &line, Domain::Point);
    assert!((l[4].as_float() - 2.0).abs() < 1e-6);
    let idx = values_on(&Field::input(InputKind::SplineIndex), &line, Domain::Point);
    assert_eq!(idx[3], Value::Int(3));
    let total = values_on(&Field::input(InputKind::CurveLength), &line, Domain::Curve);
    assert!((total[0].as_float() - 2.0).abs() < 1e-6);

    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let area = values_on(&Field::input(InputKind::FaceArea), &grid, Domain::Face);
    assert!(area.iter().all(|a| (a.as_float() - 1.0).abs() < 1e-6));
    let el = values_on(&Field::input(InputKind::EdgeLength), &grid, Domain::Edge);
    assert!(el.iter().all(|a| (a.as_float() - 1.0).abs() < 1e-6));

    // Two cubes apart are two islands, per face too.
    let two = nodes::join(&[
        nodes::mesh_cube(Vector3::ONE),
        nodes::transform(
            &nodes::mesh_cube(Vector3::ONE),
            Vector3::new(3.0, 0.0, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
    ]);
    let isl = values_on(&Field::input(InputKind::MeshIsland), &two, Domain::Face);
    assert_eq!(
        isl.iter().map(|v| v.as_int()).collect::<Vec<_>>(),
        [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]
    );

    let pts = nodes::points(1, &Field::vector(0.0, 0.0, 0.0), &0.1.into());
    let inst = nodes::instance_on_points(
        &pts,
        &true.into(),
        &nodes::mesh_cube(Vector3::ONE),
        &Field::vector(0.3, 0.0, 0.0),
        &Field::vector(2.0, 3.0, 4.0),
    );
    let rot = values_on(
        &Field::input(InputKind::InstanceRotation),
        &inst,
        Domain::Instance,
    )[0]
    .as_vector();
    let scl = values_on(
        &Field::input(InputKind::InstanceScale),
        &inst,
        Domain::Instance,
    )[0]
    .as_vector();
    assert!(
        rot.distance_to(Vector3::new(0.3, 0.0, 0.0)) < 1e-5
            && scl.distance_to(Vector3::new(2.0, 3.0, 4.0)) < 1e-4,
        "{rot:?} {scl:?}"
    );
}

fn curve(g: &Geometry) -> &Curves {
    g.curves.as_ref().expect("curves")
}

#[test]
fn more_curve_nodes() {
    let b = nodes::bezier_segment(
        8,
        Vector3::ZERO,
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let c = &curve(&b).evaluated();
    assert_eq!(
        (c.positions[0], c.positions[8]),
        (Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0))
    );
    // Halfway: ¾ up, between the handles.
    assert!(c.positions[4].distance_to(Vector3::new(0.5, 0.75, 0.0)) < 1e-6);

    // A full arc closes; a half one is open and π long.
    assert!(curve(&nodes::curve_arc(32, 1.0, 0.0, std::f32::consts::TAU)).cyclic[0]);
    let half = nodes::curve_arc(200, 1.0, 0.0, std::f32::consts::PI);
    assert!((nodes::curve_length(&half) - std::f32::consts::PI).abs() < 1e-3);
    let star = nodes::curve_star(5, 0.5, 1.0, 0.0);
    assert_eq!(curve(&star).positions.len(), 10);
    assert!((nodes::curve_length(&nodes::curve_quadrilateral(2.0, 1.0)) - 6.0).abs() < 1e-6);

    let line = nodes::resample_curve(
        &nodes::curve_line(Vector3::ZERO, Vector3::new(4.0, 0.0, 0.0)),
        5,
    );
    let back = nodes::reverse_curve(&line, &true.into());
    assert_eq!(curve(&back).positions[0], Vector3::new(4.0, 0.0, 0.0));
    assert_eq!(
        curve(&nodes::subdivide_curve(&line, 2)).positions.len(),
        5 + 4 * 2
    );
    let mid = nodes::trim_curve(&line, 0.25, 0.75);
    let m = curve(&mid);
    assert_eq!(
        (m.positions[0], *m.positions.last().unwrap()),
        (Vector3::new(1.0, 0.0, 0.0), Vector3::new(3.0, 0.0, 0.0))
    );
    assert!((nodes::curve_length(&mid) - 2.0).abs() < 1e-6);

    // A square's corners rounded: no point left at a corner, shorter.
    let square = nodes::curve_quadrilateral(2.0, 2.0);
    let round = nodes::fillet_curve(&square, 0.4, 6);
    let r = curve(&round);
    assert_eq!(r.positions.len(), 4 * 7);
    assert!(r
        .positions
        .iter()
        .all(|p| p.x.abs() + p.z.abs() < 2.0 - 1e-3));
    assert!(nodes::curve_length(&round) < 8.0);

    // Radius survives resampling, interpolated.
    let radius = nodes::set_curve_radius(&line, &true.into(), &Field::Index.mul(1.0f32));
    let finer = nodes::resample_curve(&radius, 9);
    match curve(&finer).point_attributes.get("radius") {
        Some(Column::Float(v)) => assert!((v[1] - 0.5).abs() < 1e-5, "{v:?}"),
        other => panic!("{other:?}"),
    }

    // Tilt turns the profile: a flat profile across the curve turns from
    // the normal toward the binormal.
    let path = nodes::curve_line(Vector3::ZERO, Vector3::new(0.0, 0.0, 1.0));
    let profile = nodes::curve_line(Vector3::new(-0.5, 0.0, 0.0), Vector3::new(0.5, 0.0, 0.0));
    let flat = nodes::curve_to_mesh(&path, Some(&profile), false);
    let tilted = nodes::curve_to_mesh(
        &nodes::set_curve_tilt(&path, &true.into(), &std::f32::consts::FRAC_PI_2.into()),
        Some(&profile),
        false,
    );
    let (a, b) = (mesh(&flat).positions[0], mesh(&tilted).positions[0]);
    assert!(
        (a.dot(b)).abs() < 1e-5 && (b.length() - 0.5).abs() < 1e-5,
        "{a:?} {b:?}"
    );
}

#[test]
fn dual_extrude_and_materials() {
    // A cube's dual is an octahedron: 6 points, 8 triangles, facing out.
    let dual = nodes::dual_mesh(&nodes::mesh_cube(Vector3::new(2.0, 2.0, 2.0)));
    let d = mesh(&dual);
    assert_eq!((d.positions.len(), d.faces_len()), (6, 8));
    assert!((volume(d) - 4.0 / 3.0).abs() < 1e-4, "volume {}", volume(d));

    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let spikes = nodes::extrude_points(&grid, &Field::Index.lt(2i32), None, 0.5);
    let s = mesh(&spikes);
    assert_eq!((s.positions.len(), s.loose_edges.len()), (11, 2));
    assert!((s.positions[9].y - 0.5).abs() < 1e-6);

    // A loose ring of edges extruded up is a wall.
    let ring = nodes::mesh_circle(8, 1.0, false);
    let wall = nodes::extrude_edges(
        &ring,
        &true.into(),
        Some(&Field::vector(0.0, 1.0, 0.0)),
        0.5,
    );
    let w = mesh(&wall);
    assert_eq!(
        (w.positions.len(), w.faces_len(), w.loose_edges.len()),
        (16, 8, 0)
    );
    assert!((area(w) - 8.0 * 0.5 * 2.0 * (std::f32::consts::PI / 8.0).sin()).abs() < 1e-4);

    // Material index orders triangles into one group per material.
    let cube = nodes::set_material_index(
        &nodes::mesh_cube(Vector3::ONE),
        &Field::Normal.y().gt(0.5f32),
        &1.into(),
    );
    let bg = cube.to_buffer_geometry();
    let groups: Vec<_> = bg
        .groups
        .iter()
        .map(|g| (g.start, g.count, g.material_index))
        .collect();
    assert_eq!(groups, [(0, 30, 0), (30, 6, 1)]);
    assert!(bg.get_attribute("material_index").is_none());

    // A true median.
    let pts = nodes::points(
        4,
        &Field::combine(
            Field::binary(Binary::Power, Field::Index.mul(1.0f32), 3.0.into()),
            0.0.into(),
            0.0.into(),
        ),
        &0.1.into(),
    );
    let st = nodes::attribute_statistic(&pts, Domain::Point, &Field::Position.x(), &true.into());
    assert_eq!(st.median.x, 4.5);
}

#[test]
fn simulation_zones_step_frame_by_frame() {
    // A ball rising one unit a second, its age counted in the state.
    let src = r#"{
  "groups": {
    "Rise": {
      "nodes": [
        {"id": "up", "type": "CombineXYZ", "inputs": {"Y": {"group": "Delta Time"}}},
        {"id": "moved", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"}, "Offset": {"node": "up"}}},
        {"id": "age", "type": "Math", "inputs": {"Operation": "Add", "A": {"group": "Age"}, "B": 1}}
      ],
      "outputs": [{"name": "Geometry", "node": "moved"}, {"name": "Age", "node": "age"}]
    }
  },
  "nodes": [
    {"id": "ball", "type": "IcoSphere", "inputs": {"Radius": 0.5, "Subdivisions": 1}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Rise", "Geometry": {"node": "ball"}, "Age": 0}}
  ],
  "output": {"node": "sim"}
}"#;
    let tree = NodeTree::from_json(src).unwrap();
    let top = |g: &Geometry| {
        mesh(g)
            .positions
            .iter()
            .map(|p| p.y)
            .fold(f32::MIN, f32::max)
    };
    // Without a simulator: the start.
    assert!((top(&tree.evaluate().unwrap()) - 0.5).abs() < 1e-5);
    let mut sim = tree.simulator();
    for _ in 0..3 {
        sim.step(0.5).unwrap();
    }
    assert_eq!(sim.frame(), 3);
    assert!((top(&sim.current().unwrap()) - 2.0).abs() < 1e-5);
    // Looking does not step.
    assert!((top(&sim.current().unwrap()) - 2.0).abs() < 1e-5);
    sim.reset();
    assert!((top(&sim.step(0.25).unwrap()) - 0.75).abs() < 1e-5);
}

#[test]
fn for_each_element_runs_per_element() {
    // A cube on each of four points, each as big as its index plus one.
    let src = r#"{
  "groups": {
    "Box": {
      "nodes": [
        {"id": "size", "type": "Math", "inputs": {"Operation": "Add", "A": {"group": "Index"}, "B": 1}},
        {"id": "s", "type": "CombineXYZ", "inputs": {"X": {"node": "size"}, "Y": {"node": "size"}, "Z": {"node": "size"}}},
        {"id": "cube", "type": "MeshCube"},
        {"id": "inst", "type": "InstanceOnPoints", "inputs": {"Points": {"group": "Element"}, "Instance": {"node": "cube"}, "Scale": {"node": "s"}}},
        {"id": "real", "type": "RealizeInstances", "inputs": {"Geometry": {"node": "inst"}}}
      ],
      "outputs": [{"name": "Geometry", "node": "real"}]
    }
  },
  "nodes": [
    {"id": "line", "type": "MeshLine", "inputs": {"Count": 4, "Offset": [5, 0, 0]}},
    {"id": "each", "type": "ForEachElement", "inputs": {"Body": "Box", "Geometry": {"node": "line"}, "Domain": "Point"}}
  ],
  "output": {"node": "each"}
}"#;
    let tree = NodeTree::from_json(src).unwrap();
    let g = tree.evaluate().unwrap();
    let m = mesh(&g);
    assert_eq!(m.faces_len(), 24);
    // Volumes 1 + 8 + 27 + 64.
    assert!((volume(m) - 100.0).abs() < 1e-3, "volume {}", volume(m));
    // Ramp stops and curve points survive JSON.
    let ramp = r#"{"nodes": [{"id": "r", "type": "ColorRamp", "inputs": {"Stops": [[0, 1, 0, 0, 1], [1, 0, 0, 1, 1]]}},
                             {"id": "c", "type": "FloatCurve", "inputs": {"Points": [[0, 0], [1, 2]]}}], "output": {"node": "r"}}"#;
    let t = NodeTree::from_json(ramp).unwrap();
    assert_eq!(NodeTree::from_json(&t.to_json()).unwrap(), t);
    assert!(matches!(t.nodes[0].inputs["Stops"], Input::List(ref l) if l.len() == 2));
}

const TEST_FONT: &str = include_str!("../curves/shapes/testdata/helvetiker_subset.typeface.json");

fn corner_uvs(g: &Geometry) -> Vec<Vector3> {
    match mesh(g).corner_attributes.get("uv") {
        Some(Column::Vector(v)) => v.to_vec(),
        other => panic!("uv {other:?}"),
    }
}

#[test]
fn primitives_carry_uvs_through_edits() {
    for (wrapped, g) in [
        (false, nodes::mesh_cube(Vector3::ONE)),
        (true, nodes::uv_sphere(16, 8, 1.0)),
        (true, nodes::ico_sphere(1.0, 2)),
        (true, nodes::cylinder(12, 0.5, 2.0, true)),
        (true, nodes::cone(12, 0.0, 0.5, 1.0, true)),
    ] {
        let m = mesh(&g);
        let uv = corner_uvs(&g);
        assert_eq!(uv.len(), m.corner_verts.len());
        assert!(
            uv.iter()
                .all(|p| (-1e-5..=1.0 + 1e-5).contains(&p.y) && (-1e-5..=1.5).contains(&p.x)),
            "{uv:?}"
        );
        // No face of a wrapped map jumps across the seam: its u spans
        // under half a turn. (A box's faces each fill the square, as a
        // cap's disc does.)
        let normals = m.face_normals();
        for f in (0..m.faces_len()).filter(|&f| wrapped && normals[f].y.abs() < 0.999) {
            let us: Vec<f32> = m.corner_range(f).map(|c| uv[c].x).collect();
            let span = us.iter().cloned().fold(f32::MIN, f32::max)
                - us.iter().cloned().fold(f32::MAX, f32::min);
            assert!(span < 0.5, "face {f} spans {span}");
        }
        assert!(g.to_buffer_geometry().get_attribute("uv").is_some());
    }
    // Edits keep corner and point attributes in step with the mesh.
    let cube = nodes::store_named_attribute(
        &nodes::mesh_cube(Vector3::ONE),
        Domain::Point,
        "color",
        &Field::Position,
    );
    for g in [
        nodes::extrude_mesh(&cube, &Field::Index.lt(2i32), None, 0.5, false),
        nodes::extrude_mesh(&cube, &true.into(), None, 0.5, true),
        nodes::subdivision_surface(&cube, 2),
        nodes::subdivide_mesh(&cube, 1),
        nodes::triangulate(&cube),
        nodes::flip_faces(&cube, &true.into()),
    ] {
        let m = mesh(&g);
        assert_eq!(corner_uvs(&g).len(), m.corner_verts.len());
        assert_eq!(m.point_attributes["color"].len(), m.positions.len());
        g.to_buffer_geometry();
    }
    // An extruded point's colour is the colour of the point it came from.
    let tall = nodes::extrude_mesh(&cube, &Field::Normal.y().gt(0.5f32), None, 1.0, false);
    let tm = mesh(&tall);
    match &tm.point_attributes["color"] {
        Column::Vector(c) => {
            for i in 8..tm.positions.len() {
                let below = tm.positions[i] - Vector3::new(0.0, 1.0, 0.0);
                assert!(
                    c[i].distance_to(below) < 1e-5,
                    "point {i}: {:?} from {:?}",
                    c[i],
                    below
                );
            }
        }
        other => panic!("{other:?}"),
    }
    // Flipping twice gives the UVs back.
    let twice = nodes::flip_faces(&nodes::flip_faces(&cube, &true.into()), &true.into());
    assert_eq!(corner_uvs(&twice), corner_uvs(&cube));
}

#[test]
fn topology_inputs() {
    let cube = nodes::mesh_cube(Vector3::ONE);
    let ua = values_on(
        &Field::input(InputKind::EdgeAngleUnsigned),
        &cube,
        Domain::Edge,
    );
    assert!(ua
        .iter()
        .all(|a| (a.as_float() - std::f32::consts::FRAC_PI_2).abs() < 1e-5));
    let sa = values_on(
        &Field::input(InputKind::EdgeAngleSigned),
        &cube,
        Domain::Edge,
    );
    assert!(sa.iter().all(|a| a.as_float() > 0.0), "a cube is convex");
    // An edge input read per point, which used to recurse forever.
    let per_point = values_on(
        &Field::input(InputKind::EdgeAngleUnsigned),
        &cube,
        Domain::Point,
    );
    assert_eq!(per_point.len(), 8);
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let faces = values_on(&Field::input(InputKind::EdgeFaceCount), &grid, Domain::Edge);
    assert_eq!(faces.iter().filter(|v| v.as_int() == 1).count(), 8);
    assert_eq!(
        values_on(
            &Field::input(InputKind::FaceVertexCount),
            &grid,
            Domain::Face
        )[0]
        .as_int(),
        4
    );
    assert_eq!(
        values_on(
            &Field::input(InputKind::FaceNeighborCount),
            &grid,
            Domain::Face
        )[0]
        .as_int(),
        2
    );
    let vf = values_on(
        &Field::input(InputKind::VertexFaceCount),
        &cube,
        Domain::Point,
    );
    assert!(vf.iter().all(|v| v.as_int() == 3));
    let ve = values_on(
        &Field::input(InputKind::VertexEdgeCount),
        &grid,
        Domain::Point,
    );
    assert_eq!(ve[4].as_int(), 4);
    // A bent quad is not planar.
    let mut bent = nodes::mesh_grid(1.0, 1.0, 2, 2);
    bent.mesh.as_mut().unwrap().positions[0].y = 0.3;
    let p = values_on(&Field::input(InputKind::FacePlanarity), &bent, Domain::Face)[0].as_float();
    assert!(p > 0.05, "{p}");
}

#[test]
fn volumes_from_points_meshes_and_fields() {
    // One point of radius 0.5, meshed: a closed sphere-ish surface.
    let one = nodes::points(1, &Field::vector(0.0, 0.0, 0.0), &0.5.into());
    let vol = nodes::points_to_volume(&one, 0.05, &Field::attribute("radius")).unwrap();
    let surface = nodes::volume_to_mesh(&vol, 0.5);
    let v = volume(mesh(&surface));
    let sphere = 4.0 / 3.0 * std::f32::consts::PI * 0.125;
    assert!(
        (v - sphere).abs() / sphere < 0.1,
        "volume {v}, sphere {sphere}"
    );
    // Closed: every edge has two faces.
    let ec = values_on(
        &Field::input(InputKind::EdgeFaceCount),
        &surface,
        Domain::Edge,
    );
    assert!(ec.iter().all(|c| c.as_int() == 2), "an open edge");

    // A unit cube to a volume and back holds about a unit.
    let cube = nodes::mesh_cube(Vector3::ONE);
    let filled = nodes::mesh_to_volume(&cube, 0.05).unwrap();
    let back = volume(mesh(&nodes::volume_to_mesh(&filled, 0.5)));
    assert!((back - 1.0).abs() < 0.1, "cube back {back}");
    let inside = Field::sample_volume(&filled, Field::Position);
    let probe = nodes::points(
        2,
        &Field::combine(Field::Index.mul(2.0f32), 0.0.into(), 0.0.into()),
        &0.1.into(),
    );
    let d: Vec<f32> = values_on(&inside, &probe, Domain::Point)
        .iter()
        .map(|v| v.as_float())
        .collect();
    assert!((d[0] - 1.0).abs() < 1e-5 && d[1] == 0.0, "{d:?}");

    // A field on a grid: a ball by distance.
    let ball = nodes::volume_cube(
        &Field::unary(Unary::Length, Field::Position).lt(0.6f32),
        Vector3::ONE * -1.0,
        Vector3::ONE,
        40,
    )
    .unwrap();
    let vv = volume(mesh(&nodes::volume_to_mesh(&ball, 0.5)));
    let want = 4.0 / 3.0 * std::f32::consts::PI * 0.216;
    assert!((vv - want).abs() / want < 0.1, "{vv} vs {want}");
    // Points in it: about density × volume.
    // ~1,800 expected: σ ≈ 2.4%, so 10% is past 4σ.
    let pts = nodes::distribute_points_in_volume(&ball, 2000.0, 3, 0.5);
    let n = pts.points.as_ref().unwrap().positions.len() as f32;
    assert!(
        (n - 2000.0 * want).abs() / (2000.0 * want) < 0.1,
        "{n} points"
    );
    assert!(pts
        .points
        .as_ref()
        .unwrap()
        .positions
        .iter()
        .all(|p| p.length() < 0.7));

    // Joined volumes unite; a grid too fine is an error, not an abort.
    let two = nodes::join(&[
        vol.clone(),
        nodes::transform(
            &vol,
            Vector3::new(2.0, 0.0, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
    ]);
    let both = volume(mesh(&nodes::volume_to_mesh(&two, 0.5)));
    assert!((both - 2.0 * v).abs() / (2.0 * v) < 0.1, "{both}");
    assert!(nodes::points_to_volume(&one, 1e-5, &0.5.into()).is_err());
}

#[test]
fn curve_types_evaluate() {
    // A Bézier segment: two control points, its halfway point ¾ up.
    let b = nodes::bezier_segment(
        8,
        Vector3::ZERO,
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    assert_eq!(curve(&b).positions.len(), 2);
    let e = curve(&b).evaluated();
    assert_eq!(e.positions.len(), 9);
    assert!(e.positions[4].distance_to(Vector3::new(0.5, 0.75, 0.0)) < 1e-6);

    // A square made Bézier passes through its corners and bulges out;
    // Catmull–Rom passes through them too; a clamped NURBS only through
    // its ends.
    let open = nodes::resample_curve(
        &nodes::curve_line(Vector3::ZERO, Vector3::new(3.0, 0.0, 0.0)),
        4,
    );
    let zig = nodes::set_position(
        &open,
        &Field::binary(Binary::Modulo, Field::Index, 2.into()).gt(0.5f32),
        None,
        &Field::vector(0.0, 1.0, 0.0),
    );
    for kind in [CurveType::Bezier, CurveType::CatmullRom] {
        let c = nodes::set_spline_type(&zig, &true.into(), kind);
        let e = curve(&nodes::set_spline_resolution(&c, &true.into(), &4.into())).evaluated();
        assert_eq!(e.positions.len(), 3 * 4 + 1, "{kind:?}");
        for k in 0..4 {
            assert!(
                e.positions[k * 4].distance_to(curve(&zig).positions[k]) < 1e-5,
                "{kind:?} misses point {k}"
            );
        }
    }
    let nurbs = curve(&nodes::set_spline_type(
        &zig,
        &true.into(),
        CurveType::Nurbs,
    ))
    .evaluated();
    assert!(nurbs.positions[0].distance_to(Vector3::ZERO) < 1e-5);
    assert!(
        nurbs
            .positions
            .last()
            .unwrap()
            .distance_to(Vector3::new(3.0, 1.0, 0.0))
            < 1e-4,
        "{:?}",
        nurbs.positions.last()
    );
    // Between its ends a B-spline does not reach its control points: it
    // falls short of the first raised one.
    let near = nurbs
        .positions
        .iter()
        .map(|p| p.distance_to(Vector3::new(1.0, 1.0, 0.0)))
        .fold(f32::MAX, f32::min);
    assert!(near > 0.1, "{near}");
    // Curve consumers see the evaluated shape.
    let bez = nodes::set_spline_type(&zig, &true.into(), CurveType::Bezier);
    assert!(nodes::curve_length(&bez) > nodes::curve_length(&zig) * 0.9);
    let tube = nodes::curve_to_mesh(&bez, Some(&nodes::curve_circle(6, 0.05)), false);
    assert_eq!(mesh(&tube).positions.len(), (3 * 12 + 1) * 6);

    // Handles move with their points and with transforms.
    let moved = nodes::set_position(&b, &true.into(), None, &Field::vector(0.0, 0.0, 2.0));
    match curve(&moved).point_attributes.get("handle_right") {
        Some(Column::Vector(h)) => assert_eq!(h[0], Vector3::new(0.0, 1.0, 2.0)),
        other => panic!("{other:?}"),
    }
    let up = nodes::transform(&b, Vector3::new(0.0, 5.0, 0.0), Vector3::ZERO, Vector3::ONE);
    assert!(curve(&up).evaluated().positions[4].distance_to(Vector3::new(0.5, 5.75, 0.0)) < 1e-5);
    // Reversed, the shape is the same, backwards.
    let rev = curve(&nodes::reverse_curve(&b, &true.into())).evaluated();
    assert!(rev.positions[4].distance_to(Vector3::new(0.5, 0.75, 0.0)) < 1e-5);
    assert_eq!(rev.positions[0], Vector3::new(1.0, 0.0, 0.0));
    // Set Handle Positions: the right handle of the start raised.
    let higher = nodes::set_handle_positions(
        &b,
        &Field::Index.lt(1i32),
        HandleSide::Right,
        None,
        &Field::vector(0.0, 1.0, 0.0),
    );
    assert!(curve(&higher).evaluated().positions[4].y > 0.75);
    // Cyclic: a closed curve.
    let ring = nodes::set_spline_cyclic(&open, &true.into(), &true.into());
    assert!(curve(&ring).cyclic[0]);
}

#[test]
fn text_holes_and_instances() {
    // Two nested squares filled: a frame of area 4 − 1.
    let outer = nodes::curve_quadrilateral(2.0, 2.0);
    let inner = nodes::curve_quadrilateral(1.0, 1.0);
    let frame = nodes::fill_curve(&nodes::join(&[outer, inner]));
    assert!(
        (area(mesh(&frame)) - 3.0).abs() < 1e-5,
        "area {}",
        area(mesh(&frame))
    );
    assert!(mesh(&frame).face_normals().iter().all(|n| n.y > 0.99));

    // Text: "Ago" has a counter in each letter.
    let font = crate::loaders::typeface::Font::parse(TEST_FONT).unwrap();
    let text = nodes::string_to_curves(&font, "Ago", 1.0, 6);
    let c = curve(&text);
    assert!(c.curves_len() >= 6, "{} curves", c.curves_len());
    assert!(c.positions.iter().all(|p| p.z == 0.0));
    let filled = nodes::fill_curve(&text);
    let outlines_only: f32 = (0..c.curves_len())
        .map(|k| {
            area(mesh(&nodes::fill_curve(&Geometry::from_curves(
                Curves::single(c.points(k).map(|i| c.positions[i]).collect(), true),
            ))))
        })
        .fold(0.0, f32::max);
    assert!(area(mesh(&filled)) > 0.0 && area(mesh(&filled)) < outlines_only * 3.0);
    assert!(
        mesh(&filled).face_normals().iter().all(|n| n.z > 0.99),
        "text faces the viewer"
    );
    // From a tree with the font in its JSON.
    let src = format!(
        r#"{{"fonts": {{"Helvetiker": {TEST_FONT}}}, "nodes": [{{"id": "t", "type": "StringToCurves", "inputs": {{"String": "Ago", "Size": 2, "Resolution": 6}}}}, {{"id": "f", "type": "FillCurve", "inputs": {{"Curve": {{"node": "t"}}}}}}], "output": {{"node": "f"}}}}"#
    );
    // String to Curves gives a character per instance; filled in place,
    // realised to measure.
    let g = nodes::realize_instances(&NodeTree::from_json(&src).unwrap().evaluate().unwrap());
    assert!((area(mesh(&g)) - 4.0 * area(mesh(&filled))).abs() < 1e-3);

    // Geometry to Instance, then each point picks one by index.
    let pool =
        nodes::geometry_to_instance(&[nodes::mesh_cube(Vector3::ONE), nodes::ico_sphere(0.5, 1)]);
    let pts = nodes::points(
        4,
        &Field::combine(Field::Index.mul(3.0f32), 0.0.into(), 0.0.into()),
        &0.1.into(),
    );
    let placed = nodes::instance_on_points_pick(
        &pts,
        &true.into(),
        &pool,
        &Field::Index,
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let inst = placed.instances.as_ref().unwrap();
    assert_eq!(inst.reference_index, [0, 1, 0, 1]);
    let real = nodes::realize_instances(&placed);
    assert_eq!(mesh(&real).faces_len(), 2 * 6 + 2 * 80);

    // Realising carries curves and points too, not only meshes.
    let curvy = nodes::instance_on_points(
        &pts,
        &true.into(),
        &nodes::curve_circle(8, 0.2),
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let r = nodes::realize_instances(&curvy);
    assert_eq!(curve(&r).curves_len(), 4);
    assert!((curve(&r).positions[8].x - 3.2).abs() < 1e-5);
}

#[test]
fn sparse_volumes_store_what_they_hold() {
    // Two balls 100 units apart: two clusters of blocks, nothing between.
    let pts = nodes::points(
        2,
        &Field::combine(Field::Index.mul(100.0f32), 0.0.into(), 0.0.into()),
        &0.3.into(),
    );
    let g = nodes::points_to_volume(&pts, 0.05, &Field::attribute("radius")).unwrap();
    let v = g.volume.as_ref().unwrap();
    let dense_box = (100.6f32 / 0.05) * (0.7 / 0.05) * (0.7 / 0.05);
    assert!(v.blocks.len() < 200, "{} blocks", v.blocks.len());
    assert!((v.active_count() as f32) < dense_box / 100.0);
    // Reads anywhere, 0 between.
    assert!(
        v.sample(Vector3::new(100.0, 0.0, 0.0)) > 0.9
            && v.sample(Vector3::new(50.0, 0.0, 0.0)) == 0.0
    );
    // Negative indices are as good as positive ones.
    let neg = nodes::points_to_volume(
        &nodes::points(1, &Field::vector(-7.3, -2.0, -9.9), &0.2.into()),
        0.05,
        &0.2.into(),
    )
    .unwrap();
    assert!(
        neg.volume
            .as_ref()
            .unwrap()
            .sample(Vector3::new(-7.3, -2.0, -9.9))
            > 0.9
    );
    // Union on one lattice merges blocks; meshing finds both balls.
    let both = nodes::join(&[g.clone(), neg]);
    let m = nodes::volume_to_mesh(&both, 0.5);
    let islands = values_on(&Field::input(InputKind::MeshIsland), &m, Domain::Point);
    assert_eq!(islands.iter().map(|v| v.as_int()).max(), Some(2));
    // A dense copy of the active region, for a 3D texture.
    let (data, dims, lo, hi) = v.to_dense(64).unwrap();
    assert!(dims.iter().all(|&d| d <= 64) && data.len() == dims[0] * dims[1] * dims[2]);
    assert!(lo.x < 0.0 && hi.x > 100.0);
}

#[cfg(feature = "render")]
#[test]
fn volumes_become_ray_marched_meshes() {
    let ball = nodes::volume_cube(
        &Field::unary(Unary::Length, Field::Position).lt(0.5f32),
        Vector3::ONE * -1.0,
        Vector3::ONE,
        32,
    )
    .unwrap();
    let mesh = ball.volume_mesh(&VolumeLook::default()).expect("a mesh");
    // A box around the ball's voxels.
    let pos = &mesh.geometry.get_attribute("position").unwrap().array;
    let xmax = pos.chunks(3).map(|p| p[0]).fold(f32::MIN, f32::max);
    assert!((xmax - 0.5).abs() < 0.1, "{xmax}");
    match &*mesh.material {
        crate::materials::Material::Shader(m) => {
            assert_eq!(m.volume_maps.len(), 1);
            assert!(m.transparent && m.side == 1);
            // Valid against the renderer's preamble, with storage buffers
            // and in WebGL2's shape without.
            m.validate(true).expect("valid WGSL");
            m.validate(false).expect("valid WGSL for WebGL2");
        }
        other => panic!("{other:?}"),
    }
    assert!(Geometry::default()
        .volume_mesh(&VolumeLook::default())
        .is_none());
}

/// Per triangle, the UV edge lengths over the 3D ones: conformal and
/// area-scaled, a flat piece keeps them all one.
fn uv_stretch(g: &Geometry, uv: &[Vector3]) -> (f32, f32) {
    let m = mesh(g);
    let mut lo = f32::MAX;
    let mut hi = f32::MIN;
    for t in m.triangle_corners() {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let d3 = m.positions[m.corner_verts[a] as usize]
                .distance_to(m.positions[m.corner_verts[b] as usize]);
            let d2 = uv[a].distance_to(uv[b]);
            lo = lo.min(d2 / d3);
            hi = hi.max(d2 / d3);
        }
    }
    (lo, hi)
}

fn uvs_of(g: &Geometry, f: &Field) -> Vec<Vector3> {
    values_on(f, g, Domain::Corner)
        .iter()
        .map(|v| v.as_vector())
        .collect()
}

#[test]
fn uv_unwrap_flattens_and_packs() {
    // A flat grid unwraps without stretch: every edge scaled alike.
    let grid = nodes::mesh_grid(2.0, 1.0, 9, 5);
    let uv = uvs_of(&grid, &Field::uv_unwrap(true.into(), false.into(), 0.0));
    let (lo, hi) = uv_stretch(&grid, &uv);
    assert!(hi / lo < 1.0001, "stretch {lo}..{hi}");
    assert!(uv
        .iter()
        .all(|p| (-1e-5..=1.0 + 1e-5).contains(&p.x) && (-1e-5..=1.0 + 1e-5).contains(&p.y)));

    // A cube cut on every edge: six square islands, none overlapping.
    let cube = nodes::mesh_cube(Vector3::ONE);
    let uv = uvs_of(&cube, &Field::uv_unwrap(true.into(), true.into(), 0.01));
    let (lo, hi) = uv_stretch(&cube, &uv);
    assert!(hi / lo < 1.0001, "{lo}..{hi}");
    let m = mesh(&cube);
    let boxes: Vec<[f32; 4]> = (0..6)
        .map(|f| {
            m.corner_range(f)
                .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, c| {
                    [
                        b[0].min(uv[c].x),
                        b[1].min(uv[c].y),
                        b[2].max(uv[c].x),
                        b[3].max(uv[c].y),
                    ]
                })
        })
        .collect();
    for a in 0..6 {
        for b in a + 1..6 {
            let (p, q) = (boxes[a], boxes[b]);
            let overlap = (p[2].min(q[2]) - p[0].max(q[0])).max(0.0)
                * (p[3].min(q[3]) - p[1].max(q[1])).max(0.0);
            assert!(overlap < 1e-6, "islands {a} and {b} overlap");
        }
    }

    // A UV sphere cut from pole to pole along one meridian: one island, no
    // triangle turned over, and little stretch away from the poles.
    let sphere = nodes::uv_sphere(24, 12, 1.0);
    let seam = Field::binary(
        Binary::And,
        Field::unary(Unary::Abs, Field::Position.z()).lt(1e-4f32),
        Field::Position.x().gt(-1e-4f32),
    );
    let uv = uvs_of(&sphere, &Field::uv_unwrap(true.into(), seam, 0.0));
    let sm = mesh(&sphere);
    let mut flipped = 0;
    for t in sm.triangle_corners() {
        let (a, b, c) = (uv[t[0]], uv[t[1]], uv[t[2]]);
        if (b - a).cross(c - a).z < -1e-9 {
            flipped += 1;
        }
    }
    assert_eq!(flipped, 0);

    // Pack UV Islands spreads overlapping islands apart.
    let stacked =
        nodes::store_named_attribute(&cube, Domain::Corner, "uv", &Field::attribute("uv"));
    let packed = uvs_of(
        &stacked,
        &Field::pack_uv_islands(Field::attribute("uv"), true.into(), 0.02, true),
    );
    let centres: Vec<Vector3> = (0..6)
        .map(|f| m.corner_range(f).fold(Vector3::ZERO, |a, c| a + packed[c]) * 0.25)
        .collect();
    for a in 0..6 {
        for b in a + 1..6 {
            assert!(
                centres[a].distance_to(centres[b]) > 0.1,
                "{a} and {b} still stacked"
            );
        }
    }
}

#[test]
fn bezier_handle_types() {
    let line = nodes::resample_curve(
        &nodes::curve_line(Vector3::ZERO, Vector3::new(3.0, 0.0, 0.0)),
        4,
    );
    let bez = nodes::set_spline_type(&line, &true.into(), CurveType::Bezier);
    let handle = |g: &Geometry, name: &str, i: usize| match curve(g).point_attributes.get(name) {
        Some(Column::Vector(v)) => v[i],
        other => panic!("{other:?}"),
    };
    // Auto handles follow a moved point: lift point 1, its handles tilt.
    let lifted = nodes::set_position(
        &bez,
        &Field::compare(Compare::Equal, Field::Index, 1.into()),
        None,
        &Field::vector(0.0, 1.0, 0.0),
    );
    let (l, r) = (
        handle(&lifted, "handle_left", 2),
        handle(&lifted, "handle_right", 2),
    );
    assert!(
        l.y > 0.01 && (r - l).cross(Vector3::new(1.0, 0.0, 0.0)).length() > 0.01,
        "point 2's handles follow: {l:?} {r:?}"
    );
    // Vector handles point straight at the neighbours.
    let vec = nodes::set_handle_type(&lifted, &true.into(), HandleSide::Both, HandleType::Vector);
    let p1 = curve(&vec).positions[1];
    let toward = handle(&vec, "handle_right", 1) - p1;
    let next = curve(&vec).positions[2] - p1;
    assert!(
        toward.cross(next).length() < 1e-5 && (toward.length() - next.length() / 3.0).abs() < 1e-5
    );
    // Moving an Auto handle makes it Align, and its partner turns opposite.
    let moved = nodes::set_handle_positions(
        &bez,
        &Field::compare(Compare::Equal, Field::Index, 1.into()),
        HandleSide::Right,
        None,
        &Field::vector(0.0, 0.5, 0.0),
    );
    let p = curve(&moved).positions[1];
    let (l, r) = (
        handle(&moved, "handle_left", 1) - p,
        handle(&moved, "handle_right", 1) - p,
    );
    assert!(
        (l.normalize() + r.normalize()).length() < 1e-5,
        "left {l:?} right {r:?}"
    );
    let sel = values_on(
        &nodes::handle_type_selection(HandleType::Align, HandleSide::Right),
        &moved,
        Domain::Point,
    );
    assert_eq!(
        sel.iter().map(|v| v.as_bool()).collect::<Vec<_>>(),
        [false, true, false, false]
    );
    // Free handles stay put when points move.
    let free = nodes::set_handle_type(&bez, &true.into(), HandleSide::Both, HandleType::Free);
    let before = handle(&free, "handle_left", 2);
    let shifted = nodes::set_position(
        &free,
        &Field::compare(Compare::Equal, Field::Index, 1.into()),
        None,
        &Field::vector(0.0, 1.0, 0.0),
    );
    assert_eq!(handle(&shifted, "handle_left", 2), before);
}

#[test]
fn text_as_instances() {
    let font = crate::loaders::typeface::Font::parse(TEST_FONT).unwrap();
    // Five characters, three glyphs; and two characters the font lacks
    // share its "?".
    let t = nodes::string_to_curve_instances(&font, "AgA\ngo", &nodes::TextLayout::default());
    let inst = t.instances.as_ref().unwrap();
    assert_eq!((inst.len(), inst.references.len()), (5, 3));
    let missing = nodes::string_to_curve_instances(&font, "xyA", &nodes::TextLayout::default());
    assert_eq!(missing.instances.as_ref().unwrap().references.len(), 2);
    assert_eq!(
        inst.attributes.get("line"),
        Some(&Column::Int(vec![0, 0, 0, 1, 1].into()))
    );
    // The second line is below the first.
    let y = |i: usize| inst.transforms[i].decompose().0.y;
    assert!(y(3) < y(0) - 0.5);
    // Centred lines sit about x = 0.
    let centred = nodes::string_to_curve_instances(
        &font,
        "Ago",
        &nodes::TextLayout {
            align: 0.0,
            ..Default::default()
        },
    );
    let ci = centred.instances.as_ref().unwrap();
    let first = ci.transforms[0].decompose().0.x;
    assert!(first < 0.0, "{first}");
    // Filling acts on each glyph in place: still instances, each a mesh.
    let filled = nodes::on_instances(&t, &nodes::fill_curve);
    let fi = filled.instances.as_ref().unwrap();
    assert!(fi.references.iter().all(|r| r.mesh.is_some()));
    let real = nodes::realize_instances(&filled);
    assert!(area(mesh(&real)) > 0.0);
    // Pivot points: bottom left of each glyph by default, inside its box.
    match inst.attributes.get("pivot_point") {
        Some(Column::Vector(p)) => assert!(p[1].x >= inst.transforms[1].decompose().0.x - 1e-4),
        other => panic!("{other:?}"),
    }
}

/// A geometry with every component and attribute kind in it.
fn everything() -> Geometry {
    let cube = nodes::store_named_attribute(
        &nodes::mesh_cube(Vector3::ONE),
        Domain::Point,
        "color",
        &Field::Position,
    );
    let cube = nodes::store_named_attribute(&cube, Domain::Face, "flag", &Field::Index.gt(2i32));
    let cube = nodes::set_material_index(&cube, &true.into(), &Field::Index);
    let pts = nodes::points(3, &Field::random_vector(-1.0, 1.0, 1), &0.1.into());
    let bez = nodes::set_spline_type(
        &nodes::curve_circle(5, 1.0),
        &true.into(),
        CurveType::Bezier,
    );
    let inst = nodes::instance_on_points(
        &pts,
        &true.into(),
        &nodes::instance_on_points(
            &pts,
            &true.into(),
            &cube,
            &Field::vector(0.0, 0.0, 0.0),
            &Field::vector(1.0, 1.0, 1.0),
        ),
        &Field::random_vector(0.0, 3.0, 2),
        &Field::vector(1.0, 2.0, 1.0),
    );
    let vol = nodes::points_to_volume(&pts, 0.1, &0.3.into()).unwrap();
    nodes::join(&[cube, pts, bez, inst, vol])
}

#[test]
fn bakes_round_trip_and_freeze() {
    let g = everything();
    let bytes = bake::encode(&g);
    assert_eq!(bake::decode(&bytes).unwrap(), g);
    // Damaged bytes are errors, never panics.
    for cut in (0..bytes.len()).step_by(97) {
        assert!(bake::decode(&bytes[..cut]).is_err());
    }
    let mut flipped = bytes.clone();
    for k in (8..flipped.len()).step_by(131) {
        flipped[k] ^= 0xa5;
        let _ = bake::decode(&flipped);
    }

    // A Bake node frozen: the nodes before it can go, it still gives its
    // geometry.
    let src = r#"{"nodes": [
        {"id": "ball", "type": "IcoSphere", "inputs": {"Subdivisions": 3}},
        {"id": "lumpy", "type": "SetPosition", "inputs": {"Geometry": {"node": "ball"}, "Offset": {"node": "n"}}},
        {"id": "n", "type": "Normal"},
        {"id": "baked", "type": "Bake", "inputs": {"Geometry": {"node": "lumpy"}}},
        {"id": "out", "type": "Transform", "inputs": {"Geometry": {"node": "baked"}, "Translation": [0, 3, 0]}}
    ], "output": {"node": "out"}}"#;
    let mut tree = NodeTree::from_json(src).unwrap();
    let live = tree.evaluate().unwrap();
    tree.bake_all().unwrap();
    tree.nodes.retain(|n| n.id == "baked" || n.id == "out");
    assert_eq!(tree.evaluate().unwrap(), live);
    // Through bytes and files.
    let bytes = tree.bake_bytes("baked").unwrap();
    let mut fresh = NodeTree::from_json(src).unwrap();
    fresh.load_bake_bytes("baked", &bytes).unwrap();
    assert_eq!(fresh.evaluate().unwrap(), live);
    let dir = std::env::temp_dir().join(format!("threers-bake-{}", std::process::id()));
    tree.save_bakes(&dir).unwrap();
    let mut again = NodeTree::from_json(src).unwrap();
    again.load_bakes(&dir).unwrap();
    assert_eq!(again.evaluate().unwrap(), live);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        NodeTree::from_json(src).unwrap().bake("ball").is_err(),
        "only Bake nodes bake"
    );
    tree.clear_bake("baked");
    assert!(
        tree.evaluate().is_err(),
        "unbaked, its missing input is an error"
    );
}

#[test]
fn simulations_bake_to_frames() {
    let src = r#"{
  "groups": {"Rise": {"nodes": [
    {"id": "up", "type": "CombineXYZ", "inputs": {"Y": {"group": "Delta Time"}}},
    {"id": "moved", "type": "SetPosition", "inputs": {"Geometry": {"group": "Geometry"}, "Offset": {"node": "up"}}}
  ], "outputs": [{"name": "Geometry", "node": "moved"}]}},
  "nodes": [
    {"id": "ball", "type": "IcoSphere", "inputs": {"Radius": 0.5, "Subdivisions": 1}},
    {"id": "sim", "type": "Simulation", "inputs": {"Body": "Rise", "Geometry": {"node": "ball"}}}
  ],
  "output": {"node": "sim"}
}"#;
    let mut sim = NodeTree::from_json(src).unwrap().simulator();
    let frames = sim.bake(10, 0.1).unwrap();
    assert_eq!(frames.frames.len(), 10);
    let top = |g: &Geometry| {
        mesh(g)
            .positions
            .iter()
            .map(|p| p.y)
            .fold(f32::MIN, f32::max)
    };
    assert!((top(frames.frame(4).unwrap()) - 1.0).abs() < 1e-5);
    assert!((top(frames.at_time(0.95).unwrap()) - 1.5).abs() < 1e-5);
    assert_eq!(frames.frame(99), frames.frame(9), "held at the end");
    let back = BakedFrames::decode(&frames.encode()).unwrap();
    assert_eq!(back, frames);
}

fn floats_on(f: &Field, g: &Geometry, d: Domain) -> Vec<f32> {
    values_on(f, g, d).iter().map(|v| v.as_float()).collect()
}

fn closed(g: &Geometry) -> bool {
    values_on(&Field::input(InputKind::EdgeFaceCount), g, Domain::Edge)
        .iter()
        .all(|c| c.as_int() == 2)
}

#[test]
fn formulas_parse_and_evaluate() {
    let line = nodes::points(
        4,
        &Field::combine(
            Field::Index.mul(1.0f32),
            Field::Index.mul(2.0f32),
            0.0.into(),
        ),
        &0.1.into(),
    );
    let line = nodes::store_named_attribute(&line, Domain::Point, "h", &Field::Index.mul(10.0f32));
    let eval = |src: &str| floats_on(&Field::formula(src).unwrap(), &line, Domain::Point);
    assert_eq!(eval("1 + 2 * 3 - 4 / 2"), [5.0; 4]);
    assert_eq!(eval("2 ^ 3 ^ 1"), [8.0; 4]);
    assert_eq!(eval("-x + y"), [0.0, 1.0, 2.0, 3.0]);
    assert_eq!(eval("i % 2 == 0 ? 1 : 0.25"), [1.0, 0.25, 1.0, 0.25]);
    assert_eq!(eval("@h + max(x, 2)"), [2.0, 12.0, 22.0, 33.0]);
    assert_eq!(eval("vec(x, y, 0).y"), [0.0, 2.0, 4.0, 6.0]);
    assert_eq!(eval("clamp(x, 1, 2)"), [1.0, 1.0, 2.0, 2.0]);
    assert_eq!(eval("step(1.5, x)"), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(eval("smoothstep(0, 2, x)"), [0.0, 0.5, 1.0, 1.0]);
    assert_eq!(eval("x > 0 && x < 3"), [0.0, 1.0, 1.0, 0.0]);
    let v = values_on(
        &Field::formula("normalize(vec(3, 0, 4)) * 5").unwrap(),
        &line,
        Domain::Point,
    );
    assert_eq!(v[0].as_vector(), Vector3::new(3.0, 0.0, 4.0));
    assert!((eval("sin(pi / 2) + degrees(radians(30))")[0] - 31.0).abs() < 1e-4);
    // Errors say where.
    for (bad, frag) in [
        ("1 +", "ends early"),
        ("foo(1)", "unknown function"),
        ("sin(1, 2)", "takes 1"),
        ("1 $ 2", "unexpected"),
        ("P.w", "expected x, y or z"),
    ] {
        let e = Field::formula(bad).unwrap_err();
        assert!(e.contains(frag), "{bad:?}: {e}");
    }
}

#[test]
fn deformers_shape_geometry() {
    // A column 2 tall from y = 0, finely cut so it can bend.
    let column = nodes::transform(
        &nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::new(0.1, 2.0, 0.1)), 4),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::ZERO,
        Vector3::ONE,
    );
    let top = |g: &Geometry| {
        mesh(g)
            .positions
            .iter()
            .copied()
            .max_by(|a, b| a.y.partial_cmp(&b.y).unwrap())
            .unwrap()
    };
    // Bent a quarter turn: its top end on the arc of radius 2/(π/2).
    let bent = nodes::bend(&column, Axis::Y, std::f32::consts::FRAC_PI_2, &1.0.into());
    let r = 2.0 / std::f32::consts::FRAC_PI_2;
    let far = mesh(&bent)
        .positions
        .iter()
        .map(|p| p.x)
        .fold(f32::MIN, f32::max);
    assert!((far - r).abs() < 0.1, "bent out to {far}, radius {r}");
    // Factor 0: untouched.
    assert_eq!(nodes::bend(&column, Axis::Y, 1.0, &0.0.into()), column);

    // Twisted a quarter turn: the top corners turned 90° about Y.
    let slab = nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::new(1.0, 2.0, 0.2)), 3);
    let twisted = nodes::twist(&slab, Axis::Y, std::f32::consts::FRAC_PI_2, &1.0.into());
    let corner = mesh(&twisted)
        .positions
        .iter()
        .copied()
        .filter(|p| p.y > 0.99)
        .map(|p| p.z.abs())
        .fold(0.0f32, f32::max);
    assert!((corner - 0.5).abs() < 0.01, "top corner z {corner}");

    // Tapered to a point; bulged at the middle only.
    let tapered = nodes::taper(&slab, Axis::Y, -1.0, &1.0.into());
    assert!(top(&tapered).x.abs() < 1e-5);
    let bulged = nodes::bulge(&slab, Axis::Y, 1.0, &1.0.into());
    let mid = mesh(&bulged)
        .positions
        .iter()
        .filter(|p| p.y.abs() < 0.01)
        .map(|p| p.x.abs())
        .fold(0.0f32, f32::max);
    assert!((mid - 1.0).abs() < 1e-4, "middle {mid}");
    let end = mesh(&bulged)
        .positions
        .iter()
        .filter(|p| p.y > 0.99)
        .map(|p| p.x.abs())
        .fold(0.0f32, f32::max);
    assert!((end - 0.5).abs() < 1e-4);
    // Sheared: the top moved over by the amount, the bottom not.
    let sheared = nodes::shear(&slab, Axis::Y, 0.7, &1.0.into());
    let tx = mesh(&sheared)
        .positions
        .iter()
        .filter(|p| p.y > 0.99)
        .map(|p| p.x)
        .fold(f32::MIN, f32::max);
    assert!((tx - 1.2).abs() < 1e-4);

    // A wave lifts a flat grid by at most its amplitude.
    let grid = nodes::mesh_grid(4.0, 4.0, 40, 40);
    let waved = nodes::wave(
        &grid,
        Vector3::UP,
        0.2,
        1.0,
        0.0,
        true,
        Vector3::ZERO,
        &1.0.into(),
    );
    let h = mesh(&waved)
        .positions
        .iter()
        .map(|p| p.y.abs())
        .fold(0.0f32, f32::max);
    assert!(h <= 0.2 + 1e-5 && h > 0.19, "{h}");
    // Spherify: a subdivided cube's points all at one distance.
    let ball = nodes::spherify(
        &nodes::subdivide_mesh(&nodes::mesh_cube(Vector3::ONE), 2),
        &1.0.into(),
    );
    let d: Vec<f32> = mesh(&ball).positions.iter().map(|p| p.length()).collect();
    assert!(d.iter().all(|x| (x - d[0]).abs() < 1e-4));
    // A lattice left still changes nothing; moved bodily, moves it.
    let still = nodes::lattice(&slab, [3, 3, 3], &Field::vector(0.0, 0.0, 0.0), &1.0.into());
    for (a, b) in mesh(&still).positions.iter().zip(&mesh(&slab).positions) {
        assert!(a.distance_to(*b) < 1e-5);
    }
    let lifted = nodes::lattice(&slab, [3, 4, 2], &Field::vector(0.0, 1.0, 0.0), &1.0.into());
    assert!((mesh(&lifted).positions[0].y - mesh(&slab).positions[0].y - 1.0).abs() < 1e-4);
    // Smoothing a noisy grid flattens it.
    let noisy = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), Field::random_float(-0.1, 0.1, 3), 0.0.into()),
    );
    let spread = |g: &Geometry| mesh(g).positions.iter().map(|p| p.y * p.y).sum::<f32>();
    assert!(spread(&nodes::smooth(&noisy, 10, 0.5, &1.0.into())) < spread(&noisy) * 0.2);
    // Displaced out along normals: a sphere grows.
    let s = nodes::ico_sphere(1.0, 2);
    let grown = nodes::displace(&s, &1.0.into(), 0.25, None);
    assert!(mesh(&grown)
        .positions
        .iter()
        .all(|p| (p.length() - 1.25).abs() < 0.02));
    // Exploded: faces apart; factor 0 leaves them where they were.
    let blown = nodes::explode(&nodes::mesh_cube(Vector3::ONE), 0.5, 0.0, 1, &1.0.into());
    assert_eq!(mesh(&blown).positions.len(), 24);
    assert!(mesh(&blown)
        .positions
        .iter()
        .all(|p| p.x.abs().max(p.y.abs()).max(p.z.abs()) > 0.99));
}

#[test]
fn falloffs() {
    let pts = nodes::points(
        5,
        &Field::combine(Field::Index.mul(0.5f32), 0.0.into(), 0.0.into()),
        &0.1.into(),
    );
    let s = floats_on(
        &Field::falloff(
            FalloffShape::Spherical,
            Vector3::ZERO,
            Vector3::ZERO,
            1.5,
            0.5,
            false,
        ),
        &pts,
        Domain::Point,
    );
    assert_eq!(s[0], 1.0);
    assert!(s[2] > 0.0 && s[2] < 1.0 && s[4] == 0.0, "{s:?}");
    let inv = floats_on(
        &Field::falloff(
            FalloffShape::Spherical,
            Vector3::ZERO,
            Vector3::ZERO,
            1.5,
            0.5,
            true,
        ),
        &pts,
        Domain::Point,
    );
    assert!(s.iter().zip(&inv).all(|(a, b)| (a + b - 1.0).abs() < 1e-6));
    let l = floats_on(
        &Field::falloff(
            FalloffShape::Linear,
            Vector3::ZERO,
            Vector3::new(2.0, 0.0, 0.0),
            0.0,
            0.0,
            false,
        ),
        &pts,
        Domain::Point,
    );
    assert_eq!((l[0], l[2], l[4]), (0.0, 0.5, 1.0));
    let b = floats_on(
        &Field::falloff(
            FalloffShape::Box,
            Vector3::ZERO,
            Vector3::new(2.0, 2.0, 2.0),
            0.0,
            0.2,
            false,
        ),
        &pts,
        Domain::Point,
    );
    assert_eq!((b[0], b[1], b[3]), (1.0, 1.0, 0.0));
    let r = floats_on(
        &Field::falloff(
            FalloffShape::Radial,
            Vector3::ZERO,
            Vector3::new(1.0, 0.0, 0.0),
            0.5,
            0.5,
            false,
        ),
        &pts,
        Domain::Point,
    );
    assert!(r.iter().all(|v| *v == 1.0), "points on the axis: {r:?}");
}

#[test]
fn cloners_and_effectors() {
    let cube = nodes::mesh_cube(Vector3::ONE * 0.2);
    let ball = nodes::ico_sphere(0.1, 1);
    let at = |g: &Geometry, i: usize| g.instances.as_ref().unwrap().transforms[i].decompose().0;
    let line = nodes::cloner(
        &[cube.clone(), ball.clone()],
        &ClonerMode::Linear {
            count: 5,
            offset: Vector3::new(1.0, 0.0, 0.0),
            rotation: Vector3::ZERO,
            scale: Vector3::ONE,
        },
    );
    let li = line.instances.as_ref().unwrap();
    assert_eq!(li.reference_index, [0, 1, 0, 1, 0]);
    assert_eq!(at(&line, 4), Vector3::new(4.0, 0.0, 0.0));
    assert_eq!(
        li.attributes.get("clone_factor"),
        Some(&Column::Float(vec![0.0, 0.25, 0.5, 0.75, 1.0].into()))
    );
    let ring = nodes::cloner(
        std::slice::from_ref(&cube),
        &ClonerMode::Radial {
            count: 8,
            radius: 2.0,
            start: 0.0,
            end: std::f32::consts::TAU,
            align: true,
        },
    );
    for i in 0..8 {
        assert!((at(&ring, i).length() - 2.0).abs() < 1e-5);
    }
    let grid = nodes::cloner(
        std::slice::from_ref(&cube),
        &ClonerMode::Grid {
            count: [2, 3, 4],
            spacing: Vector3::ONE,
        },
    );
    assert_eq!(grid.instances.as_ref().unwrap().len(), 24);
    let comb = nodes::cloner(
        std::slice::from_ref(&cube),
        &ClonerMode::Honeycomb {
            count: [4, 3],
            spacing: 1.0,
        },
    );
    assert_eq!(
        at(&comb, 4).x - at(&comb, 0).x,
        0.5,
        "odd rows shifted half a step"
    );
    let onto = nodes::clone_onto(
        &nodes::mesh_grid(1.0, 1.0, 3, 3),
        std::slice::from_ref(&cube),
    );
    assert_eq!(onto.instances.as_ref().unwrap().len(), 9);

    // Plain: moved by strength × position; a falloff makes it local.
    let near_origin = Field::falloff(
        FalloffShape::Spherical,
        Vector3::ZERO,
        Vector3::ZERO,
        1.5,
        0.0,
        false,
    );
    let plain = nodes::plain_effector(
        &line,
        &Change {
            position: Vector3::new(0.0, 1.0, 0.0),
            ..Default::default()
        },
        &near_origin,
    );
    assert_eq!(
        (at(&plain, 0).y, at(&plain, 1).y, at(&plain, 4).y),
        (1.0, 1.0, 0.0)
    );
    // Step: none on the first clone, all on the last.
    let step = nodes::step_effector(
        &line,
        &Change {
            position: Vector3::new(0.0, 2.0, 0.0),
            ..Default::default()
        },
        &1.0.into(),
    );
    assert_eq!(
        (at(&step, 0).y, at(&step, 2).y, at(&step, 4).y),
        (0.0, 1.0, 2.0)
    );
    // Random: the same seed, the same draw, within the bounds.
    let change = Change {
        position: Vector3::new(0.5, 0.5, 0.5),
        rotation: Vector3::ZERO,
        scale: Vector3::ONE * 2.0,
    };
    let r1 = nodes::random_effector(&grid, &change, 4, true, &1.0.into());
    assert_eq!(
        r1,
        nodes::random_effector(&grid, &change, 4, true, &1.0.into())
    );
    assert_ne!(
        r1,
        nodes::random_effector(&grid, &change, 5, true, &1.0.into())
    );
    for (a, b) in r1
        .instances
        .as_ref()
        .unwrap()
        .transforms
        .iter()
        .zip(&grid.instances.as_ref().unwrap().transforms)
    {
        let (pa, _, sa) = a.decompose();
        let (pb, _, _) = b.decompose();
        assert!(
            (pa - pb).x.abs() <= 0.5 + 1e-5 && (sa.x - sa.y).abs() < 1e-4,
            "uniform scale"
        );
    }
    // Target: each clone's +Z toward the target.
    let aimed = nodes::target_effector(&ring, Vector3::new(0.0, 3.0, 0.0), &1.0.into());
    for m in &aimed.instances.as_ref().unwrap().transforms {
        let (p, q, _) = m.decompose();
        let z = Vector3::new(0.0, 0.0, 1.0).apply_quaternion(q);
        assert!(z.dot((Vector3::new(0.0, 3.0, 0.0) - p).normalize()) > 0.999);
    }
    // Push Apart: no two clones closer than two radii.
    let heap = nodes::cloner(
        std::slice::from_ref(&ball),
        &ClonerMode::Grid {
            count: [4, 1, 4],
            spacing: Vector3::ONE * 0.05,
        },
    );
    let apart = nodes::push_apart(&heap, 0.1, 100, &1.0.into());
    let ps: Vec<Vector3> = apart
        .instances
        .as_ref()
        .unwrap()
        .transforms
        .iter()
        .map(|m| m.decompose().0)
        .collect();
    for a in 0..ps.len() {
        for b in a + 1..ps.len() {
            assert!(
                ps[a].distance_to(ps[b]) > 0.19,
                "{a} {b} {}",
                ps[a].distance_to(ps[b])
            );
        }
    }
}

#[test]
fn clip_fracture_and_shells() {
    // A sphere clipped through its middle, capped: closed, half the volume,
    // its colour (= position) carried to the cut.
    let ball = nodes::store_named_attribute(
        &nodes::uv_sphere(32, 16, 1.0),
        Domain::Point,
        "color",
        &Field::Position,
    );
    let half = nodes::clip(&ball, Vector3::new(0.0, 0.1, 0.0), Vector3::UP, true);
    assert!(closed(&half));
    let full = volume(mesh(&ball));
    let v = volume(mesh(&half));
    assert!(v > 0.0 && v < full * 0.5, "{v} of {full}");
    let hm = mesh(&half);
    match &hm.point_attributes["color"] {
        Column::Vector(c) => {
            for (p, c) in hm.positions.iter().zip(c) {
                assert!(p.distance_to(*c) < 1e-4);
            }
        }
        other => panic!("{other:?}"),
    }
    assert!(hm.positions.iter().all(|p| p.y >= 0.1 - 1e-5));
    let open = nodes::clip(&ball, Vector3::ZERO, Vector3::UP, false);
    assert!(!closed(&open));
    // Clipping a donut through its hole caps two rings.
    let ring = nodes::curve_to_mesh(
        &nodes::curve_circle(24, 1.0),
        Some(&nodes::curve_circle(12, 0.3)),
        false,
    );
    let cut = nodes::clip(&ring, Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0), true);
    assert!(closed(&cut));

    // Fractured into eight: pieces that are closed and fill the whole.
    let cube = nodes::mesh_cube(Vector3::ONE * 2.0);
    let seeds: Vec<Vector3> = (0..8)
        .map(|k| {
            Vector3::new(
                if k & 1 == 0 { -0.5 } else { 0.5 },
                if k & 2 == 0 { -0.5 } else { 0.5 },
                if k & 4 == 0 { -0.5 } else { 0.5 },
            )
        })
        .collect();
    let pieces = nodes::voronoi_fracture(&cube, &seeds);
    let inst = pieces.instances.as_ref().unwrap();
    assert_eq!(inst.len(), 8);
    let mut total = 0.0;
    for r in &inst.references {
        assert!(closed(r));
        total += volume(mesh(r));
    }
    assert!((total - 8.0).abs() < 1e-3, "{total}");
    let together = nodes::realize_instances(&pieces);
    assert!((volume(mesh(&together)) - 8.0).abs() < 1e-3);

    // Solidify a sheet: a closed slab of area × thickness.
    let sheet = nodes::mesh_grid(2.0, 1.0, 5, 3);
    let slab = nodes::solidify(&sheet, 0.1, -1.0);
    assert!(closed(&slab));
    assert!(
        (volume(mesh(&slab)).abs() - 0.2).abs() < 1e-4,
        "{}",
        volume(mesh(&slab))
    );
    // Mirror a half sphere: the whole again, its seam welded.
    let mirrored = nodes::mirror(
        &nodes::clip(
            &nodes::uv_sphere(16, 8, 1.0),
            Vector3::ZERO,
            Vector3::new(1.0, 0.0, 0.0),
            false,
        ),
        Axis::X,
        1e-4,
    );
    assert!(closed(&mirrored), "welded at the seam");
    // Wireframe: a tube per edge (and balls).
    let wire = nodes::wireframe(&nodes::mesh_cube(Vector3::ONE), 0.05, 6, true);
    assert!(mesh(&wire).faces_len() >= 12 * 6);
    // Voxel remesh of a cube: closed, about the cube's volume.
    let re = nodes::voxel_remesh(&nodes::mesh_cube(Vector3::ONE), 0.05, 0).unwrap();
    assert!(closed(&re) && (volume(mesh(&re)) - 1.0).abs() < 0.1);
}

#[test]
fn structure_fields_and_components() {
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let c = floats_on(
        &Field::texture(
            TextureKind::Checker,
            Field::Position,
            1.0,
            0.0,
            TextureOutput::Fac,
        ),
        &grid,
        Domain::Point,
    );
    assert!(c.iter().all(|v| *v == 0.0 || *v == 1.0) && c.contains(&0.0) && c.contains(&1.0));
    // Bricks run in XY, a wall's plane when Y is up: a floor feeds X and Z.
    let floor_xy = Field::combine(Field::Position.x(), Field::Position.z(), 0.0.into());
    let b = floats_on(
        &Field::texture(TextureKind::Brick, floor_xy, 3.0, 0.1, TextureOutput::Fac),
        &nodes::mesh_grid(2.0, 2.0, 40, 40),
        Domain::Point,
    );
    assert!(b.contains(&0.0) && b.iter().filter(|v| **v == 1.0).count() > b.len() / 2);
    let h = values_on(&Field::hash(Field::Index, 3), &grid, Domain::Point);
    assert_eq!(
        h,
        values_on(&Field::hash(Field::Index, 3), &grid, Domain::Point)
    );
    assert_ne!(h[0], h[1]);
    // Blur evens out a spike.
    let spike = Field::switch(
        Field::compare(Compare::Equal, Field::Index, 12.into()),
        1.0.into(),
        0.0.into(),
    );
    let blurred = floats_on(&Field::blur(spike, 3, 1.0.into()), &grid, Domain::Point);
    assert!(blurred[12] < 0.5 && blurred[13] > 0.0);
    // At index: everyone reads element 3.
    let at = floats_on(
        &Field::at_index(Field::Position.x(), 3.into()),
        &grid,
        Domain::Point,
    );
    assert!(at.iter().all(|v| *v == at[0]));
    // On domain: face areas read per point.
    let fa = floats_on(
        &Field::on_domain(Field::input(InputKind::FaceArea), Domain::Face),
        &grid,
        Domain::Point,
    );
    assert!(fa.iter().all(|v| (v - 0.25).abs() < 1e-6));
    // Sample a line halfway.
    let line = nodes::curve_line(Vector3::ZERO, Vector3::new(4.0, 0.0, 0.0));
    let p = values_on(
        &Field::sample_curve(
            &line,
            0.5.into(),
            0.into(),
            false,
            None,
            CurveSampleOutput::Position,
        ),
        &grid,
        Domain::Point,
    );
    assert_eq!(p[0].as_vector(), Vector3::new(2.0, 0.0, 0.0));
    let by_len = values_on(
        &Field::sample_curve(
            &line,
            1.0.into(),
            0.into(),
            true,
            None,
            CurveSampleOutput::Position,
        ),
        &grid,
        Domain::Point,
    );
    assert_eq!(by_len[0].as_vector(), Vector3::new(1.0, 0.0, 0.0));

    // Components.
    let mixed = nodes::join(&[
        grid.clone(),
        nodes::curve_circle(6, 1.0),
        nodes::points(3, &Field::vector(0.0, 0.0, 0.0), &0.1.into()),
    ]);
    let [m, cv, pc, inst, vol] = nodes::separate_components(&mixed);
    assert!(
        m.mesh.is_some()
            && m.curves.is_none()
            && cv.curves.is_some()
            && pc.points.is_some()
            && inst.is_empty()
            && vol.is_empty()
    );
    // Two islands split into two instances.
    let two = nodes::join(&[
        nodes::mesh_cube(Vector3::ONE),
        nodes::transform(
            &nodes::mesh_cube(Vector3::ONE),
            Vector3::new(3.0, 0.0, 0.0),
            Vector3::ZERO,
            Vector3::ONE,
        ),
    ]);
    let split = nodes::split_to_instances(
        &two,
        Domain::Face,
        &true.into(),
        &Field::input(InputKind::MeshIsland),
    );
    let si = split.instances.as_ref().unwrap();
    assert_eq!(si.len(), 2);
    assert!(si.references.iter().all(|r| mesh(r).faces_len() == 6));
    let pts = nodes::instances_to_points(&split, &true.into(), &0.1.into());
    assert_eq!(pts.points.as_ref().unwrap().positions.len(), 2);
    // Points to curves: two curves by id, each ordered by weight.
    let scattered = nodes::points(
        6,
        &Field::combine(Field::Index.mul(1.0f32), 0.0.into(), 0.0.into()),
        &0.1.into(),
    );
    let curves = nodes::points_to_curves(
        &scattered,
        &Field::binary(Binary::Modulo, Field::Index, 2.into()),
        &Field::Index.mul(-1.0f32),
    );
    let c = curve(&curves);
    assert_eq!(c.curves_len(), 2);
    assert_eq!(c.positions[0].x, 4.0, "even points, highest index first");
}

#[test]
fn a_mograph_tree() {
    // A ring of cubes, a random effector confined by a spherical field,
    // a Formula effector lifting them by their order, fractured spheres.
    let src = r#"{"nodes": [
        {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.2, 0.2, 0.2]}},
        {"id": "ring", "type": "Cloner", "inputs": {"Mode": "Radial", "Clones": {"node": "cube"}, "Count": 12, "Radius": 1.5}},
        {"id": "near", "type": "SphericalField", "inputs": {"Center": [1.5, 0, 0], "Radius": 1.2}},
        {"id": "jitter", "type": "RandomEffector", "inputs": {"Instances": {"node": "ring"}, "Position": [0.2, 0.2, 0.2], "Strength": {"node": "near"}, "Seed": 3}},
        {"id": "lift", "type": "FormulaEffector", "inputs": {"Instances": {"node": "jitter"}, "Position": [0, 1, 0], "Formula": "@clone_factor * 0.5"}},
        {"id": "ball", "type": "IcoSphere", "inputs": {"Radius": 0.5, "Subdivisions": 2}},
        {"id": "broken", "type": "VoronoiFracture", "inputs": {"Geometry": {"node": "ball"}, "Count": 6, "Seed": 2}},
        {"id": "f", "type": "Formula", "inputs": {"Formula": "sin(x * 3) * 0.1"}},
        {"id": "bent", "type": "Bend", "inputs": {"Geometry": {"node": "lift"}, "Angle": 0.5}},
        {"id": "all", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "bent"}, {"node": "broken"}]}}
    ], "output": {"node": "all"}}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    let inst = g.instances.as_ref().unwrap();
    assert_eq!(inst.len(), 12 + 6);
    let real = nodes::realize_instances(&g);
    assert!(mesh(&real).faces_len() > 12 * 6);
    // A bad formula is the node's error.
    let bad = r#"{"nodes": [{"id": "f", "type": "Formula", "inputs": {"Formula": "sin("}}], "output": {"node": "f"}}"#;
    let e = NodeTree::from_json(bad).unwrap().evaluate().unwrap_err();
    assert!(e.contains("f (Formula)"), "{e}");
}

/// Realised instances carry their attributes onto their copies' points.
#[test]
fn realized_instances_keep_instance_attributes() {
    let clones = nodes::cloner(
        &[nodes::mesh_cube(Vector3::ONE * 0.2)],
        &ClonerMode::Linear {
            count: 3,
            offset: Vector3::new(1.0, 0.0, 0.0),
            rotation: Vector3::ZERO,
            scale: Vector3::ONE,
        },
    );
    let coloured = nodes::store_named_attribute(
        &clones,
        Domain::Instance,
        "color",
        &Field::combine(Field::attribute("clone_factor"), 0.0.into(), 0.0.into()),
    );
    let real = nodes::realize_instances(&coloured);
    match &mesh(&real).point_attributes["color"] {
        Column::Vector(c) => assert_eq!((c[0].x, c[8].x, c[16].x), (0.0, 0.5, 1.0)),
        other => panic!("{other:?}"),
    }
    // The copy's own colour wins.
    let own = nodes::cloner(
        &[nodes::store_named_attribute(
            &nodes::mesh_cube(Vector3::ONE),
            Domain::Point,
            "color",
            &Field::vector(0.0, 1.0, 0.0),
        )],
        &ClonerMode::Linear {
            count: 2,
            offset: Vector3::ONE,
            rotation: Vector3::ZERO,
            scale: Vector3::ONE,
        },
    );
    let own = nodes::store_named_attribute(
        &own,
        Domain::Instance,
        "color",
        &Field::vector(1.0, 0.0, 0.0),
    );
    match &mesh(&nodes::realize_instances(&own)).point_attributes["color"] {
        Column::Vector(c) => assert_eq!(c[9], Vector3::new(0.0, 1.0, 0.0)),
        other => panic!("{other:?}"),
    }
}

/// Attributes named like the computed buffers do not replace them: joint
/// balls instanced on a cube's points carry its `normal` attribute, and
/// the realised balls must still shade by their own normals.
#[test]
fn attributes_do_not_replace_shading_normals() {
    let balls = nodes::instance_on_points(
        &nodes::mesh_cube(Vector3::ONE),
        &true.into(),
        &nodes::ico_sphere(0.1, 1),
        &Field::vector(0.0, 0.0, 0.0),
        &Field::vector(1.0, 1.0, 1.0),
    );
    let g = nodes::join(&[
        nodes::realize_instances(&balls),
        nodes::mesh_grid(1.0, 1.0, 2, 2),
    ]);
    let bg = g.to_buffer_geometry();
    let n = &bg.get_attribute("normal").unwrap().array;
    assert!(n
        .chunks(3)
        .all(|v| ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() - 1.0).abs() < 1e-4));
}

#[test]
fn sdf_grids_measure_and_combine() {
    // A sphere's distance grid: exact distances near the surface.
    let ball = nodes::uv_sphere(48, 24, 1.0);
    let g = sdf::mesh_to_sdf(&ball, 0.05, 3).unwrap();
    let v = g.volume.as_ref().unwrap();
    assert_eq!(v.kind, GridKind::Sdf);
    for (p, want) in [
        (Vector3::new(0.0, 0.0, 0.0), -0.15),
        (Vector3::new(1.05, 0.0, 0.0), 0.05),
        (Vector3::new(0.0, 0.9, 0.0), -0.1),
    ] {
        let d = v.sample(p);
        assert!(
            (d - want).abs() < 0.03,
            "at {p:?}: {d}, want {want} (inside clamped to the band)"
        );
    }
    assert!(
        (v.sample(Vector3::new(5.0, 0.0, 0.0)) - v.background).abs() < 1e-6,
        "far outside reads the band"
    );
    // Meshed back at 0: about the sphere's volume, closed.
    let m = nodes::volume_to_mesh(&g, 0.0);
    let vol = volume(mesh(&m));
    assert!((vol - 4.18879).abs() < 0.15, "{vol}");
    assert!(closed(&m));

    // Points to SDF: two balls; a smooth union fills the gap between them.
    let two = nodes::points(
        2,
        &Field::combine(Field::Index.mul(1.0f32).sub(0.5f32), 0.0.into(), 0.0.into()),
        &0.4.into(),
    );
    let both = sdf::points_to_sdf(&two, &Field::attribute("radius"), 0.04, 4).unwrap();
    let a = sdf::points_to_sdf(
        &nodes::points(1, &Field::vector(-0.5, 0.0, 0.0), &0.4.into()),
        &0.4.into(),
        0.04,
        4,
    )
    .unwrap();
    let b = sdf::points_to_sdf(
        &nodes::points(1, &Field::vector(0.5, 0.0, 0.0), &0.4.into()),
        &0.4.into(),
        0.04,
        4,
    )
    .unwrap();
    let (va, vb) = (a.volume.as_ref().unwrap(), b.volume.as_ref().unwrap());
    let sharp = sdf::boolean(va, vb, SdfOp::Union, 0.0).unwrap();
    let melted = sdf::boolean(va, vb, SdfOp::Union, 0.15).unwrap();
    let mid = Vector3::ZERO;
    assert!((sharp.sample(mid) - both.volume.as_ref().unwrap().sample(mid)).abs() < 1e-4);
    // Exactly 0.1 there; the grid, sampled between voxel centres across
    // the crease, within a voxel of it.
    assert!(
        (sharp.sample(mid) - 0.1).abs() < 0.04,
        "sharp union at the gap {}",
        sharp.sample(mid)
    );
    // Voxel by voxel, the smooth union is the polynomial smooth minimum
    // of the two (at equal inputs k/4 below them), never above the sharp.
    for (c, d) in melted.active() {
        let (x, y) = (va.at(c[0], c[1], c[2]), vb.at(c[0], c[1], c[2]));
        let h = (0.5 + 0.5 * (y - x) / 0.15).clamp(0.0, 1.0);
        let want =
            (y + (x - y) * h - 0.15 * h * (1.0 - h)).clamp(-melted.background, melted.background);
        assert!(
            (d - want).abs() < 1e-5 && d <= x.min(y) + 1e-6,
            "{c:?}: {d} vs {want}"
        );
    }
    assert!(
        melted.sample(mid) < sharp.sample(mid) - 0.01,
        "the gap filled"
    );
    let isect = sdf::boolean(va, vb, SdfOp::Intersect, 0.0).unwrap();
    assert!(
        nodes::volume_to_mesh(
            &Geometry {
                volume: Some(isect),
                ..Default::default()
            },
            0.0
        )
        .mesh
        .as_ref()
        .is_none_or(|m| m.faces_len() == 0),
        "the balls do not overlap"
    );
    // Difference: a ball less a smaller one is a hollow; offset grows.
    let big = sdf::points_to_sdf(
        &nodes::points(1, &Field::vector(0.0, 0.0, 0.0), &0.5.into()),
        &0.5.into(),
        0.04,
        4,
    )
    .unwrap();
    let small = sdf::points_to_sdf(
        &nodes::points(1, &Field::vector(0.0, 0.0, 0.0), &0.3.into()),
        &0.3.into(),
        0.04,
        4,
    )
    .unwrap();
    let shell = sdf::boolean(
        big.volume.as_ref().unwrap(),
        small.volume.as_ref().unwrap(),
        SdfOp::Difference,
        0.0,
    )
    .unwrap();
    assert!(shell.sample(Vector3::ZERO) > 0.0 && shell.sample(Vector3::new(0.4, 0.0, 0.0)) < 0.0);
    let grown = sdf::offset(big.volume.as_ref().unwrap(), 0.1);
    assert!((grown.sample(Vector3::new(0.6, 0.0, 0.0))).abs() < 0.01);
    let soft = sdf::smooth(&sharp, 3);
    assert!(
        soft.sample(mid) < sharp.sample(mid),
        "smoothing eases the crease"
    );
}

#[test]
fn implicit_fields_and_struts() {
    // A sphere(P, 0.5) field is a body of radius 0.5.
    let body = sdf::field_to_sdf(
        &Field::formula("sphere(P, 0.5)").unwrap(),
        Vector3::ONE * -1.0,
        Vector3::ONE,
        40,
        1.0,
        3,
    )
    .unwrap();
    let vol = volume(mesh(&nodes::volume_to_mesh(&body, 0.0)));
    assert!((vol - std::f32::consts::FRAC_PI_6).abs() < 0.03, "{vol}");
    // A box(P, size) field: the right volume.
    let cube = sdf::field_to_sdf(
        &Field::formula("box(P, vec(1, 0.5, 0.5))").unwrap(),
        Vector3::ONE * -1.0,
        Vector3::ONE,
        40,
        1.0,
        3,
    )
    .unwrap();
    assert!((volume(mesh(&nodes::volume_to_mesh(&cube, 0.0))) - 0.25).abs() < 0.02);
    // A gyroid sheet inside a ball: thickened |gyroid| − t, intersected.
    let sheet = Field::formula("max(abs(gyroid(P, 2)) - 0.03, sphere(P, 0.6))").unwrap();
    let g = sdf::field_to_sdf(&sheet, Vector3::ONE * -0.7, Vector3::ONE * 0.7, 60, 1.0, 3).unwrap();
    let m = nodes::volume_to_mesh(&g, 0.0);
    assert!(mesh(&m).faces_len() > 1000);
    assert!(mesh(&m).positions.iter().all(|p| p.length() < 0.7));
    // Struts: the twelve edges of a cube as rods.
    let frame = sdf::struts_to_sdf(&nodes::mesh_cube(Vector3::ONE), 0.1, 0.03, 0.025, 3).unwrap();
    let fv = frame.volume.as_ref().unwrap();
    assert!(
        fv.sample(Vector3::new(0.5, 0.0, 0.5)) < 0.0,
        "on an edge: inside a rod"
    );
    assert!(fv.sample(Vector3::ZERO) > 0.0, "the middle is open");
    assert!(closed(&nodes::volume_to_mesh(&frame, 0.0)));
}

#[test]
fn decimate_inset_and_smooth_by_angle() {
    let ball = nodes::ico_sphere(1.0, 4);
    let tris = mesh(&ball).faces_len();
    let low = modeling::decimate(&ball, 0.25);
    let lm = mesh(&low);
    assert!(
        lm.faces_len() <= tris / 4 + 2 && lm.faces_len() > tris / 8,
        "{} of {tris}",
        lm.faces_len()
    );
    assert!(closed(&low), "a closed mesh stays closed");
    // The shape held: every point still near the sphere.
    assert!(lm.positions.iter().all(|p| (p.length() - 1.0).abs() < 0.05));
    assert!((volume(lm) - volume(mesh(&ball))).abs() < 0.15);
    // An open grid keeps its border.
    let grid = nodes::mesh_grid(2.0, 2.0, 21, 21);
    let thin = modeling::decimate(&grid, 0.1);
    let border = |g: &Geometry| {
        mesh(g)
            .positions
            .iter()
            .map(|p| p.x.abs().max(p.z.abs()))
            .fold(0.0f32, f32::max)
    };
    assert!((border(&thin) - 1.0).abs() < 1e-4);
    assert!((area(mesh(&thin)) - 4.0).abs() < 1e-3);

    // Inset: every face of a cube with an inner face 0.1 in from each edge.
    let cube = nodes::mesh_cube(Vector3::ONE);
    let inset = modeling::inset(&cube, &true.into(), 0.1, 0.0);
    let im = mesh(&inset);
    assert_eq!(im.faces_len(), 6 + 24);
    let tops: Vec<usize> = (0..im.faces_len())
        .filter(|&f| im.face_attributes["top"].get(f).as_bool())
        .collect();
    let areas = im.face_areas();
    assert!(tops.iter().all(|&f| (areas[f] - 0.64).abs() < 1e-5));
    assert!((area(im) - 6.0).abs() < 1e-4, "flat inset keeps the area");
    let raised = modeling::inset(&cube, &Field::Normal.y().gt(0.5f32), 0.1, 0.2);
    assert!(mesh(&raised)
        .positions
        .iter()
        .any(|p| (p.y - 0.7).abs() < 1e-5));

    // Smooth by angle: a cylinder's sides smooth, its rims hard.
    let cyl = nodes::cylinder(16, 0.5, 1.0, true);
    let s = modeling::smooth_by_angle(&cyl, 30f32.to_radians());
    let bg = s.to_buffer_geometry();
    let n = &bg.get_attribute("normal").unwrap().array;
    let p = &bg.get_attribute("position").unwrap().array;
    for (nv, pv) in n.chunks(3).zip(p.chunks(3)) {
        // Every rim corner's normal is either straight up/down (cap) or
        // flat (side): none tilted between.
        if (pv[1].abs() - 0.5).abs() < 1e-5 {
            assert!(
                nv[1].abs() > 0.999 || nv[1].abs() < 1e-4,
                "rim normal {nv:?}"
            );
        }
    }
}

#[test]
fn wrangles_run_statements_in_order() {
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let code = "
        // Lift by x, remember the height, colour by it.
        @P.y += x * 0.5;
        h = @P.y;
        @height = h * 2;
        @color = vec(h, 0, 1 - h);
        @height *= 10;
    ";
    let g = expr::wrangle(&grid, Domain::Point, code).unwrap();
    let m = mesh(&g);
    for (i, p) in m.positions.iter().enumerate() {
        assert!((p.y - p.x * 0.5).abs() < 1e-6);
        assert!((m.point_attributes["height"].get(i).as_float() - p.y * 20.0).abs() < 1e-4);
    }
    assert!(
        !m.point_attributes.keys().any(|k| k.starts_with("__")),
        "no hidden attributes left"
    );
    // Locals are values, as in VEX: moving the points after does not
    // change one.
    let frozen = expr::wrangle(
        &grid,
        Domain::Point,
        "before = @P.x; @P.x += 1; @shift = @P.x - before;",
    )
    .unwrap();
    let fm = mesh(&frozen);
    assert!((0..fm.positions.len())
        .all(|i| (fm.point_attributes["shift"].get(i).as_float() - 1.0).abs() < 1e-6));
    // Errors name the statement.
    let e = expr::wrangle(&grid, Domain::Point, "@a = 1; @b = sin(;").unwrap_err();
    assert!(e.starts_with("line 1, column 18"), "{e}");
    assert!(expr::wrangle(&grid, Domain::Face, "@P = vec(0,0,0);").is_err());
    // In a tree, Houdini's way.
    let src = r#"{"nodes": [{"id": "g", "type": "MeshGrid"}, {"id": "w", "type": "AttributeWrangle", "inputs": {"Geometry": {"node": "g"}, "Snippet": "@P.y = sin(@P.x * 3) * 0.2;"}}], "output": {"node": "w"}}"#;
    let t = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    assert!(mesh(&t)
        .positions
        .iter()
        .all(|p| (p.y - (p.x * 3.0).sin() * 0.2).abs() < 1e-6));
}

#[test]
fn terrain_weathers() {
    let grid = nodes::mesh_grid(4.0, 4.0, 48, 48);
    let ridge = Field::texture(
        TextureKind::Ridged,
        Field::Position,
        0.6,
        0.0,
        TextureOutput::Fac,
    );
    let h = values_on(&ridge, &grid, Domain::Point);
    assert!(h.iter().all(|v| (0.0..=1.0).contains(&v.as_float())));
    let hills = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), ridge.mul(1.5f32), 0.0.into()),
    );
    let steep = |g: &Geometry| {
        let m = mesh(g);
        m.edges()
            .iter()
            .map(|e| {
                let (a, b) = (m.positions[e[0] as usize], m.positions[e[1] as usize]);
                (a.y - b.y).abs() / ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt().max(1e-6)
            })
            .fold(0.0f32, f32::max)
    };
    let total = |g: &Geometry| mesh(g).positions.iter().map(|p| p.y).sum::<f32>();
    // Thermal erosion: slopes eased toward the angle of repose, soil kept.
    let slumped = terrain::thermal_erosion(&hills, 100, 30f32.to_radians(), 0.5, &1.0.into());
    assert!(steep(&slumped) < steep(&hills));
    assert!(
        (total(&slumped) - total(&hills)).abs() < 1e-2 * total(&hills).abs().max(1.0),
        "material moved, not lost"
    );
    // Hydraulic erosion: water cuts and fills, and leaves a flow map.
    let washed = terrain::hydraulic_erosion(&hills, 4000, 0.3, 0.3, 0.02, 1);
    let wm = mesh(&washed);
    let flow = &wm.point_attributes["flow"];
    let dep = &wm.point_attributes["deposit"];
    assert!(
        (0..wm.positions.len()).any(|i| dep.get(i).as_float() < -1e-4),
        "something cut"
    );
    assert!(
        (0..wm.positions.len()).any(|i| dep.get(i).as_float() > 1e-4),
        "something laid down"
    );
    assert!((0..wm.positions.len()).all(|i| (0.0..=1.0).contains(&flow.get(i).as_float())));
    // Terraces: heights on shelves.
    let steps = terrain::terrace(&hills, 4.0, 0.0, &1.0.into());
    assert!(mesh(&steps)
        .positions
        .iter()
        .all(|p| ((p.y * 4.0) - (p.y * 4.0).round()).abs() < 1e-4));
}

#[test]
fn pcg_point_tools() {
    let pts = nodes::distribute_points_on_faces(&nodes::mesh_grid(4.0, 4.0, 2, 2), 400.0, None, 2);
    let n = pts.points.as_ref().unwrap().positions.len();
    // Self pruning: nothing left closer than two radii.
    let pruned = pcg::self_prune(&pts, &0.1.into(), &Field::random_float(0.0, 1.0, 9));
    let kept = &pruned.points.as_ref().unwrap().positions;
    assert!(kept.len() < n && kept.len() > 50);
    for a in 0..kept.len() {
        for b in a + 1..kept.len() {
            assert!(kept[a].distance_to(kept[b]) >= 0.2 - 1e-5);
        }
    }
    // Density filter by a field.
    let half = pcg::density_filter(&pts, &Field::Position.x(), 0.0, 10.0);
    assert!(half
        .points
        .as_ref()
        .unwrap()
        .positions
        .iter()
        .all(|p| p.x >= 0.0));
    // Difference: nothing inside a box or within 0.1 of it.
    let block = nodes::mesh_cube(Vector3::new(1.0, 2.0, 1.0));
    let cleared = pcg::difference(&pts, &block, 0.1);
    assert!(cleared
        .points
        .as_ref()
        .unwrap()
        .positions
        .iter()
        .all(|p| p.x.abs() > 0.5 || p.z.abs() > 0.5));
    // Weighted random: about the asked shares.
    let idx = values_on(&pcg::weighted_index(&[1.0, 3.0], 4), &pts, Domain::Point);
    let ones = idx.iter().filter(|v| v.as_int() == 1).count() as f32 / idx.len() as f32;
    assert!((ones - 0.75).abs() < 0.05, "{ones}");
    assert!(idx.iter().all(|v| (0..2).contains(&v.as_int())));
}

#[test]
fn round_seven_tree_and_bakes() {
    // A Volume Builder setup in a tree: two balls melted, a strut frame,
    // a field body, meshed; then baked through bytes (distance grids too).
    let src = r#"{"nodes": [
        {"id": "pts", "type": "Points", "inputs": {"Count": 2, "Position": {"node": "pos"}, "Radius": 0.3}},
        {"id": "i", "type": "Index"},
        {"id": "pos", "type": "CombineXYZ", "inputs": {"X": {"node": "i"}}},
        {"id": "balls", "type": "PointsToSDF", "inputs": {"Points": {"node": "pts"}, "Radius": 0.3, "Voxel Size": 0.04}},
        {"id": "frame", "type": "StrutsToSDF", "inputs": {"Geometry": {"node": "cube"}, "Thickness": 0.06, "Voxel Size": 0.04}},
        {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.8, 0.8, 0.8]}},
        {"id": "melt", "type": "SDFBoolean", "inputs": {"Grid 1": {"node": "balls"}, "Grid 2": {"node": "frame"}, "Smooth": 0.1}},
        {"id": "mesh", "type": "VolumeToMesh", "inputs": {"Volume": {"node": "melt"}}},
        {"id": "low", "type": "Decimate", "inputs": {"Mesh": {"node": "mesh"}, "Ratio": 0.5}},
        {"id": "keep", "type": "Bake", "inputs": {"Geometry": {"node": "melt"}}}
    ], "output": {"node": "low"}}"#;
    let mut tree = NodeTree::from_json(src).unwrap();
    let g = tree.evaluate().unwrap();
    assert!(closed(&g));
    tree.bake("keep").unwrap();
    let bytes = tree.bake_bytes("keep").unwrap();
    let back = bake::decode(&bytes).unwrap();
    assert_eq!(back.volume.as_ref().unwrap().kind, GridKind::Sdf);
    assert_eq!(&back, &*tree.bakes["keep"]);
}

fn px(p: &crate::compositing::Plate, x: u32, y: u32) -> [f32; 4] {
    let k = ((y * p.width + x) * 4) as usize;
    [p.rgba[k], p.rgba[k + 1], p.rgba[k + 2], p.rgba[k + 3]]
}

#[test]
fn texture_graph_images() {
    // A field over the square: P is (u, v, 0).
    let g = image::from_field(&Field::Position.x(), 8);
    assert!(
        (px(&g, 0, 0)[0] - 1.0 / 16.0).abs() < 1e-6 && (px(&g, 7, 0)[0] - 15.0 / 16.0).abs() < 1e-6
    );
    // Noise tiles: the left and right edges meet.
    let n = image::noise(64, 4.0, 3);
    let seam: f32 = (0..64)
        .map(|y| (px(&n, 0, y)[0] - px(&n, 63, y)[0]).abs())
        .sum::<f32>()
        / 64.0;
    let inner: f32 = (0..64)
        .map(|y| (px(&n, 30, y)[0] - px(&n, 31, y)[0]).abs())
        .sum::<f32>()
        / 64.0;
    assert!(
        seam < inner * 3.0 + 0.02,
        "seam {seam} vs neighbours {inner}"
    );
    let c = image::cells(32, 4, 1, false);
    assert!(c.rgba.iter().all(|v| (0.0..=1.0).contains(v)));
    // Tiles: gaps black, tiles bright.
    let t = image::tiles(64, 4, 4, 0.1, 0.0, 0.0, 0.0, 1);
    assert_eq!(px(&t, 0, 0)[0], 0.0);
    assert_eq!(px(&t, 8, 8)[0], 1.0);
    // Levels, invert, blend arithmetic.
    let half = image::from_field(&0.5.into(), 4);
    assert!((px(&image::levels(&half, 0.0, 0.5, 1.0, 0.0, 1.0), 1, 1)[0] - 1.0).abs() < 1e-6);
    assert!((px(&image::invert(&half), 0, 0)[0] - 0.5).abs() < 1e-6);
    let mul = image::blend(&half, &half, image::BlendMode::Multiply, 1.0, None);
    assert!((px(&mul, 2, 2)[0] - 0.25).abs() < 1e-6);
    let scr = image::blend(&half, &half, image::BlendMode::Screen, 0.5, None);
    assert!(
        (px(&scr, 2, 2)[0] - 0.625).abs() < 1e-6,
        "half-way to screen's 0.75"
    );
    // Blur keeps the mean and wraps.
    let b = image::blur(&n, 3.0);
    let mean = |p: &crate::compositing::Plate| {
        p.rgba.chunks(4).map(|c| c[0]).sum::<f32>() / (p.width * p.height) as f32
    };
    assert!((mean(&b) - mean(&n)).abs() < 1e-3);
    // Gradient map; flat height → flat normal; a bump has curvature.
    let gm = image::gradient_map(
        &half,
        &[(0.0, [1.0, 0.0, 0.0, 1.0]), (1.0, [0.0, 0.0, 1.0, 1.0])],
    );
    assert!((px(&gm, 0, 0)[0] - 0.5).abs() < 0.01);
    let flat = image::height_to_normal(&half, 2.0);
    assert_eq!(px(&flat, 1, 1), [0.5, 0.5, 1.0, 1.0]);
    let slope = image::height_to_normal(&image::from_field(&Field::Position.x(), 32), 1.0);
    assert!(
        px(&slope, 16, 16)[0] < 0.5,
        "a slope rising in u tilts the normal toward −u"
    );
    let bump = image::shape(32, "Disc", 0.5, 0.5);
    let curv = image::curvature(&bump, 1.0);
    // Flat on its top; curved across its soft edge.
    assert!((px(&curv, 16, 16)[0] - 0.5).abs() < 1e-4);
    assert!((px(&curv, 22, 16)[0] - 0.5).abs() > 0.01);
    // Warping by a flat image changes nothing.
    let same = image::warp(&n, &half, 0.3);
    assert!(same
        .rgba
        .iter()
        .zip(&n.rgba)
        .all(|(a, b)| (a - b).abs() < 1e-5));
    // Sampled as a field on a grid's UVs.
    let grid = nodes::mesh_grid(1.0, 1.0, 3, 3);
    let colour = values_on(
        &Field::image(
            std::sync::Arc::new(image::from_field(&Field::Position.x(), 16)),
            Field::attribute("uv"),
        ),
        &grid,
        Domain::Point,
    );
    // The grid's middle point is at u = ½; its corners at u = 0 and 1 wrap
    // onto each other, as a repeating texture does.
    assert!(
        (colour[4].as_vector().x - 0.5).abs() < 0.02,
        "{:?}",
        colour[4]
    );
}

#[test]
fn a_texture_graph_tree() {
    let src = r#"{"nodes": [
        {"id": "tiles", "type": "TileGenerator", "inputs": {"Resolution": 64, "X Amount": 4, "Y Amount": 8, "Height Variation": 0.5}},
        {"id": "grain", "type": "ImageNoise", "inputs": {"Resolution": 64, "Scale": 8}},
        {"id": "worn", "type": "Blend", "inputs": {"Foreground": {"node": "grain"}, "Background": {"node": "tiles"}, "Mode": "Multiply", "Opacity": 0.5}},
        {"id": "col", "type": "GradientMap", "inputs": {"Image": {"node": "worn"}, "Stops": [[0, 0.2, 0.1, 0.1, 1], [1, 0.9, 0.5, 0.3, 1]]}},
        {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 2, "Size Y": 2, "Vertices X": 32, "Vertices Y": 32}},
        {"id": "h", "type": "ImageTexture", "inputs": {"Image": {"node": "worn"}}},
        {"id": "hy", "type": "SeparateXYZ", "inputs": {"Vector": {"node": "h"}}},
        {"id": "up", "type": "CombineXYZ", "inputs": {"Y": {"node": "hy", "socket": "X"}}},
        {"id": "raised", "type": "SetPosition", "inputs": {"Geometry": {"node": "grid"}, "Offset": {"node": "up"}}},
        {"id": "c", "type": "ImageTexture", "inputs": {"Image": {"node": "col"}}},
        {"id": "out", "type": "StoreNamedAttribute", "inputs": {"Geometry": {"node": "raised"}, "Name": "color", "Value": {"node": "c"}}}
    ], "output": {"node": "out"}}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    assert!(
        mesh(&g).positions.iter().any(|p| p.y > 0.2)
            && mesh(&g).positions.iter().any(|p| p.y < 0.05),
        "tiles raised, gaps not"
    );
    let bad = r#"{"nodes": [{"id": "b", "type": "ImageBlur"}], "output": {"node": "b"}}"#;
    let e = NodeTree::from_json(bad).unwrap().evaluate().unwrap_err();
    assert!(e.contains("no image"), "{e}");
}

#[test]
fn particles_emit_move_collide_and_die() {
    let floor = nodes::mesh_grid(2.0, 2.0, 2, 2);
    let e = particles::Emission {
        rate: 100.0,
        velocity: Vector3::new(0.0, 2.0, 0.0),
        normal_speed: 0.0,
        spread: 0.0,
        lifetime: (0.5, 0.5),
        seed: 1,
    };
    let p = particles::emit(&Geometry::default(), &floor, &e, 0.1, 0);
    let pc = p.points.as_ref().unwrap();
    assert_eq!(pc.positions.len(), 10);
    let p2 = particles::emit(&p, &floor, &e, 0.1, 1);
    let ids: Vec<i32> = (0..20)
        .map(|i| p2.points.as_ref().unwrap().attributes["id"].get(i).as_int())
        .collect();
    assert_eq!(ids, (0..20).collect::<Vec<_>>());
    // Gravity then a step: up less than 2 m/s.
    let f = particles::Forces {
        gravity: Vector3::new(0.0, -10.0, 0.0),
        ..Default::default()
    };
    let pushed = particles::apply_forces(&p, &f, 0.1, 0.0, &1.0.into());
    let v = pushed.points.as_ref().unwrap().attributes["velocity"]
        .get(0)
        .as_vector();
    assert!((v.y - 1.0).abs() < 1e-5);
    let moved = particles::integrate(&pushed, 0.1);
    assert!((moved.points.as_ref().unwrap().positions[0].y - 0.1).abs() < 1e-5);
    // Old ones die.
    let mut aged = moved.clone();
    for _ in 0..5 {
        aged = particles::integrate(&aged, 0.1);
    }
    assert_eq!(aged.points.as_ref().unwrap().positions.len(), 0);
    // A ground bounce: pushed back up, velocity reflected and damped.
    let below = particles::integrate(
        &particles::apply_forces(
            &p,
            &particles::Forces {
                gravity: Vector3::new(0.0, -100.0, 0.0),
                ..Default::default()
            },
            0.1,
            0.0,
            &1.0.into(),
        ),
        0.1,
    );
    let hit = particles::collide(&below, Some(0.0), &Geometry::default(), 0.5, 0.0);
    let hp = hit.points.as_ref().unwrap();
    assert!(hp.positions.iter().all(|q| q.y >= 0.0));
    assert!(
        (hp.attributes["velocity"].get(0).as_vector().y - 4.0).abs() < 1e-4,
        "−8 bounced by half"
    );
    // An SDF collider pushes particles out of a ball.
    let ball = sdf::points_to_sdf(
        &nodes::points(1, &Field::vector(0.0, 0.0, 0.0), &0.5.into()),
        &0.5.into(),
        0.05,
        3,
    )
    .unwrap();
    let inside = nodes::points(4, &Field::random_vector(-0.2, 0.2, 3), &0.1.into());
    let out = particles::collide(&inside, None, &ball, 0.0, 0.0);
    assert!(out
        .points
        .as_ref()
        .unwrap()
        .positions
        .iter()
        .all(|q| q.length() > 0.45));
    // Trails follow ids and keep their length.
    let mut trails = Geometry::default();
    let mut ps = p.clone();
    for _ in 0..20 {
        ps = particles::integrate(&ps, 0.01);
        trails = particles::trails(&ps, &trails, 6);
    }
    let tc = trails.curves.as_ref().unwrap();
    assert_eq!(tc.curves_len(), 10);
    assert!((0..10).all(|k| tc.points(k).len() == 6));
}

#[test]
fn a_particle_fountain_simulation() {
    let src = r#"{
  "groups": {"Fountain": {"nodes": [
    {"id": "emit", "type": "EmitParticles", "inputs": {"Particles": {"group": "Particles"}, "Source": {"node": "nozzle"}, "Rate": 200, "Velocity": [0, 4, 0], "Spread": 0.6, "Lifetime Min": 1, "Lifetime Max": 1.5, "Delta Time": {"group": "Delta Time"}, "Frame": {"group": "Frame"}}},
    {"id": "nozzle", "type": "MeshCircle", "inputs": {"Vertices": 12, "Radius": 0.1, "Fill Type": "NGon"}},
    {"id": "push", "type": "ParticleForces", "inputs": {"Particles": {"node": "emit"}, "Turbulence": 0.5, "Delta Time": {"group": "Delta Time"}}},
    {"id": "move", "type": "ParticleIntegrate", "inputs": {"Particles": {"node": "push"}, "Delta Time": {"group": "Delta Time"}}},
    {"id": "bounce", "type": "ParticleCollide", "inputs": {"Particles": {"node": "move"}, "Bounce": 0.3}},
    {"id": "trail", "type": "ParticleTrails", "inputs": {"Particles": {"node": "bounce"}, "Trails": {"group": "Trails"}, "Length": 6}}
  ], "outputs": [{"name": "Particles", "node": "bounce"}, {"name": "Trails", "node": "trail"}]}},
  "nodes": [{"id": "sim", "type": "Simulation", "inputs": {"Body": "Fountain"}},
            {"id": "out", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "sim", "socket": "Particles"}, {"node": "sim", "socket": "Trails"}]}}],
  "output": {"node": "out"}
}"#;
    let mut sim = NodeTree::from_json(src).unwrap().simulator();
    let mut g = Geometry::default();
    for _ in 0..36 {
        g = sim.step(1.0 / 24.0).unwrap();
    }
    let p = g.points.as_ref().unwrap();
    // About rate × lifetime alive: 200 × ~1.25 s.
    assert!(
        p.positions.len() > 150 && p.positions.len() < 330,
        "{} alive",
        p.positions.len()
    );
    assert!(p.positions.iter().all(|q| q.y >= 0.0));
    assert!(p.positions.iter().any(|q| q.y > 0.8), "thrown up");
    assert!(g.curves.as_ref().unwrap().curves_len() > 100);
}

#[test]
fn mash_curve_cloner_and_signal() {
    let ring = nodes::curve_circle(64, 2.0);
    let clones = nodes::cloner(
        &[nodes::mesh_cube(Vector3::ONE * 0.1)],
        &ClonerMode::Curve {
            curve: std::sync::Arc::new(ring.clone()),
            count: 9,
            align: true,
        },
    );
    let inst = clones.instances.as_ref().unwrap();
    assert_eq!(inst.len(), 9);
    for m in &inst.transforms {
        let (p, q, _) = m.decompose();
        assert!((p.length() - 2.0).abs() < 0.01, "on the circle: {p:?}");
        // +Z runs along the circle: across the radius.
        let z = Vector3::new(0.0, 0.0, 1.0).apply_quaternion(q);
        assert!(z.dot(p.normalize()).abs() < 0.1, "{z:?} at {p:?}");
    }
    let change = Change {
        position: Vector3::new(0.0, 1.0, 0.0),
        ..Default::default()
    };
    let a = nodes::signal_effector(&clones, &change, 0.0, 1.0, 1.0, &1.0.into());
    let b = nodes::signal_effector(&clones, &change, 0.0, 1.0, 1.0, &1.0.into());
    let c = nodes::signal_effector(&clones, &change, 2.0, 1.0, 1.0, &1.0.into());
    assert_eq!(a, b);
    assert_ne!(a, c, "time moves the signal");
    for m in &a.instances.as_ref().unwrap().transforms {
        assert!(m.decompose().0.y.abs() <= 1.0 + 1e-5);
    }
}

#[test]
fn bevel_and_region_inset() {
    let cube = nodes::mesh_cube(Vector3::ONE);
    let chamfer = modeling::bevel(&cube, 0.1, 1);
    let cm = mesh(&chamfer);
    assert_eq!(cm.faces_len(), 6 + 12 + 8);
    assert!(closed(&chamfer));
    let v = volume(cm);
    assert!(v > 0.9 && v < 1.0, "chamfered volume {v}");
    // No point at an old corner any more.
    assert!(cm
        .positions
        .iter()
        .all(|p| p.x.abs() + p.y.abs() + p.z.abs() < 1.5 - 0.05));
    let round = modeling::bevel(&cube, 0.1, 4);
    assert!(closed(&round));
    let rv = volume(mesh(&round));
    assert!(
        rv > v && rv < 1.0,
        "rounded {rv} between chamfered {v} and sharp"
    );
    // A bevelled ball of faces stays closed too.
    assert!(closed(&modeling::bevel(
        &nodes::ico_sphere(1.0, 1),
        0.05,
        2
    )));

    // Region inset of a whole grid: one ring round the border only.
    let grid = nodes::mesh_grid(3.0, 3.0, 4, 4);
    let region = modeling::inset_region(&grid, &true.into(), 0.2, 0.0);
    let rm = mesh(&region);
    assert_eq!(rm.faces_len(), 9 + 12);
    assert!((area(rm) - 9.0).abs() < 1e-4);
    let inner = rm
        .positions
        .iter()
        .filter(|p| p.x.abs() < 1.5 - 1e-4 && p.z.abs() < 1.5 - 1e-4)
        .map(|p| p.x.abs().max(p.z.abs()))
        .fold(0.0f32, f32::max);
    assert!(
        (inner - 1.3).abs() < 1e-4,
        "border moved in by 0.2: {inner}"
    );
    let raised = modeling::inset_region(&grid, &true.into(), 0.2, 0.5);
    let top: Vec<f32> = mesh(&raised).positions.iter().map(|p| p.y).collect();
    assert!(
        top.iter().filter(|y| (*y - 0.5).abs() < 1e-5).count() == 16,
        "the region's points raised"
    );
}

#[test]
fn heightfield_erosion_on_grids() {
    let grid = nodes::mesh_grid(4.0, 4.0, 64, 64);
    let ridge = Field::texture(
        TextureKind::Ridged,
        Field::Position,
        0.6,
        0.0,
        TextureOutput::Fac,
    );
    let hills = nodes::set_position(
        &grid,
        &true.into(),
        None,
        &Field::combine(0.0.into(), ridge.mul(1.5f32), 0.0.into()),
    );
    let washed = terrain::hydraulic_erosion(&hills, 3000, 0.3, 0.3, 0.02, 4);
    let m = mesh(&washed);
    assert!(m.positions.iter().all(|p| p.y.is_finite()));
    let dep = &m.point_attributes["deposit"];
    let cut = (0..m.positions.len())
        .filter(|&i| dep.get(i).as_float() < -1e-4)
        .count();
    let laid = (0..m.positions.len())
        .filter(|&i| dep.get(i).as_float() > 1e-4)
        .count();
    assert!(cut > 50 && laid > 50, "cut {cut}, laid {laid}");
    // Brushed: no single-point spikes — every change is shared with a
    // neighbour.
    let biggest = (0..m.positions.len())
        .map(|i| dep.get(i).as_float().abs())
        .fold(0.0f32, f32::max);
    assert!(biggest < 0.5, "{biggest}");
    // Not a grid: the edge-graph method still runs.
    let ball = terrain::hydraulic_erosion(&nodes::ico_sphere(1.0, 3), 500, 0.3, 0.3, 0.02, 1);
    assert!(mesh(&ball).point_attributes.contains_key("flow"));
}

#[cfg(feature = "render")]
#[test]
fn volumes_cast_shadows_through_shells() {
    let cloud = nodes::volume_cube(
        &Field::formula("clamp((0.6 - length(P)) * 3, 0, 1)").unwrap(),
        Vector3::ONE * -0.8,
        Vector3::ONE * 0.8,
        40,
    )
    .unwrap();
    let look = VolumeLook {
        density: 6.0,
        ..Default::default()
    };
    let casters = cloud.volume_shadow_casters(&look, 4);
    assert!(casters.len() >= 3, "{} shells", casters.len());
    let mut last = 1.0;
    for m in &casters {
        match &*m.material {
            crate::materials::Material::Physical(p) => {
                assert!(
                    !p.render_state.color_write && p.render_state.depth_write == Some(false),
                    "shadow only"
                );
                assert!(p.transmission > 0.0 && p.transmission < 1.0);
                assert!(
                    p.transmission <= last + 1e-6,
                    "inner shells let less through: {} after {last}",
                    p.transmission
                );
                last = p.transmission;
            }
            other => panic!("{other:?}"),
        }
    }
    // A distance grid casts too.
    let ball = sdf::points_to_sdf(
        &nodes::points(1, &Field::vector(0.0, 0.0, 0.0), &0.4.into()),
        &0.4.into(),
        0.04,
        3,
    )
    .unwrap();
    assert!(!ball.volume_shadow_casters(&look, 2).is_empty());
}

#[test]
fn bevel_selected_edges_and_borders() {
    let cube = nodes::mesh_cube(Vector3::ONE);
    // Only the top four edges.
    let top = Field::Position.y().gt(0.4f32);
    let b = modeling::bevel_edges(&cube, &top, 0.1, 1);
    assert!(closed(&b), "whole after a partial bevel");
    let v = volume(mesh(&b));
    assert!(v > 0.97 && v < 1.0, "{v}");
    // The bottom is untouched: its four corners still there.
    let bottom = mesh(&b)
        .positions
        .iter()
        .filter(|p| p.y < -0.499 && p.x.abs() > 0.499 && p.z.abs() > 0.499)
        .count();
    assert_eq!(bottom, 4);
    // And the top corners are gone.
    assert!(mesh(&b)
        .positions
        .iter()
        .all(|p| !(p.y > 0.499 && p.x.abs() > 0.499 && p.z.abs() > 0.499)));
    // A single edge, rounded.
    let one = Field::binary(
        Binary::And,
        Field::Position.y().gt(0.4f32),
        Field::Position.z().gt(0.4f32),
    );
    let r = modeling::bevel_edges(&cube, &one, 0.15, 4);
    assert!(closed(&r));
    assert!(volume(mesh(&r)) < 1.0 && volume(mesh(&r)) > 0.98);
    // Everything, as before.
    assert!(closed(&modeling::bevel(&cube, 0.1, 3)));
    // A sheet's border rounded over: a rim below the surface, the sheet
    // still whole.
    let sheet = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let border = Field::input(InputKind::EdgeFaceCount).lt(2i32);
    let rimmed = modeling::bevel_edges(&sheet, &border, 0.1, 3);
    let rm = mesh(&rimmed);
    let low = rm.positions.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    assert!(
        (low + 0.1).abs() < 1e-4,
        "the rim reaches down the width: {low}"
    );
    assert!(rm
        .positions
        .iter()
        .all(|p| p.x.abs() <= 1.0 + 1e-5 && p.z.abs() <= 1.0 + 1e-5));
    let counts = values_on(
        &Field::input(InputKind::EdgeFaceCount),
        &rimmed,
        Domain::Edge,
    );
    assert!(
        counts.iter().all(|c| c.as_int() <= 2),
        "no edge shared by three faces"
    );
    assert!(
        rm.face_normals().iter().all(|n| n.length() > 0.5),
        "no degenerate faces"
    );
}

#[test]
fn particles_interact() {
    let spread = |g: &Geometry| {
        let p = &g.points.as_ref().unwrap().positions;
        let c = p.iter().fold(Vector3::ZERO, |a, q| a + *q) * (1.0 / p.len() as f32);
        p.iter().map(|q| q.distance_to(c)).sum::<f32>() / p.len() as f32
    };
    // A cloud of points with random headings.
    let cloud = nodes::points(120, &Field::random_vector(-1.0, 1.0, 1), &0.05.into());
    let cloud = nodes::store_named_attribute(
        &cloud,
        Domain::Point,
        "velocity",
        &Field::random_vector(-1.0, 1.0, 2),
    );
    let heading = |g: &Geometry| {
        let p = g.points.as_ref().unwrap();
        let v: Vec<Vector3> = (0..p.positions.len())
            .map(|i| p.attributes["velocity"].get(i).as_vector().normalize())
            .collect();
        (v.iter().fold(Vector3::ZERO, |a, x| a + *x) * (1.0 / v.len() as f32)).length()
    };
    // Flocking: headings line up.
    let flock = particles::Interaction::Flock {
        radius: 2.0,
        separation: 0.1,
        alignment: 2.0,
        cohesion: 0.2,
        max_speed: 2.0,
    };
    let mut f = cloud.clone();
    for _ in 0..30 {
        f = particles::integrate(&particles::interact(&f, &flock, 0.05, &1.0.into()), 0.05);
    }
    assert!(
        heading(&f) > heading(&cloud) + 0.3,
        "aligned {} from {}",
        heading(&f),
        heading(&cloud)
    );
    // A fluid clump spreads under pressure, and reports its density.
    let clump = nodes::points(200, &Field::random_vector(-0.1, 0.1, 5), &0.05.into());
    let clump = nodes::store_named_attribute(
        &clump,
        Domain::Point,
        "velocity",
        &Field::vector(0.0, 0.0, 0.0),
    );
    let probe = particles::interact(
        &clump,
        &particles::Interaction::Fluid {
            radius: 0.2,
            rest_density: 0.0,
            stiffness: 0.0,
            viscosity: 0.0,
        },
        0.0,
        &1.0.into(),
    );
    let dens: Vec<f32> = (0..200)
        .map(|i| {
            probe.points.as_ref().unwrap().attributes["density"]
                .get(i)
                .as_float()
        })
        .collect();
    let crowded = dens.iter().sum::<f32>() / 200.0;
    let fluid = particles::Interaction::Fluid {
        radius: 0.2,
        rest_density: crowded * 0.2,
        stiffness: 1.0,
        viscosity: 0.02,
    };
    let mut w = clump.clone();
    for _ in 0..20 {
        w = particles::integrate(&particles::interact(&w, &fluid, 0.01, &1.0.into()), 0.01);
    }
    assert!(
        spread(&w) > spread(&clump) * 1.3,
        "spread {} from {}",
        spread(&w),
        spread(&clump)
    );
    assert!(w
        .points
        .as_ref()
        .unwrap()
        .positions
        .iter()
        .all(|q| q.x.is_finite()));
    // Repel: none left as close as they started.
    let tight = nodes::points(40, &Field::random_vector(-0.05, 0.05, 9), &0.05.into());
    let tight = nodes::store_named_attribute(
        &tight,
        Domain::Point,
        "velocity",
        &Field::vector(0.0, 0.0, 0.0),
    );
    let mut r = tight.clone();
    for _ in 0..40 {
        r = particles::integrate(
            &particles::interact(
                &r,
                &particles::Interaction::Repel {
                    radius: 0.2,
                    strength: 20.0,
                },
                0.02,
                &1.0.into(),
            ),
            0.02,
        );
    }
    let min_gap = |g: &Geometry| {
        let p = &g.points.as_ref().unwrap().positions;
        let mut m = f32::MAX;
        for a in 0..p.len() {
            for b in a + 1..p.len() {
                m = m.min(p[a].distance_to(p[b]));
            }
        }
        m
    };
    assert!(
        min_gap(&r) > min_gap(&tight) * 3.0,
        "{} from {}",
        min_gap(&r),
        min_gap(&tight)
    );
}

#[cfg(feature = "render")]
#[test]
fn volumes_as_bricks_sort_piece_by_piece() {
    // A ring of fog: the middle of its box is empty.
    let ring = nodes::volume_cube(
        &Field::formula("clamp((0.2 - abs(length(vec(x, 0, z)) - 0.6)) * 8 - abs(y) * 6, 0, 1)")
            .unwrap(),
        Vector3::ONE * -1.0,
        Vector3::ONE,
        48,
    )
    .unwrap();
    let look = VolumeLook::default();
    let at = Vector3::new(3.0, 0.0, 0.0);
    let bricks = ring.volume_objects(&look, 8, at);
    let most = 8 * 8 * 8;
    assert!(
        !bricks.is_empty() && bricks.len() < most,
        "{} of {most} bricks kept: the empty ones skipped",
        bricks.len()
    );
    let one = ring.volume_mesh(&look).unwrap();
    let pos = &one.geometry.get_attribute("position").unwrap().array;
    let (lo, hi) = pos.chunks(3).fold(
        (Vector3::ONE * f32::MAX, Vector3::ONE * f32::MIN),
        |(a, b), p| {
            let v = Vector3::new(p[0], p[1], p[2]);
            (a.min(v), b.max(v))
        },
    );
    let mesh_of = |o: &crate::core::Object3D| match &o.kind {
        crate::core::ObjectKind::Mesh(m) => m.clone(),
        _ => panic!("not a mesh"),
    };
    let shared = match &*mesh_of(&bricks[0]).material {
        crate::materials::Material::Shader(s) => s.volume_maps[0].clone(),
        _ => unreachable!(),
    };
    for o in &bricks {
        let mesh = mesh_of(o);
        // Each stands at its own centre (what transparent sorting uses),
        // its box round that, inside the whole volume's box.
        let p = &mesh.geometry.get_attribute("position").unwrap().array;
        let (blo, bhi) = p.chunks(3).fold(
            (Vector3::ONE * f32::MAX, Vector3::ONE * f32::MIN),
            |(a, b), q| {
                let v = Vector3::new(q[0], q[1], q[2]);
                (a.min(v), b.max(v))
            },
        );
        assert!(
            (blo + bhi).length() < 1e-4,
            "geometry centred on the object"
        );
        let c = o.position - at;
        assert!((c + blo).x >= lo.x - 1e-4 && (c + bhi).x <= hi.x + 1e-4);
        match &*mesh.material {
            crate::materials::Material::Shader(m) => {
                assert!(
                    std::sync::Arc::ptr_eq(&m.volume_maps[0], &shared),
                    "one texture shared"
                );
            }
            other => panic!("{other:?}"),
        }
    }
    // Every brick shares one shader: valid with storage buffers and in
    // WebGL2's shape.
    if let crate::materials::Material::Shader(m) = &*mesh_of(&bricks[0]).material {
        m.validate(true).expect("valid WGSL");
        m.validate(false).expect("valid WGSL for WebGL2");
    }
    // The middle of the ring has no brick.
    assert!(bricks.iter().all(|o| (o.position - at).length() > 0.2));
}

#[test]
fn curve_to_mesh_carries_attributes() {
    // A three-point path with a point attribute, a curve attribute and a
    // radius; a square profile numbering its points.
    let mut path = Curves::single(
        vec![
            Vector3::ZERO,
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 2.0, 0.0),
        ],
        false,
    );
    path.point_attributes
        .insert("w".into(), Column::Float(vec![10.0, 20.0, 30.0].into()));
    path.point_attributes
        .insert("radius".into(), Column::Float(vec![1.0, 0.5, 0.25].into()));
    path.point_attributes
        .insert("shared".into(), Column::Float(vec![1.0; 3].into()));
    path.curve_attributes
        .insert("cid".into(), Column::Int(vec![5].into()));
    let mut square = Curves::single(
        vec![
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        ],
        true,
    );
    square
        .point_attributes
        .insert("u".into(), Column::Int(vec![0, 1, 2, 3].into()));
    square
        .point_attributes
        .insert("shared".into(), Column::Float(vec![9.0; 4].into()));
    let g = nodes::curve_to_mesh(
        &Geometry::from_curves(path.clone()),
        Some(&Geometry::from_curves(square)),
        true,
    );
    let m = mesh(&g);
    assert_eq!(m.positions.len(), 12);
    for p in 0..12 {
        let (ring, q) = (p / 4, p % 4);
        // The ring's height says which path point it came from.
        let k = m.positions[p].y.round() as usize;
        assert_eq!(k, ring);
        assert_eq!(
            m.point_attributes["w"].get(p).as_float(),
            [10.0, 20.0, 30.0][k]
        );
        assert_eq!(m.point_attributes["cid"].get(p).as_int(), 5);
        assert_eq!(m.point_attributes["u"].get(p).as_int(), q as i32);
        assert_eq!(
            m.point_attributes["shared"].get(p).as_float(),
            1.0,
            "the path wins over the profile"
        );
    }
    assert!(
        !m.point_attributes.contains_key("radius"),
        "the curve's settings stay behind"
    );
    // Corners take the attributes through the mesh, so the rendered
    // buffer has them too.
    assert!(g.to_buffer_geometry().get_attribute("w").is_some());
    // Without a profile: a line of points, one per path point.
    let line = nodes::curve_to_mesh(&Geometry::from_curves(path), None, false);
    let w = &mesh(&line).point_attributes["w"];
    assert_eq!(
        (0..w.len())
            .map(|i| w.get(i).as_float())
            .collect::<Vec<_>>(),
        vec![10.0, 20.0, 30.0]
    );
}

#[test]
fn curve_to_mesh_sweeps_a_bezier_profile_as_its_shape() {
    use super::curve_types::{set_spline_type, CurveType};
    let path = nodes::curve_line(Vector3::ZERO, Vector3::new(0.0, 1.0, 0.0));
    let square = nodes::curve_circle(4, 1.0);
    let round = set_spline_type(&square, &true.into(), CurveType::Bezier);
    let evaluated = super::curve_types::poly(&round)
        .curves
        .as_ref()
        .unwrap()
        .positions
        .len();
    assert!(
        evaluated > 4,
        "a Bézier circle evaluates to more than its 4 control points"
    );
    let g = nodes::curve_to_mesh(&path, Some(&round), false);
    assert_eq!(mesh(&g).positions.len(), 2 * evaluated);
}

/// The node editors' palette (`catalog.json` here and in
/// `web/geometry-nodes/`, both made from this crate's docs by
/// `scripts/geometry-nodes-catalog.py`) names only node types that exist,
/// with outputs they have — and the two copies agree.
#[test]
fn the_editor_catalog_matches_the_nodes() {
    let text = include_str!("catalog.json");
    // The browser editor's copy, where the repository has it (a published
    // crate leaves web/ out).
    if let Ok(web) = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/web/geometry-nodes/catalog.json"
    )) {
        assert_eq!(
            web, text,
            "web/geometry-nodes/catalog.json is out of step: run scripts/geometry-nodes-catalog.py"
        );
    }
    let catalog = crate::loaders::json::parse(text).expect("catalog JSON");
    let entries = catalog.as_array().expect("an array");
    assert!(entries.len() > 150);
    let mut wrong = Vec::new();
    for e in entries {
        let kind = e.get("type").and_then(|t| t.as_str()).unwrap();
        // A node behind a feature exists only with it.
        if let Some(feature) = e.get("feature").and_then(|f| f.as_str()) {
            let on = feature == "bvh-csg" && cfg!(feature = "bvh-csg");
            if !on {
                continue;
            }
        }
        // Some nodes' outputs follow an input (Domain Size's, its
        // component): check the node exists, not each output.
        let vary = e.get("outputsVary").is_some();
        let outputs: Vec<&str> = e
            .get("outputs")
            .and_then(|o| o.as_array())
            .unwrap()
            .iter()
            .filter_map(|o| o.as_str())
            .collect();
        for out in &outputs {
            let mut tree = NodeTree::new();
            tree.add("n", kind, &[]);
            tree.set_output("n", Some(out));
            if let Err(err) = tree.evaluate()
                && (err.contains("no node type") || (!vary && err.contains("has no output")))
            {
                wrong.push(format!("{kind}.{out}: {err}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} catalogue entries do not match:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The operators build the fields the methods do.
#[test]
fn field_operators_match_methods() {
    let n = Field::noise(Field::Position, 2.0);
    assert_eq!(
        Field::Position + n.clone() * 0.3,
        Field::Position.add(n.clone().mul(0.3))
    );
    assert_eq!(Field::Index - 1, Field::Index.sub(1));
    assert_eq!(n.clone() / 2.0, n.clone().div(2.0));
    assert_eq!(-n.clone(), Field::unary(Unary::Negate, n));
}

/// A NaN thickness makes no wireframe rather than a panic.
#[test]
fn wireframe_with_nan_thickness() {
    let cube = nodes::mesh_cube(Vector3::ONE);
    let _ = modeling::wireframe(&cube, f32::NAN, 6, true);
    let _ = modeling::wireframe(&cube, f32::NAN, 6, false);
}

/// Evaluates a field on one point at the origin.
fn at_origin(f: &Field) -> Value {
    let cloud = PointCloud {
        positions: vec![Vector3::ZERO].into(),
        ..Default::default()
    };
    f.evaluate(&field::PointContext(&cloud))[0]
}

/// A field node out of a tree: the tree's nodes, then `out` as a field.
fn tree_field(nodes: &str, out: &str, socket: &str) -> Field {
    let t = NodeTree::from_json(&format!(
        r#"{{"nodes": [{nodes}], "output": {{"node": "{out}", "socket": "{socket}"}}}}"#
    ))
    .unwrap();
    match t
        .evaluate_group(&std::collections::BTreeMap::new())
        .unwrap()
        .into_iter()
        .find(|(k, _)| k == "Geometry")
        .map(|(_, s)| s)
    {
        Some(tree::Socket::Field(f)) => f,
        other => panic!("{out}.{socket} is not a field: {other:?}"),
    }
}

fn close(a: Vector3, b: Vector3) -> bool {
    (a - b).length() < 1e-4
}

#[test]
fn rotation_nodes() {
    use std::f32::consts::FRAC_PI_2;
    let turn = format!(
        r#"{{"id": "r", "type": "AxisAngleToRotation", "inputs": {{"Axis": [0, 1, 0], "Angle": {FRAC_PI_2}}}}}"#
    );
    // A quarter turn about +Y takes +X to −Z.
    let v = tree_field(
        &format!(
            r#"{turn}, {{"id": "v", "type": "RotateVector", "inputs": {{"Vector": [1, 0, 0], "Rotation": {{"node": "r"}}}}}}"#
        ),
        "v",
        "Vector",
    );
    assert!(
        close(at_origin(&v).as_vector(), Vector3::new(0.0, 0.0, -1.0)),
        "{:?}",
        at_origin(&v)
    );
    // Its angle and axis come back.
    let a = tree_field(
        &format!(
            r#"{turn}, {{"id": "a", "type": "RotationToAxisAngle", "inputs": {{"Rotation": {{"node": "r"}}}}}}"#
        ),
        "a",
        "Angle",
    );
    assert!((at_origin(&a).as_float() - FRAC_PI_2).abs() < 1e-5);
    // Euler to rotation and back.
    let e = tree_field(
        r#"{"id": "q", "type": "EulerToRotation", "inputs": {"Euler": [0.3, -0.7, 1.1]}}, {"id": "e", "type": "RotationToEuler", "inputs": {"Rotation": {"node": "q"}}}"#,
        "e",
        "Euler",
    );
    assert!(
        close(at_origin(&e).as_vector(), Vector3::new(0.3, -0.7, 1.1)),
        "{:?}",
        at_origin(&e)
    );
    // +Y aligned to +X: all the way, then half.
    for (factor, want) in [
        (1.0, Vector3::new(1.0, 0.0, 0.0)),
        (0.5, Vector3::new(1.0, 1.0, 0.0).normalize()),
    ] {
        let up = tree_field(
            &format!(
                r#"{{"id": "al", "type": "AlignRotationToVector", "inputs": {{"Vector": [1, 0, 0], "Factor": {factor}}}}}, {{"id": "v", "type": "RotateVector", "inputs": {{"Vector": [0, 1, 0], "Rotation": {{"node": "al"}}}}}}"#
            ),
            "v",
            "Vector",
        );
        assert!(
            close(at_origin(&up).as_vector(), want),
            "factor {factor}: {:?}",
            at_origin(&up)
        );
    }
    // About a pivot only: +Y toward (1, 1, 1) turning about Z lands in the
    // XY plane, at 45°.
    let p = tree_field(
        r#"{"id": "al", "type": "AlignRotationToVector", "inputs": {"Vector": [1, 1, 1], "Pivot Axis": "Z"}}, {"id": "v", "type": "RotateVector", "inputs": {"Vector": [0, 1, 0], "Rotation": {"node": "al"}}}"#,
        "v",
        "Vector",
    );
    assert!(
        close(
            at_origin(&p).as_vector(),
            Vector3::new(1.0, 1.0, 0.0).normalize()
        ),
        "{:?}",
        at_origin(&p)
    );
    // Mix: half of a quarter turn is an eighth.
    let half = Field::Mix(
        std::sync::Arc::new(Field::from(0.5)),
        std::sync::Arc::new(Field::Constant(Value::Rotation(
            crate::math::Quaternion::IDENTITY,
        ))),
        std::sync::Arc::new(Field::Constant(Value::Rotation(
            crate::math::Quaternion::from_axis_angle(Vector3::UP, FRAC_PI_2),
        ))),
    );
    let q = at_origin(&half).as_rotation();
    assert!(
        close(
            Vector3::new(1.0, 0.0, 0.0).apply_quaternion(q),
            Vector3::new(1.0, 0.0, -1.0).normalize()
        ),
        "{q:?}"
    );
}

/// Instances turned by an aligned rotation point exactly along the vector,
/// straight down included, where an Euler round trip loses its way.
#[test]
fn instances_take_rotations_as_they_are() {
    let points = nodes::points(3, &Field::vector(0.0, 0.0, 0.0), &Field::from(0.1));
    for dir in [
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(0.3, 0.2, -0.9).normalize(),
        Vector3::new(1e-4, 1.0, 0.0).normalize(),
    ] {
        let rot = Field::function(functions::Function::Rotation {
            op: functions::RotationOp::Align {
                axis: 1,
                pivot: None,
            },
            inputs: vec![
                std::sync::Arc::new(Field::Constant(Value::Rotation(
                    crate::math::Quaternion::IDENTITY,
                ))),
                std::sync::Arc::new(Field::from(1.0)),
                std::sync::Arc::new(Field::from(dir)),
            ],
        });
        let inst = nodes::instance_on_points(
            &points,
            &true.into(),
            &nodes::mesh_cube(Vector3::ONE),
            &rot,
            &Field::vector(1.0, 1.0, 1.0),
        );
        let m = inst.instances.unwrap().transforms[0];
        let up = Vector3::new(m.elements[4], m.elements[5], m.elements[6]);
        assert!(close(up, dir), "{dir:?} → {up:?}");
    }
}

#[test]
fn rotation_attributes_survive_a_bake() {
    let mut cloud = PointCloud {
        positions: vec![Vector3::ZERO, Vector3::ONE].into(),
        ..Default::default()
    };
    let qs = vec![
        crate::math::Quaternion::IDENTITY,
        crate::math::Quaternion::from_axis_angle(Vector3::UP, 0.7),
    ];
    cloud
        .attributes
        .insert("orient".into(), Column::Rotation(qs.into()));
    let g = Geometry::from_points(cloud);
    assert_eq!(bake::decode(&bake::encode(&g)).unwrap(), g);
}

/// Subdivision Surface against Blender's own modifier (OpenSubdiv), from
/// `tests/subdivision_fixtures`: the creases given as fields on positions,
/// as a node tree would give them, and the boundary rule as the node's menu.
#[test]
fn subdivision_surface_matches_blender() {
    let root = crate::loaders::json::parse(include_str!(
        "../../tests/subdivision_fixtures/blender.json"
    ))
    .unwrap();
    let nums = |v: &crate::loaders::json::Value| -> Vec<f32> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_number().unwrap() as f32)
            .collect()
    };
    let p = || Field::Position;
    let near = |f: Field, v: f32| f.clone().gt(v - 0.01).mul(f.lt(v + 0.01));
    // Each case's creases, as fields that pick out the same edges and points.
    let creases = |name: &str| -> Option<(Field, Field)> {
        let zero = || Field::from(0.0);
        Some(match name {
            "cube" | "grid_smooth_boundary" | "grid_keep_corners" | "sheet_ngon" => {
                (zero(), zero())
            }
            // The top ring: edges whose middle is at z = 1.
            "cube_half_ring" => (near(p().z(), 1.0).mul(0.5), zero()),
            "house" => (near(p().z(), 1.0).mul(0.75), zero()),
            // The edge (−1, −1, 1)–(1, −1, 1).
            "cube_hard_edge" => (near(p().y(), -1.0).mul(near(p().z(), 1.0)), zero()),
            // The three edges into (1, 1, 1): middles with coordinates summing to 2.
            "cube_triple_crease" => (
                near(p().x().add(p().y()).add(p().z()), 2.0).mul(0.7),
                zero(),
            ),
            "cube_soft_corner" => (
                zero(),
                near(p().x().add(p().y()).add(p().z()), 3.0).mul(0.4),
            ),
            "cube_hard_corner" => (zero(), near(p().x().add(p().y()).add(p().z()), 3.0)),
            _ => return None,
        })
    };
    let mut checked = Vec::new();
    for case in root.get("cases").unwrap().as_array().unwrap() {
        let name = case.get("name").unwrap().as_str().unwrap();
        let Some((edge, vertex)) = creases(name) else {
            continue;
        };
        let pos = nums(case.get("positions").unwrap());
        let counts = nums(case.get("counts").unwrap());
        let indices = nums(case.get("indices").unwrap());
        let mut faces = Vec::new();
        let mut at = 0;
        for &n in &counts {
            faces.push(
                indices[at..at + n as usize]
                    .iter()
                    .map(|&i| i as u32)
                    .collect(),
            );
            at += n as usize;
        }
        let cage = Mesh::new(
            pos.chunks(3)
                .map(|c| Vector3::new(c[0], c[1], c[2]))
                .collect(),
            &faces,
        );
        let g = Geometry {
            mesh: Some(cage),
            ..Default::default()
        };
        let levels = case.get("levels").unwrap().as_number().unwrap() as u32;
        let keep = case.get("keep_corners").unwrap().as_bool().unwrap();
        let out = nodes::subdivision_surface_with(&g, levels, &edge, &vertex, keep);
        let ours = &mesh(&out).positions;
        let theirs: Vec<Vector3> = nums(case.get("points").unwrap())
            .chunks(3)
            .map(|c| Vector3::new(c[0], c[1], c[2]))
            .collect();
        let nearest = |a: Vector3, set: &[Vector3]| {
            set.iter()
                .map(|b| (a - *b).length())
                .fold(f32::INFINITY, f32::min)
        };
        let worst = theirs
            .iter()
            .map(|&a| nearest(a, ours))
            .chain(ours.iter().map(|&a| nearest(a, &theirs)))
            .fold(0.0f32, f32::max);
        assert_eq!(ours.len(), theirs.len(), "{name}: point count");
        assert!(worst < 3e-5, "{name}: {worst} from Blender");
        checked.push(name.to_string());
    }
    assert_eq!(checked.len(), 10, "{checked:?}");
}

/// A node's settings take what other nodes work out, not just constants.
#[test]
fn settings_take_computed_values() {
    let run = |setting: &str| {
        let json = format!(
            r#"{{"inputs": {{"Width": 3.0}}, "nodes": [
              {{"id": "half", "type": "Math", "inputs": {{"Operation": "Multiply", "A": {{"group": "Width"}}, "B": 0.5}}}},
              {{"id": "end", "type": "CombineXYZ", "inputs": {{"X": {{"node": "half"}}, "Y": 2.0, "Z": 0.0}}}},
              {{"id": "position", "type": "Position"}},
              {{"id": "line", "type": "CurveLine", "inputs": {{"Start": [0, 0, 0], "End": {setting}}}}}],
              "output": {{"node": "line"}}}}"#
        );
        NodeTree::from_json(&json).unwrap().evaluate()
    };
    let line = run(r#"{"node": "end"}"#).unwrap();
    let points = super::sample::all_positions(&line);
    assert_eq!(points.last(), Some(&Vector3::new(1.5, 2.0, 0.0)));
    // What varies from point to point has no one value to give.
    let error = run(r#"{"node": "position"}"#).unwrap_err();
    assert!(error.contains("\"End\" must be a value"), "{error}");
}

/// An infinite radius asks for more voxels than there may be.
#[test]
fn infinite_radii_are_refused() {
    let points = nodes::mesh_grid(1.0, 1.0, 2, 2);
    for r in [f32::INFINITY, f32::MAX] {
        assert!(nodes::points_to_volume(&points, 0.1, &r.into()).is_err());
        assert!(super::sdf::points_to_sdf(&points, &r.into(), 0.1, 3).is_err());
    }
}
