//! VEX wrangles and Copy to Points, checked against values worked out by
//! hand or by brute force, not against the interpreter itself.

use super::geometry::Datum;
use super::houdini::copy_to_points;
use super::vex::{self, wrangle, Channels, Program, RunOver};
use super::*;
use crate::math::{Quaternion, Vector3};

fn mesh(g: &Geometry) -> &Mesh {
    g.mesh.as_ref().expect("a mesh")
}

fn floats(c: &Column) -> Vec<f32> {
    (0..c.len()).map(|i| c.get(i).as_float()).collect()
}

fn close(a: Vector3, b: Vector3) -> bool {
    (a - b).length() < 1e-5
}

/// A point cloud of the given positions.
fn cloud(pts: &[Vector3]) -> Geometry {
    Geometry::from_points(PointCloud {
        positions: pts.to_vec().into(),
        attributes: Attributes::new(),
    })
}

/// One float a Detail wrangle works out into the point attribute `out` of
/// a one-point cloud.
fn detail_value(code: &str) -> Result<Value, String> {
    let g = wrangle(
        &cloud(&[Vector3::ZERO]),
        RunOver::Detail,
        &format!("{code}\nsetpointattrib(0, \"out\", 0, result);"),
    )?;
    Ok(g.points.unwrap().attributes["out"].get(0))
}

#[test]
fn the_language_computes_as_c_does() {
    let f = |code: &str| {
        detail_value(code)
            .unwrap_or_else(|e| panic!("{code}: {e}"))
            .as_float()
    };
    // Integer arithmetic truncates; mixed promotes; VEX divides by zero
    // to zero.
    assert_eq!(f("int result = 7 / 2;"), 3.0);
    assert_eq!(f("float result = 7 / 2.0;"), 3.5);
    assert_eq!(f("int result = -7 % 3;"), -1.0);
    assert_eq!(f("float result = 1.0 / 0;"), 0.0);
    assert_eq!(f("float result = 2 ^ 10;"), 1024.0);
    // Precedence and short circuits.
    assert_eq!(f("float result = 1 + 2 * 3 - 4 / 2;"), 5.0);
    assert_eq!(
        f("int n = 0; int result = (n != 0 && 10 / n > 1) ? 1 : 2;"),
        2.0
    );
    // Loops: sum of 1..=100, odd numbers only via continue, early break.
    assert_eq!(
        f("int result = 0; for (int i = 1; i <= 100; i++) result += i;"),
        5050.0
    );
    assert_eq!(f("int result = 0; for (int i = 0; i < 10; i++) { if (i % 2 == 0) continue; result += i; }"), 25.0);
    assert_eq!(
        f("int result = 0; while (1) { result++; if (result == 7) break; }"),
        7.0
    );
    assert_eq!(
        f("int result = 0; do { result += 2; } while (result < 9);"),
        10.0
    );
    // Functions, recursion included.
    assert_eq!(f("int fact(int n) { if (n <= 1) return 1; return n * fact(n - 1); }\nint result = fact(6);"), 720.0);
    assert_eq!(
        f("float sq(float x) { return x * x; }\nfloat result = sq(3) + sq(0.5);"),
        9.25
    );
    // Arrays: append, index from the end, foreach with an index, sort.
    assert_eq!(
        f("int a[] = {5, 1, 4}; append(a, 9); int result = a[-1] + len(a);"),
        13.0
    );
    assert_eq!(
        f("float result = 0; foreach (int k; float v; {10, 20, 30, 40}) result += k * v;"),
        200.0
    );
    assert_eq!(
        f("int a[] = sort({3, 1, 2}); int result = a[0] * 100 + a[1] * 10 + a[2];"),
        123.0
    );
    assert_eq!(
        f("int a[]; a[3] = 7; int result = len(a) * 10 + a[3];"),
        47.0
    );
    // Vectors: components, swizzle-free writes, dot and cross.
    assert_eq!(
        f("vector v = {1, 2, 3}; v.y = 10; float result = v.x + v.y + v.z;"),
        14.0
    );
    assert_eq!(
        f("float result = dot(cross({1, 0, 0}, {0, 1, 0}), {0, 0, 5});"),
        5.0
    );
    assert_eq!(f("vector v = set(3, 4, 0); float result = length(v);"), 5.0);
    assert_eq!(
        f("vector v = {1, 2, 3} * {2, 2, 2} - 1; float result = v.z;"),
        5.0
    );
    // Typed locals convert on assignment, as VEX does.
    assert_eq!(f("int result = 3.9;"), 3.0);
    // fit, clamp, smooth.
    assert_eq!(f("float result = fit(5, 0, 10, 100, 200);"), 150.0);
    assert_eq!(f("float result = fit(50, 0, 10, 100, 200);"), 200.0);
    assert_eq!(f("float result = efit(20, 0, 10, 0, 1);"), 2.0);
    assert_eq!(f("float result = smooth(0, 1, 0.5);"), 0.5);
    // Strings.
    assert_eq!(
        f("string s = sprintf(\"%d-%s\", 42, \"x\"); int result = strlen(s);"),
        4.0
    );
    assert_eq!(f("int result = atoi(\"12\" + \"3\");"), 123.0);
    // Quaternions: a quarter turn about +Y takes +Z to +X.
    let x = f("vector4 q = quaternion(radians(90), {0, 1, 0}); vector p = qrotate(q, {0, 0, 1}); float result = p.x;");
    assert!((x - 1.0).abs() < 1e-5, "{x}");
    let y =
        f("vector4 q = dihedral({1, 0, 0}, {0, 1, 0}); float result = qrotate(q, {1, 0, 0}).y;");
    assert!((y - 1.0).abs() < 1e-5, "{y}");
}

#[test]
fn rand_and_noise_are_functions_of_their_argument() {
    let f = |code: &str| detail_value(code).unwrap().as_float();
    let a = f("float result = rand(3.5);");
    assert_eq!(a, f("float result = rand(3.5);"));
    assert_ne!(a, f("float result = rand(3.25);"));
    assert_ne!(a, f("float result = rand(3.5, 1);"), "the seed changes it");
    assert!((0.0..1.0).contains(&a));
    // Points with the same position get the same noise and different
    // ptnums different rand.
    let g = wrangle(
        &cloud(&[Vector3::new(0.3, 0.1, 0.0), Vector3::new(0.3, 0.1, 0.0)]),
        RunOver::Points,
        "@n = noise(@P * 3); @r = rand(@ptnum);",
    )
    .unwrap();
    let p = g.points.unwrap();
    let (n, r) = (floats(&p.attributes["n"]), floats(&p.attributes["r"]));
    assert_eq!(n[0], n[1]);
    assert_ne!(r[0], r[1]);
}

#[test]
fn point_wrangles_read_and_write_attributes() {
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let code = "
        // Houdini's names: Cd is color.
        float h = @P.x * 0.5;
        @P.y = h;
        @Cd = set(h, 0, 1 - h);
        i@even = @ptnum % 2 == 0;
        @count = @numpt;
    ";
    let g = wrangle(&grid, RunOver::Points, code).unwrap();
    let m = mesh(&g);
    for (i, p) in m.positions.iter().enumerate() {
        assert!((p.y - p.x * 0.5).abs() < 1e-6);
        let c = m.point_attributes["color"].get(i).as_vector();
        assert!(close(c, Vector3::new(p.x * 0.5, 0.0, 1.0 - p.x * 0.5)));
        assert_eq!(
            m.point_attributes["even"].get(i).as_int(),
            (i % 2 == 0) as i32
        );
        assert_eq!(m.point_attributes["count"].get(i).as_float(), 25.0);
    }
    assert!(
        matches!(m.point_attributes["even"], Column::Int(_)),
        "i@ makes an int"
    );
    // Faces are untouched.
    assert_eq!(m.faces_len(), 16);
}

#[test]
fn other_elements_read_as_they_were_before_the_wrangle() {
    // Each point takes its neighbour's x: reads of other points see the
    // input, not what earlier points wrote.
    let line = cloud(&[
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(2.0, 0.0, 0.0),
    ]);
    let g = wrangle(
        &line,
        RunOver::Points,
        "int next = (@ptnum + 1) % @numpt; @P.x = point(0, \"P\", next).x;",
    )
    .unwrap();
    let xs: Vec<f32> = g.points.unwrap().positions.iter().map(|p| p.x).collect();
    assert_eq!(xs, vec![1.0, 2.0, 0.0]);
}

#[test]
fn primitive_and_vertex_wrangles() {
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    // Faces: centroid, point count and the sum of the point numbers.
    let g = wrangle(
        &grid,
        RunOver::Primitives,
        "@cx = @P.x; int pts[] = primpoints(0, @primnum); @n = len(pts); @s = sum(pts);",
    )
    .unwrap();
    let m = mesh(&g);
    for f in 0..m.faces_len() {
        let pts = m.face(f);
        let cx = pts.iter().map(|&v| m.positions[v as usize].x).sum::<f32>() / pts.len() as f32;
        assert!((m.face_attributes["cx"].get(f).as_float() - cx).abs() < 1e-6);
        assert_eq!(m.face_attributes["n"].get(f).as_int(), 4);
        assert_eq!(
            m.face_attributes["s"].get(f).as_int(),
            pts.iter().sum::<u32>() as i32
        );
    }
    // Corners: each knows its point.
    let g = wrangle(&grid, RunOver::Vertices, "@pt = @ptnum; @face = @primnum;").unwrap();
    let m = mesh(&g);
    for f in 0..m.faces_len() {
        for c in m.corner_range(f) {
            assert_eq!(
                m.corner_attributes["pt"].get(c).as_int(),
                m.corner_verts[c] as i32
            );
            assert_eq!(m.corner_attributes["face"].get(c).as_int(), f as i32);
        }
    }
    // @P is only written on points.
    let e = wrangle(&grid, RunOver::Primitives, "@P = {0, 0, 0};").unwrap_err();
    assert!(e.contains("line 1") && e.contains("@P"), "{e}");
}

#[test]
fn detail_wrangles_build_geometry_from_nothing() {
    // A polyline spiral of 50 points.
    let code = "
        int pts[];
        for (int i = 0; i < 50; i++) {
            float a = i * 0.25;
            append(pts, addpoint(0, set(cos(a), i * 0.02, sin(a))));
        }
        addprim(0, \"polyline\", pts);
    ";
    let g = wrangle(&Geometry::default(), RunOver::Detail, code).unwrap();
    let c = g.curves.as_ref().expect("curves");
    assert_eq!((c.curves_len(), c.positions.len()), (1, 50));
    assert!(!c.cyclic[0]);
    assert!(close(
        c.positions[49],
        Vector3::new((49.0f32 * 0.25).cos(), 0.98, (49.0f32 * 0.25).sin())
    ));
    assert!(
        g.mesh.is_none() && g.points.is_none(),
        "points a primitive took are not left loose"
    );

    // A quad and a triangle sharing an edge: a mesh of 5 points.
    let code = "
        int a = addpoint(0, {0, 0, 0});
        int b = addpoint(0, {1, 0, 0});
        int c = addpoint(0, {1, 0, 1});
        int d = addpoint(0, {0, 0, 1});
        int e = addpoint(0, {2, 0, 0.5});
        addprim(0, \"poly\", a, b, c, d);
        int t = addprim(0, \"poly\");
        addvertex(0, t, b);
        addvertex(0, t, e);
        addvertex(0, t, c);
        setprimattrib(0, \"kind\", t, 2);
    ";
    let g = wrangle(&Geometry::default(), RunOver::Detail, code).unwrap();
    let m = mesh(&g);
    assert_eq!((m.positions.len(), m.faces_len()), (5, 2));
    assert_eq!(m.face(1), &[1, 4, 2]);
    assert_eq!(floats(&m.face_attributes["kind"]), vec![0.0, 2.0]);
}

#[test]
fn wrangles_delete_and_copy_points() {
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    // Points with x > 0.4 go, and the faces using them.
    let g = wrangle(
        &grid,
        RunOver::Points,
        "if (@P.x > 0.4) removepoint(0, @ptnum);",
    )
    .unwrap();
    let m = mesh(&g);
    assert_eq!(m.positions.len(), 15);
    assert_eq!(m.faces_len(), 8);
    assert!(m.positions.iter().all(|p| p.x <= 0.4));
    // Faces whose centre is left of 0 go, with the points only they used.
    let g = wrangle(
        &grid,
        RunOver::Primitives,
        "if (@P.x < 0) removeprim(0, @primnum, 1);",
    )
    .unwrap();
    let m = mesh(&g);
    assert_eq!(m.faces_len(), 8);
    assert_eq!(m.positions.len(), 15);
    // A point added as a copy of another carries its attributes.
    let tagged = wrangle(
        &cloud(&[Vector3::new(1.0, 2.0, 3.0)]),
        RunOver::Points,
        "@tag = 7;",
    )
    .unwrap();
    let g = wrangle(
        &tagged,
        RunOver::Points,
        "int n = addpoint(0, @ptnum); setpointattrib(0, \"P\", n, {0, 5, 0}, \"add\");",
    )
    .unwrap();
    let p = g.points.unwrap();
    assert_eq!(
        p.positions,
        vec![Vector3::new(1.0, 2.0, 3.0), Vector3::new(1.0, 7.0, 3.0)]
    );
    assert_eq!(floats(&p.attributes["tag"]), vec![7.0, 7.0]);
}

#[test]
fn groups_are_selections() {
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let g = wrangle(&grid, RunOver::Points, "@group_right = @P.x > 0;").unwrap();
    let m = mesh(&g);
    assert!(
        matches!(m.point_attributes["right"], Column::Bool(_)),
        "a group is a boolean attribute"
    );
    // Read back by another wrangle, as Houdini's group functions do, and
    // through Delete Geometry as a Blender selection.
    let g2 = wrangle(
        &g,
        RunOver::Points,
        "@inside = inpointgroup(0, \"right\", @ptnum); @again = @group_right;",
    )
    .unwrap();
    let m2 = mesh(&g2);
    for i in 0..m2.positions.len() {
        let want = (m2.positions[i].x > 0.0) as i32;
        assert_eq!(m2.point_attributes["inside"].get(i).as_int(), want);
        assert_eq!(m2.point_attributes["again"].get(i).as_int(), want);
    }
    let kept = nodes::delete_geometry(&g, Domain::Point, &Field::attribute("right"));
    assert!(mesh(&kept).positions.iter().all(|p| p.x <= 0.0));
}

#[test]
fn nearpoints_matches_brute_force() {
    let pts: Vec<Vector3> = (0..400u32)
        .map(|i| {
            Vector3::new(
                field::hash01(i, 1, 0),
                field::hash01(i, 1, 1),
                field::hash01(i, 1, 2),
            )
        })
        .collect();
    let g = wrangle(
        &cloud(&pts),
        RunOver::Points,
        "int near[] = nearpoints(0, @P, 0.15, 6); @first = near[1]; @count = len(near); @closest = nearpoint(0, @P + {0.01, 0, 0});",
    )
    .unwrap();
    let p = g.points.unwrap();
    for (i, &q) in pts.iter().enumerate() {
        let mut by_dist: Vec<(f32, usize)> = pts
            .iter()
            .enumerate()
            .map(|(j, &r)| ((r - q).length_sq(), j))
            .collect();
        by_dist.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let within: Vec<usize> = by_dist
            .iter()
            .filter(|d| d.0 <= 0.15 * 0.15)
            .map(|d| d.1)
            .take(6)
            .collect();
        assert_eq!(
            p.attributes["count"].get(i).as_int(),
            within.len() as i32,
            "point {i}"
        );
        if within.len() > 1 {
            assert_eq!(
                p.attributes["first"].get(i).as_int(),
                within[1] as i32,
                "point {i}"
            );
        }
        let probe = q + Vector3::new(0.01, 0.0, 0.0);
        let best = pts
            .iter()
            .enumerate()
            .min_by(|a, b| {
                (*a.1 - probe)
                    .length_sq()
                    .total_cmp(&(*b.1 - probe).length_sq())
            })
            .unwrap()
            .0;
        assert_eq!(
            p.attributes["closest"].get(i).as_int(),
            best as i32,
            "point {i}"
        );
    }
}

#[test]
fn neighbours_follow_edges() {
    // A 3×3-point grid: the middle point has four neighbours, a corner two.
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let g = wrangle(&grid, RunOver::Points, "@nb = neighbourcount(0, @ptnum);").unwrap();
    let m = mesh(&g);
    for (i, p) in m.positions.iter().enumerate() {
        let edges = m
            .edges()
            .iter()
            .filter(|e| e[0] as usize == i || e[1] as usize == i)
            .count();
        assert_eq!(
            m.point_attributes["nb"].get(i).as_int(),
            edges as i32,
            "point {i} at {p:?}"
        );
    }
}

#[test]
fn normals_read_computed_and_write_through() {
    let grid = nodes::mesh_grid(2.0, 2.0, 3, 3);
    let g = wrangle(
        &grid,
        RunOver::Points,
        "@ny = @N.y; if (@ptnum == 0) @N = {1, 0, 0};",
    )
    .unwrap();
    let m = mesh(&g);
    assert!(
        floats(&m.point_attributes["ny"])
            .iter()
            .all(|y| (y - 1.0).abs() < 1e-5),
        "a grid faces +Y"
    );
    let n = &m.point_attributes["normal"];
    assert!(close(n.get(0).as_vector(), Vector3::new(1.0, 0.0, 0.0)));
    assert!(
        close(n.get(1).as_vector(), Vector3::UP),
        "unwritten normals keep their computed value"
    );
}

#[test]
fn curves_and_instances() {
    let curve = nodes::curve_line(Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0));
    let g = wrangle(&curve, RunOver::Points, "@P.y = @ptnum;").unwrap();
    assert_eq!(g.curves.as_ref().unwrap().positions[1].y, 1.0);
    let g = wrangle(
        &curve,
        RunOver::Primitives,
        "@len = distance(point(0, \"P\", 0), point(0, \"P\", 1));",
    )
    .unwrap();
    assert_eq!(
        g.curves.as_ref().unwrap().curve_attributes["len"]
            .get(0)
            .as_float(),
        1.0
    );
    // Instances run as points: @P is the translation.
    let inst = nodes::instance_on_points(
        &cloud(&[Vector3::new(1.0, 0.0, 0.0), Vector3::new(2.0, 0.0, 0.0)]),
        &true.into(),
        &nodes::mesh_cube(Vector3::ONE),
        &Field::vector(0.0, 0.0, 0.0),
        &Field::from(1.0),
    );
    let g = wrangle(&inst, RunOver::Instances, "@P.y += 5; @k = @ptnum;").unwrap();
    let i = g.instances.as_ref().unwrap();
    assert_eq!(i.transforms[1].elements[12..15], [2.0, 5.0, 0.0]);
    assert_eq!(i.attributes["k"].get(1).as_int(), 1);
}

#[test]
fn errors_say_where_and_never_hang() {
    let grid = nodes::mesh_grid(1.0, 1.0, 2, 2);
    let e = wrangle(&grid, RunOver::Points, "@a = 1;\n@b = sin(;").unwrap_err();
    assert!(e.starts_with("line 2, column 10"), "{e}");
    let e = wrangle(&grid, RunOver::Points, "@a = frobnicate(1);").unwrap_err();
    assert!(e.contains("unknown function \"frobnicate\""), "{e}");
    let e = wrangle(&grid, RunOver::Points, "float x = 1;\nfloat x = 2;").unwrap_err();
    assert!(
        e.contains("line 2") && e.contains("already declared"),
        "{e}"
    );
    let e = wrangle(&grid, RunOver::Points, "while (1) { }").unwrap_err();
    assert!(e.contains("never ends") && e.contains("(point 0)"), "{e}");
    let e = wrangle(
        &grid,
        RunOver::Points,
        "int f(int n) { return f(n + 1); }\n@x = f(0);",
    )
    .unwrap_err();
    assert!(e.contains("deep"), "{e}");
    let e = wrangle(
        &grid,
        RunOver::Points,
        "if (@ptnum == 2) error(\"bad point %d\", @ptnum);",
    )
    .unwrap_err();
    assert!(e.contains("bad point 2") && e.contains("(point 2)"), "{e}");
    // One attribute is one type.
    let e = wrangle(&grid, RunOver::Points, "s@a = \"text\"; f@a = 1;").unwrap_err();
    assert!(e.contains("is used as a"), "{e}");
    let e = wrangle(&grid, RunOver::Points, "@P = \"text\";").unwrap_err();
    assert!(e.contains("line 1"), "{e}");
    // Deep nesting is an error, not a stack overflow.
    let deep = format!("float x = {}1{};", "(".repeat(5000), ")".repeat(5000));
    assert!(wrangle(&grid, RunOver::Points, &deep)
        .unwrap_err()
        .contains("nested"));
}

#[test]
fn second_inputs_and_parameters() {
    let a = cloud(&[Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0)]);
    let b = cloud(&[Vector3::new(0.0, 3.0, 0.0), Vector3::new(0.0, 4.0, 0.0)]);
    let mut ch = Channels::default();
    ch.values.insert("amp".into(), Value::Float(2.0));
    let p =
        Program::parse("@P += point(1, \"P\", @ptnum) * chf(\"amp\"); @m = npoints(1);").unwrap();
    let g = p.run(&a, RunOver::Points, &[b], &ch).unwrap();
    let pc = g.points.unwrap();
    assert_eq!(
        pc.positions,
        vec![Vector3::new(0.0, 6.0, 0.0), Vector3::new(1.0, 8.0, 0.0)]
    );
    assert_eq!(pc.attributes["m"].get(0).as_int(), 2);
    assert!(p
        .run(&a, RunOver::Points, &[], &ch)
        .unwrap_err()
        .contains("input 1 is not connected"));

    // In a tree: Houdini's node names, parameters as inputs, a group input.
    let src = r#"{
        "inputs": {"Turns": 3},
        "nodes": [
            {"id": "spiral", "type": "DetailWrangle", "inputs": {"Count": 40, "Turns": {"group": "Turns"},
             "Snippet": "int n = chi('Count'); int pts[]; for (int i = 0; i < n; i++) { float a = i * chf('Turns') * 6.2831853 / n; append(pts, addpoint(0, set(cos(a), i * 0.05, sin(a)))); } addprim(0, 'polyline', pts);"}},
            {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.1, 0.1, 0.1]}},
            {"id": "copies", "type": "CopyToPoints", "inputs": {"Geometry": {"node": "cube"}, "Points": {"node": "spiral"}}}
        ],
        "output": {"node": "copies"}
    }"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    assert_eq!(mesh(&g).faces_len(), 40 * 6);
    let wr = r#"{"nodes": [{"id": "g", "type": "MeshGrid"}, {"id": "w", "type": "AttributeWrangle", "inputs": {"Geometry": {"node": "g"}, "Run Over": "Primitives", "Snippet": "@area = 1;"}}], "output": {"node": "w"}}"#;
    let g = NodeTree::from_json(wr).unwrap().evaluate().unwrap();
    assert!(mesh(&g).face_attributes.contains_key("area"));
}

#[test]
fn copy_to_points_follows_houdinis_attributes() {
    // The copy is one point at +Z (a degenerate triangle's corner), so
    // where it lands shows the copy's +Z axis.
    let marker = Geometry::from_mesh(Mesh::new(
        vec![
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::ZERO,
            Vector3::new(0.0, 1.0, 0.0),
        ],
        &[vec![0, 1, 2]],
    ));
    let tip = |g: &Geometry, copy: usize| mesh(g).positions[copy * 3];
    let up_tip = |g: &Geometry, copy: usize| mesh(g).positions[copy * 3 + 2];

    let mut pts = PointCloud {
        positions: vec![Vector3::new(5.0, 0.0, 0.0), Vector3::new(0.0, 5.0, 0.0)].into(),
        attributes: Attributes::new(),
    };
    // N alone: +Z along N, +Y kept up where it can be.
    pts.attributes.insert(
        "normal".into(),
        Column::Vector(vec![Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, -1.0)].into()),
    );
    pts.attributes
        .insert("pscale".into(), Column::Float(vec![2.0, 1.0].into()));
    pts.attributes.insert(
        "color".into(),
        Column::Vector(vec![Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)].into()),
    );
    let g = copy_to_points(&marker, &Geometry::from_points(pts.clone()), false);
    assert!(
        close(tip(&g, 0), Vector3::new(7.0, 0.0, 0.0)),
        "{:?}",
        tip(&g, 0)
    );
    assert!(
        close(up_tip(&g, 0), Vector3::new(5.0, 2.0, 0.0)),
        "+Y stays up: {:?}",
        up_tip(&g, 0)
    );
    assert!(close(tip(&g, 1), Vector3::new(0.0, 5.0, -1.0)));
    let c = &mesh(&g).point_attributes["color"];
    assert!(
        close(c.get(0).as_vector(), Vector3::new(1.0, 0.0, 0.0))
            && close(c.get(3).as_vector(), Vector3::new(0.0, 1.0, 0.0))
    );
    assert!(
        !mesh(&g).point_attributes.contains_key("pscale"),
        "placing attributes stay behind"
    );

    // orient wins over N: a quarter turn about +X takes +Z to −Y.
    let q = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2);
    pts.attributes.insert(
        "orient".into(),
        Column::Color(vec![[q.x, q.y, q.z, q.w]; 2].into()),
    );
    let g = copy_to_points(&marker, &Geometry::from_points(pts.clone()), false);
    assert!(
        close(tip(&g, 1), Vector3::new(0.0, 4.0, 0.0)),
        "{:?}",
        tip(&g, 1)
    );

    // scale and trans; pivot lands on the point.
    let mut p2 = PointCloud {
        positions: vec![Vector3::ZERO].into(),
        attributes: Attributes::new(),
    };
    p2.attributes.insert(
        "scale".into(),
        Column::Vector(vec![Vector3::new(1.0, 1.0, 3.0)].into()),
    );
    p2.attributes.insert(
        "trans".into(),
        Column::Vector(vec![Vector3::new(0.0, 0.0, 1.0)].into()),
    );
    p2.attributes.insert(
        "pivot".into(),
        Column::Vector(vec![Vector3::new(0.0, 0.0, 1.0)].into()),
    );
    let g = copy_to_points(&marker, &Geometry::from_points(p2), false);
    assert!(
        close(tip(&g, 0), Vector3::new(0.0, 0.0, 1.0)),
        "the pivot (the tip) lands on P + trans: {:?}",
        tip(&g, 0)
    );
    assert!(close(mesh(&g).positions[1], Vector3::new(0.0, 0.0, -2.0)));

    // Packed: instances, which realise to the same.
    let packed = copy_to_points(&marker, &Geometry::from_points(pts.clone()), true);
    assert_eq!(packed.instances.as_ref().unwrap().len(), 2);
    let real = nodes::realize_instances(&packed);
    let direct = copy_to_points(&marker, &Geometry::from_points(pts), false);
    assert_eq!(mesh(&real).positions, mesh(&direct).positions);
}

#[test]
fn copies_onto_points_a_wrangle_oriented() {
    // The usual Houdini chain: scatter, orient and size in a wrangle,
    // copy.
    let ground = nodes::mesh_grid(4.0, 4.0, 2, 2);
    let pts = nodes::distribute_points_on_faces(&ground, 5.0, None, 3);
    let pts = wrangle(&pts, RunOver::Points, "@pscale = fit01(rand(@ptnum), 0.5, 1.5); p@orient = quaternion(rand(@ptnum + 0.5) * 6.28, {0, 1, 0});").unwrap();
    let n = pts.points.as_ref().unwrap().positions.len();
    assert!(n > 20);
    let copies = copy_to_points(&nodes::mesh_cube(Vector3::ONE), &pts, false);
    let m = mesh(&copies);
    assert_eq!(m.faces_len(), n * 6);
    // Each cube's size is its pscale.
    let ps = floats(&pts.points.as_ref().unwrap().attributes["pscale"]);
    let areas = m.face_areas();
    for (k, &s) in ps.iter().enumerate() {
        let a: f32 = areas[k * 6..k * 6 + 6].iter().sum();
        assert!(
            (a - 6.0 * s * s).abs() < 1e-3 * a,
            "copy {k}: area {a}, pscale {s}"
        );
    }
}

/// A small generator for the fuzz tests: the same cases every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// Runs code every way it can run and fails, naming the code, if it
/// panics; errors are fine.
fn survives(code: &str, geometry: &Geometry) {
    for over in [RunOver::Points, RunOver::Primitives, RunOver::Detail] {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = Program::parse(code).map(|p| {
                p.run(
                    geometry,
                    over,
                    std::slice::from_ref(geometry),
                    &Channels::default(),
                )
            });
        }));
        assert!(r.is_ok(), "panicked on {over:?}: {code}");
    }
}

#[test]
fn every_function_takes_any_arguments_without_panicking() {
    let values = [
        "0",
        "-1",
        "7",
        "2.5",
        "-1e30",
        "1e30",
        "-2147483647 - 1",
        "{1, 2, 3}",
        "{0, 0, 0, 1}",
        "{1, 2}",
        "\"P\"",
        "\"Cd\"",
        "\"\"",
        "\"%d %f %s %5.2g %\"",
        "arr",
        "farr",
        "sarr",
        "s",
        "v",
        "q",
        "@ptnum",
        "@P",
        "-@numpt",
    ];
    let decls = "int arr[] = {3, 1, 2, 5, 4, 0}; float farr[] = {0.5, -2}; string sarr[] = {\"b\", \"a\"}; string s = \"x\"; vector v = {1, -2, 3}; vector4 q = {0, 0, 0, 1};";
    let grid = nodes::mesh_grid(1.0, 1.0, 3, 3);
    let mut rng = Lcg(1);
    for &(name, lo, hi) in vex::FUNCTIONS.iter().chain(vex::MUTATING) {
        let mutating = vex::MUTATING.iter().any(|m| m.0 == name);
        for n in lo..=hi.min(5) {
            for _ in 0..12 {
                let mut args: Vec<&str> = (0..n).map(|_| values[rng.next(values.len())]).collect();
                if mutating {
                    args[0] = ["arr", "farr", "sarr", "s", "v"][rng.next(5)];
                }
                survives(&format!("{decls}\nr = {name}({});", args.join(", ")), &grid);
            }
        }
    }
}

#[test]
fn random_code_never_panics() {
    let words = [
        "@P",
        "@Cd",
        "@N",
        "@ptnum",
        "@numpt",
        "@group_a",
        "f@x",
        "v@y",
        "p@orient",
        "i@k",
        "@primnum",
        "x",
        "y",
        "P",
        "N",
        "a",
        "b",
        "arr",
        "int",
        "float",
        "vector",
        "string",
        "int[]",
        "if",
        "else",
        "foreach",
        "return",
        "break",
        "continue",
        "=",
        "+=",
        "-=",
        "*=",
        "/=",
        "%=",
        "++",
        "--",
        "+",
        "-",
        "*",
        "/",
        "%",
        "^",
        "==",
        "!=",
        "<",
        ">",
        "&&",
        "||",
        "!",
        "?",
        ":",
        "(",
        ")",
        "{",
        "}",
        "[",
        "]",
        ",",
        ";",
        ".",
        ".x",
        ".w",
        "0",
        "1",
        "-1",
        "2.5",
        "1e9",
        "\"P\"",
        "\"a\"",
        "addpoint(0, @P)",
        "addprim(0, \"poly\", 0, 1, 2)",
        "removepoint(0, @ptnum)",
        "removeprim(0, 0, 1)",
        "setpointattrib(0, \"a\", 3, 1)",
        "point(0, \"P\", 99)",
        "nearpoints(0, @P, 1)",
        "primpoints(0, 0)",
        "neighbours(0, 0)",
        "len(arr)",
        "append(arr, 1)",
        "sin",
        "max",
        "set",
        "quaternion",
        "noise",
        "rand",
    ];
    let grid = nodes::mesh_grid(1.0, 1.0, 3, 3);
    let mut rng = Lcg(7);
    for _ in 0..3000 {
        let n = 1 + rng.next(24);
        let code: Vec<&str> = (0..n).map(|_| words[rng.next(words.len())]).collect();
        survives(
            &format!(
                "int arr[] = {{1, 2}}; float a = 1; vector b = {{0, 1, 0}};\n{}",
                code.join(" ")
            ),
            &grid,
        );
    }
}

#[test]
fn matrices_transform_row_vectors_as_vex_does() {
    let v = |code: &str| {
        let g = wrangle(&cloud(&[Vector3::ZERO]), RunOver::Points, code)
            .unwrap_or_else(|e| panic!("{code}: {e}"));
        g.points.unwrap().attributes["out"].get(0).as_vector()
    };
    // A quarter turn about +Y, as a matrix3 from the quaternion, takes +Z
    // to +X like qrotate.
    assert!(close(
        v("matrix3 m = qconvert(quaternion(radians(90), {0, 1, 0})); v@out = {0, 0, 1} * m;"),
        Vector3::new(1.0, 0.0, 0.0)
    ));
    // maketransform(z, y, t): +Z to z, +Y to y, then moved.
    assert!(close(
        v("matrix m = maketransform({1, 0, 0}, {0, 1, 0}, {1, 2, 3}); v@out = {0, 0, 1} * m;"),
        Vector3::new(2.0, 2.0, 3.0)
    ));
    // Row vectors: a * b applies a first. Scale by 2, then move by +X.
    assert!(close(
        v("matrix s = maketransform(0, 0, {0, 0, 0}, {0, 0, 0}, {2, 2, 2}); matrix t = maketransform(0, 0, {1, 0, 0}, {0, 0, 0}); v@out = {1, 1, 1} * (s * t);"),
        Vector3::new(3.0, 2.0, 2.0)
    ));
    // invert, determinant, transpose, ident.
    assert!(close(v("matrix m = maketransform(0, 0, {1, 2, 3}, {30, 40, 50}, {2, 3, 4}); v@out = ({5, 6, 7} * m) * invert(m);"), Vector3::new(5.0, 6.0, 7.0)));
    assert!(close(
        v("matrix3 m = 2; v@out = set(determinant(m), determinant(ident()), 0);"),
        Vector3::new(8.0, 1.0, 0.0)
    ));
    assert!(close(v("matrix3 r = qconvert(quaternion(0.7, {1, 2, 3})); v@out = ({1, 2, 3} * r) * transpose(r);"), Vector3::new(1.0, 2.0, 3.0)));
    // Houdini's XYZ Euler order: X turned first. +Y turned 90° about X is
    // +Z, then 90° about Y is +X.
    assert!(close(
        v("v@out = qrotate(eulertoquaternion(radians({90, 90, 0}), 0), {0, 1, 0});"),
        Vector3::new(1.0, 0.0, 0.0)
    ));
    assert!(close(
        v("v@out = {0, 1, 0} * maketransform(0, 0, {0, 0, 0}, {90, 90, 0});"),
        Vector3::new(1.0, 0.0, 0.0)
    ));
    assert!(close(
        v("v@out = {0, 1, 0} * qconvert(quaternion(maketransform({0, 0, 1}, {1, 0, 0})));"),
        Vector3::new(1.0, 0.0, 0.0)
    ));
    // Arrays of four-vectors have no attribute type.
    let e = wrangle(
        &cloud(&[Vector3::ZERO]),
        RunOver::Points,
        "vector4 q[] = array({0, 0, 0, 1}); @m = q;",
    )
    .unwrap_err();
    assert!(e.contains("attributes are not supported"), "{e}");
}

#[test]
fn instances_expose_their_transform() {
    let inst = nodes::instance_on_points(
        &cloud(&[Vector3::ZERO, Vector3::new(5.0, 0.0, 0.0)]),
        &true.into(),
        &nodes::mesh_cube(Vector3::ONE),
        &Field::vector(0.0, 0.0, 0.0),
        &Field::from(1.0),
    );
    let g = wrangle(&inst, RunOver::Instances, "if (@ptnum == 1) @transform = maketransform(0, 0, {1, 2, 3}, {0, 90, 0}, {2, 2, 2}); @tx = getcomp(@transform, 3, 0);").unwrap();
    let i = g.instances.as_ref().unwrap();
    let want = crate::math::Matrix4::compose(
        Vector3::new(1.0, 2.0, 3.0),
        Quaternion::from_axis_angle(Vector3::UP, std::f32::consts::FRAC_PI_2),
        Vector3::new(2.0, 2.0, 2.0),
    );
    assert!(
        i.transforms[1]
            .elements
            .iter()
            .zip(want.elements)
            .all(|(a, b)| (a - b).abs() < 1e-5),
        "{:?}",
        i.transforms[1].elements
    );
    assert_eq!(
        i.transforms[0],
        inst.instances.as_ref().unwrap().transforms[0]
    );
    assert_eq!(
        floats(&i.attributes["tx"]),
        vec![0.0, 1.0],
        "the translation row reads back"
    );
}

#[test]
fn written_parameters_go_back_to_the_caller() {
    let f = |code: &str| {
        detail_value(code)
            .unwrap_or_else(|e| panic!("{code}: {e}"))
            .as_float()
    };
    assert_eq!(
        f("void bump(float x) { x += 1; }\nfloat result = 1; bump(result); bump(result);"),
        3.0
    );
    assert_eq!(f("void fill(int n; int out[]) { for (int i = 0; i < n; i++) append(out, i * i); }\nint a[]; fill(4, a); int result = a[3] + len(a);"), 13.0);
    // Into a vector's component.
    assert_eq!(f("void twice(float x) { x *= 2; }\nvector v = {1, 2, 3}; twice(v.z); float result = v.z;"), 6.0);
    // A parameter only read is not a write: @P passed in a primitive run.
    let grid = nodes::mesh_grid(1.0, 1.0, 2, 2);
    assert!(wrangle(
        &grid,
        RunOver::Primitives,
        "float px(vector p) { return p.x; }\n@x = px(@P);"
    )
    .is_ok());
}

#[test]
fn xyzdist_and_primuv_agree() {
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let probe = cloud(&[
        Vector3::new(0.2, 0.5, 0.1),
        Vector3::new(-0.7, -0.3, 0.45),
        Vector3::new(3.0, 0.0, 0.0),
    ]);
    let p = Program::parse("int pr; vector uv; @d = xyzdist(1, @P, pr, uv); @pr = pr; @back = primuv(1, \"P\", pr, uv);").unwrap();
    let g = p
        .run(
            &probe,
            RunOver::Points,
            std::slice::from_ref(&grid),
            &Channels::default(),
        )
        .unwrap();
    let a = &g.points.as_ref().unwrap().attributes;
    let d = floats(&a["d"]);
    assert!(
        (d[0] - 0.5).abs() < 1e-5 && (d[1] - 0.3).abs() < 1e-5 && (d[2] - 2.0).abs() < 1e-5,
        "{d:?}"
    );
    for (k, want) in [
        Vector3::new(0.2, 0.0, 0.1),
        Vector3::new(-0.7, 0.0, 0.45),
        Vector3::new(1.0, 0.0, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            close(a["back"].get(k).as_vector(), want),
            "probe {k}: {:?}",
            a["back"].get(k).as_vector()
        );
        assert!(a["pr"].get(k).as_int() >= 0);
    }
    // On a line, u runs 0 to 1 along it.
    let line = nodes::curve_line(Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0));
    let p = Program::parse("int pr; vector uv; @d = xyzdist(1, @P, pr, uv); @u = uv.x;").unwrap();
    let g = p
        .run(
            &cloud(&[Vector3::new(0.3, 0.4, 0.0)]),
            RunOver::Points,
            &[line],
            &Channels::default(),
        )
        .unwrap();
    let a = &g.points.as_ref().unwrap().attributes;
    assert!(
        (a["d"].get(0).as_float() - 0.4).abs() < 1e-5
            && (a["u"].get(0).as_float() - 0.3).abs() < 1e-5
    );
    // primuv interpolates attributes too.
    let lifted = wrangle(&grid, RunOver::Points, "@h = @P.x;").unwrap();
    let p =
        Program::parse("int pr; vector uv; xyzdist(1, @P, pr, uv); @h = primuv(1, \"h\", pr, uv);")
            .unwrap();
    let g = p
        .run(&probe, RunOver::Points, &[lifted], &Channels::default())
        .unwrap();
    assert!((g.points.unwrap().attributes["h"].get(0).as_float() - 0.2).abs() < 1e-5);
}

#[test]
fn removing_a_point_leaves_its_polygons() {
    // A pentagon losing a point is a quad, keeping its corner attributes;
    // a triangle losing one is gone.
    let mut m = Mesh::new(
        vec![
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(1.5, 0.0, 1.0),
            Vector3::new(0.5, 0.0, 1.6),
            Vector3::new(-0.5, 0.0, 1.0),
            Vector3::new(2.0, 0.0, 0.0),
        ],
        &[vec![0, 1, 2, 3, 4], vec![1, 5, 2]],
    );
    m.corner_attributes.insert(
        "c".into(),
        Column::Int(vec![10, 11, 12, 13, 14, 20, 21, 22].into()),
    );
    let g = wrangle(
        &Geometry::from_mesh(m),
        RunOver::Detail,
        "removepoint(0, 3); removepoint(0, 5);",
    )
    .unwrap();
    let out = mesh(&g);
    assert_eq!(out.faces_len(), 1);
    assert_eq!(out.face(0).len(), 4);
    assert_eq!(
        (0..4)
            .map(|c| out.corner_attributes["c"].get(c).as_int())
            .collect::<Vec<_>>(),
        vec![10, 11, 12, 14]
    );
    assert_eq!(out.positions.len(), 4);
}

#[test]
fn simulators_give_wrangles_the_frame_and_time() {
    let src = r#"{"nodes": [{"id": "g", "type": "MeshGrid"}, {"id": "w", "type": "PointWrangle", "inputs": {"Geometry": {"node": "g"}, "Snippet": "@f = @Frame; @t = @Time; @dt = @TimeInc;"}}], "output": {"node": "w"}}"#;
    let tree = NodeTree::from_json(src).unwrap();
    let mut sim = tree.simulator();
    sim.step(0.5).unwrap();
    let g = sim.step(0.25).unwrap();
    let a = &mesh(&g).point_attributes;
    assert_eq!(
        (
            a["f"].get(0).as_float(),
            a["t"].get(0).as_float(),
            a["dt"].get(0).as_float()
        ),
        (2.0, 0.5, 0.25)
    );
    // Evaluated without a simulator: Houdini's frame 1 at time 0.
    let g = tree.evaluate().unwrap();
    assert_eq!(mesh(&g).point_attributes["f"].get(0).as_float(), 1.0);
}

#[test]
fn houdini_group_patterns_select() {
    let grid = nodes::mesh_grid(2.0, 2.0, 5, 5);
    let tagged = wrangle(
        &grid,
        RunOver::Points,
        "@group_top = @P.z > 0.4; @group_rim = abs(@P.x) > 0.9;",
    )
    .unwrap();
    let m = mesh(&tagged);
    let picked = |pattern: &str| -> Vec<usize> {
        let f = Field::group(pattern).unwrap_or_else(|e| panic!("{e}"));
        let ctx = field::MeshContext {
            mesh: m,
            domain: Domain::Point,
        };
        f.evaluate(&ctx)
            .iter()
            .enumerate()
            .filter(|(_, v)| v.as_bool())
            .map(|(i, _)| i)
            .collect()
    };
    let by = |want: &dyn Fn(usize, Vector3) -> bool| -> Vec<usize> {
        (0..m.positions.len())
            .filter(|&i| want(i, m.positions[i]))
            .collect()
    };
    assert_eq!(picked("top"), by(&|_, p| p.z > 0.4));
    assert_eq!(picked("*"), by(&|_, _| true));
    assert_eq!(picked("3 7-9"), vec![3, 7, 8, 9]);
    assert_eq!(picked("0-20:5"), vec![0, 5, 10, 15, 20]);
    assert_eq!(picked("@P.x>0.4"), by(&|_, p| p.x > 0.4));
    assert_eq!(picked("@ptnum<=2"), vec![0, 1, 2]);
    assert_eq!(
        picked("top ^rim"),
        by(&|_, p| p.z > 0.4 && p.x.abs() <= 0.9)
    );
    assert_eq!(picked("* ^top"), by(&|_, p| p.z <= 0.4));
    assert_eq!(picked("!top"), by(&|_, p| p.z <= 0.4));
    assert_eq!(
        picked("rim @P.z<-0.9"),
        by(&|_, p| p.x.abs() > 0.9 || p.z < -0.9)
    );
    assert!(Field::group("to*").unwrap_err().contains("wildcards"));
    assert!(Field::group("@P.q>1").is_err());
    // In a tree, a Selection given as text.
    let src = r#"{"nodes": [{"id": "g", "type": "MeshGrid", "inputs": {"Vertices X": 5, "Vertices Y": 5}},
        {"id": "d", "type": "DeleteGeometry", "inputs": {"Geometry": {"node": "g"}, "Selection": "@P.x>0.4"}}], "output": {"node": "d"}}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    assert!(mesh(&g).positions.iter().all(|p| p.x <= 0.4));
    let bad = r#"{"nodes": [{"id": "g", "type": "MeshGrid"}, {"id": "d", "type": "DeleteGeometry", "inputs": {"Geometry": {"node": "g"}, "Selection": "@P.x>>1"}}], "output": {"node": "d"}}"#;
    assert!(NodeTree::from_json(bad)
        .unwrap()
        .evaluate()
        .unwrap_err()
        .contains("d (DeleteGeometry)"));
}

// ---- Grasshopper's data trees, Unreal's partitions -------------------------

use super::data_tree::{self as dt, DataTree};

fn nums(t: &DataTree) -> Vec<(Vec<u32>, Vec<f32>)> {
    t.branches
        .iter()
        .map(|(p, v)| (p.clone(), v.iter().map(|x| x.as_float()).collect()))
        .collect()
}

fn list(v: &[f32]) -> DataTree {
    DataTree::list(v.iter().map(|x| Value::Float(*x)).collect())
}

#[test]
fn data_trees_match_lists_as_grasshopper_does() {
    // Longest list: the shorter list's last item is reused.
    let sum = dt::math("Add", &list(&[1.0, 2.0, 3.0]), &list(&[10.0, 20.0])).unwrap();
    assert_eq!(nums(&sum), vec![(vec![0], vec![11.0, 22.0, 23.0])]);
    // Branch by branch, the last branch reused; the paths of the input
    // with more branches.
    let two = DataTree {
        branches: vec![
            (vec![0, 0], vec![Value::Float(1.0)]),
            (vec![0, 1], vec![Value::Float(2.0), Value::Float(3.0)]),
        ],
    };
    let sum = dt::math("Multiply", &two, &list(&[10.0])).unwrap();
    assert_eq!(
        nums(&sum),
        vec![(vec![0, 0], vec![10.0]), (vec![0, 1], vec![20.0, 30.0])]
    );
    // Series and Range.
    let s = dt::series(
        &DataTree::item(Value::Float(0.0)),
        &DataTree::item(Value::Float(2.0)),
        &DataTree::item(Value::Int(4)),
    )
    .unwrap();
    assert_eq!(nums(&s), vec![(vec![0], vec![0.0, 2.0, 4.0, 6.0])]);
    let r = dt::range(
        &DataTree::item(Value::Float(0.0)),
        &DataTree::item(Value::Float(1.0)),
        &DataTree::item(Value::Int(4)),
    )
    .unwrap();
    assert_eq!(nums(&r)[0].1, vec![0.0, 0.25, 0.5, 0.75, 1.0]);
    // Graft, flatten, simplify.
    let g = dt::graft(&list(&[5.0, 6.0]));
    assert_eq!(
        nums(&g),
        vec![(vec![0, 0], vec![5.0]), (vec![0, 1], vec![6.0])]
    );
    assert_eq!(nums(&dt::flatten(&g)), vec![(vec![0], vec![5.0, 6.0])]);
    assert_eq!(
        nums(&dt::simplify(&g)),
        vec![(vec![0], vec![5.0]), (vec![1], vec![6.0])]
    );
    // Cross reference, holistic.
    let (a, b) = dt::cross_reference(&list(&[1.0, 2.0]), &list(&[7.0, 8.0, 9.0])).unwrap();
    assert_eq!(nums(&a)[0].1, vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
    assert_eq!(nums(&b)[0].1, vec![7.0, 8.0, 9.0, 7.0, 8.0, 9.0]);
    // Partition, shift, list item, reverse.
    assert_eq!(
        nums(&dt::partition(&list(&[1.0, 2.0, 3.0, 4.0, 5.0]), 2)),
        vec![
            (vec![0, 0], vec![1.0, 2.0]),
            (vec![0, 1], vec![3.0, 4.0]),
            (vec![0, 2], vec![5.0])
        ]
    );
    assert_eq!(
        nums(&dt::shift(&list(&[1.0, 2.0, 3.0]), 1, true))[0].1,
        vec![2.0, 3.0, 1.0]
    );
    assert_eq!(
        nums(&dt::shift(&list(&[1.0, 2.0, 3.0]), 1, false))[0].1,
        vec![2.0, 3.0]
    );
    assert_eq!(
        nums(&dt::shift(&list(&[1.0, 2.0, 3.0]), -1, false))[0].1,
        vec![1.0, 2.0]
    );
    let idx = DataTree::list(vec![Value::Int(-1), Value::Int(4)]);
    assert_eq!(
        nums(&dt::list_item(&list(&[1.0, 2.0, 3.0]), &idx, true).unwrap())[0].1,
        vec![3.0, 2.0]
    );
    assert_eq!(
        nums(&dt::list_item(&list(&[1.0, 2.0, 3.0]), &idx, false).unwrap())[0].1,
        vec![1.0, 3.0]
    );
    assert_eq!(nums(&dt::reverse(&list(&[1.0, 2.0])))[0].1, vec![2.0, 1.0]);
    // A cross reference past the limit is an error, not an allocation.
    let big = DataTree::list(vec![Value::Float(0.0); 1 << 12]);
    assert!(dt::cross_reference(&big, &big).is_err());
}

#[test]
fn a_grafted_series_makes_a_grid_of_curves() {
    // Grasshopper's first lesson: X grafted against Y gives a branch per X.
    let src = r#"{"nodes": [
        {"id": "xs", "type": "Series", "inputs": {"Start": 0, "Step": 1, "Count": 5}},
        {"id": "ys", "type": "Series", "inputs": {"Start": 0, "Step": 0.5, "Count": 4}},
        {"id": "gx", "type": "GraftTree", "inputs": {"Tree": {"node": "xs"}}},
        {"id": "pt", "type": "ConstructPoint", "inputs": {"X": {"node": "gx"}, "Z": {"node": "ys"}}},
        {"id": "lines", "type": "DataToCurves", "inputs": {"Points": {"node": "pt"}}},
        {"id": "count", "type": "ListLength", "inputs": {"List": {"node": "pt"}}},
        {"id": "tube", "type": "CurveToMesh", "inputs": {"Curve": {"node": "lines"}}}
    ], "output": {"node": "lines"}}"#;
    let g = NodeTree::from_json(src).unwrap().evaluate().unwrap();
    let c = g.curves.as_ref().expect("curves");
    assert_eq!(c.curves_len(), 5);
    for k in 0..5 {
        let pts: Vec<Vector3> = c.points(k).map(|i| c.positions[i]).collect();
        assert_eq!(
            pts,
            (0..4)
                .map(|j| Vector3::new(k as f32, 0.0, j as f32 * 0.5))
                .collect::<Vec<_>>()
        );
    }
    // A tree as the output is an error that says how to draw it.
    let mut t = NodeTree::from_json(src).unwrap();
    t.set_output("pt", None);
    assert!(t.evaluate().unwrap_err().contains("data tree"));
    // Back from geometry: a branch per curve.
    let back = dt::points_to_data(&g);
    assert_eq!(back.branches.len(), 5);
    assert_eq!(
        back.branches[2].1[3].as_vector(),
        Vector3::new(2.0, 0.0, 1.5)
    );
    // Onto points, with the branch each came from.
    let pts = dt::data_to_points(&back);
    assert_eq!(
        pts.points.as_ref().unwrap().attributes["branch"]
            .get(7)
            .as_int(),
        1
    );
    // As an attribute: one value per point, the last reused.
    let tagged = dt::data_to_attribute(
        &nodes::mesh_grid(1.0, 1.0, 2, 2),
        &list(&[1.0, 2.0]),
        "w",
        Domain::Point,
    );
    assert_eq!(
        floats(&mesh(&tagged).point_attributes["w"]),
        vec![1.0, 2.0, 2.0, 2.0]
    );
}

#[test]
fn partitions_generate_each_cell_on_its_own() {
    // A cell's body scatters three markers around each of its points,
    // offset by its seed. Adding points in a far cell leaves the others'
    // output exactly as it was.
    let tree = |extra: &str| {
        format!(
            r#"{{
            "groups": {{"Cell": {{
                "nodes": [
                    {{"id": "w", "type": "PointWrangle", "inputs": {{"Geometry": {{"group": "Points"}}, "Seed": {{"group": "Seed"}},
                      "Snippet": "@P.y = rand(chi('Seed')); @cell = chi('Seed');"}}}}
                ],
                "outputs": [{{"name": "Geometry", "node": "w"}}]
            }}}},
            "nodes": [
                {{"id": "pts", "type": "DetailWrangle", "inputs": {{"Snippet": "for (int i = 0; i < 40; i++) addpoint(0, set(rand(i) * 3, 0, rand(i + 0.5) * 3)); {extra}"}}}},
                {{"id": "part", "type": "Partition", "inputs": {{"Body": "Cell", "Points": {{"node": "pts"}}, "Cell Size": 1, "Seed": 7}}}}
            ],
            "output": {{"node": "part"}}
        }}"#
        )
    };
    let a = NodeTree::from_json(&tree("")).unwrap().evaluate().unwrap();
    let b = NodeTree::from_json(&tree("addpoint(0, {20.5, 0, 20.5});"))
        .unwrap()
        .evaluate()
        .unwrap();
    let (pa, pb) = (a.points.as_ref().unwrap(), b.points.as_ref().unwrap());
    assert_eq!(pa.positions.len(), 40);
    assert_eq!(pb.positions.len(), 41);
    // Every point of the first run is in the second, with the same height.
    for p in &pa.positions {
        assert!(
            pb.positions.iter().any(|q| (*q - *p).length() < 1e-6),
            "{p:?} changed"
        );
    }
    // Points in one cell share a seed; at least two cells differ.
    let cells: std::collections::BTreeSet<i32> = (0..pa.positions.len())
        .map(|i| pa.attributes["cell"].get(i).as_int())
        .collect();
    assert!(cells.len() > 3, "{} cells", cells.len());
    assert!(
        NodeTree::from_json(&tree("").replace("\"Cell Size\": 1", "\"Cell Size\": 0"))
            .unwrap()
            .evaluate()
            .unwrap_err()
            .contains("Cell Size")
    );
}

#[test]
fn large_runs_agree_with_the_formula_in_any_number_of_parts() {
    // 6400 points: enough to run in parts under the `parallel` feature.
    // Writes that only some elements (and so only some parts) make, a type
    // fixed by its first write, @P and reads of other points.
    // `@far` untyped: its type is its first write's in element order (0.5,
    // a float), so the run cannot be split; `f@far` can.
    let grid = nodes::mesh_grid(4.0, 4.0, 80, 80);
    for far in ["@far", "f@far"] {
        let code = format!(
            "if (@P.x > 1.0) {far} = 1; else if (@ptnum % 7 == 0) {far} = 0.5;
                f@y = @P.y = sin(@P.x * 3) * cos(@P.z * 2);
                f@next = point(0, \"P\", (@ptnum + 1) % @numpt).x;
                @Cd = set(@ptnum, 0, 0);"
        );
        let g = wrangle(&grid, RunOver::Points, &code).unwrap();
        let (m, src) = (mesh(&g), mesh(&grid));
        assert_eq!(m.positions.len(), 6400);
        for i in 0..m.positions.len() {
            let p = src.positions[i];
            let far = m.point_attributes["far"].get(i).as_float();
            let want = if p.x > 1.0 {
                1.0
            } else if i % 7 == 0 {
                0.5
            } else {
                0.0
            };
            assert_eq!(far, want, "point {i}");
            assert!(
                (m.positions[i].y - (p.x * 3.0).sin() * (p.z * 2.0).cos()).abs() < 1e-5,
                "point {i}"
            );
            assert_eq!(
                m.point_attributes["next"].get(i).as_float(),
                src.positions[(i + 1) % 6400].x
            );
            assert_eq!(m.point_attributes["color"].get(i).as_vector().x, i as f32);
        }
    }
    // An error names the first failing element, whichever part found it.
    let e = wrangle(
        &grid,
        RunOver::Points,
        "if (@ptnum >= 5000) error(\"stop\");",
    )
    .unwrap_err();
    assert!(e.contains("(point 5000)"), "{e}");
}

#[test]
fn decimate_gives_the_same_mesh_every_time() {
    // An icosphere has many edges of one collapse cost: ties once fell to
    // a hash map's order, which changes from map to map.
    let ball = nodes::ico_sphere(0.6, 3);
    let first = modeling::decimate(&ball, 0.12);
    for _ in 0..6 {
        assert_eq!(modeling::decimate(&ball, 0.12), first);
    }
}

#[test]
fn voronoi_fracture_gives_the_same_pieces_every_time() {
    // Clip's caps once walked their rings in a hash map's order, so the
    // cut faces were triangulated differently each run.
    let ball = nodes::uv_sphere(32, 16, 0.55);
    let seeds: Vec<Vector3> = (0..14u32)
        .map(|k| {
            Vector3::new(
                field::hash01(k, 5, 0),
                field::hash01(k, 5, 1),
                field::hash01(k, 5, 2),
            ) * 0.9
                - Vector3::new(0.45, 0.45, 0.45)
        })
        .collect();
    let first = nodes::voronoi_fracture(&ball, &seeds);
    for _ in 0..4 {
        assert_eq!(nodes::voronoi_fracture(&ball, &seeds), first);
    }
}

// ---- string, matrix, array and detail attributes ---------------------------

fn square() -> Geometry {
    Geometry::from_mesh(Mesh::new(
        vec![
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, 1.0),
        ],
        &[vec![0, 1, 2, 3]],
    ))
}

/// Text on points: written by one wrangle, read by the next.
#[test]
fn string_attributes_are_written_and_read() {
    let g = wrangle(
        &square(),
        RunOver::Points,
        r#"s@name = sprintf("corner_%d", @ptnum); @label = "untyped";"#,
    )
    .unwrap();
    let m = mesh(&g);
    let names: Vec<&str> = (0..4)
        .map(|i| m.point_attributes["name"].string(i).unwrap())
        .collect();
    assert_eq!(names, ["corner_0", "corner_1", "corner_2", "corner_3"]);
    // Without a type letter the attribute is what was written to it.
    assert_eq!(m.point_attributes["label"].string(2), Some("untyped"));

    // Read back, typed or not, and through point().
    let g = wrangle(
        &g,
        RunOver::Points,
        r#"@n = len(s@name); @same = @name == "corner_2";
           s@next = point(0, "name", (@ptnum + 1) % 4);"#,
    )
    .unwrap();
    let m = mesh(&g);
    assert_eq!(floats(&m.point_attributes["n"]), [8.0; 4]);
    assert_eq!(floats(&m.point_attributes["same"]), [0.0, 0.0, 1.0, 0.0]);
    assert_eq!(m.point_attributes["next"].string(3), Some("corner_0"));
    // And on primitives.
    let g = wrangle(&g, RunOver::Primitives, r#"s@kind = "quad";"#).unwrap();
    assert_eq!(mesh(&g).face_attributes["kind"].string(0), Some("quad"));
}

/// Matrices on points, by letter and by declaration.
#[test]
fn matrix_attributes_are_written_and_read() {
    let g = wrangle(
        &square(),
        RunOver::Points,
        "3@m = ident() * (@ptnum + 1);
         4@xf = maketransform(0, 0, set(@ptnum, 2, 3), set(0, 0, 0), set(1, 1, 1));",
    )
    .unwrap();
    let m = mesh(&g);
    match m.point_attributes["m"].datum(2) {
        Some(Datum::Matrix3(v)) => assert_eq!(*v, [3.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 3.0]),
        other => panic!("{other:?}"),
    }
    match m.point_attributes["xf"].datum(3) {
        // Row-major, translation in the last row.
        Some(Datum::Matrix4(v)) => assert_eq!(&v[12..15], &[3.0, 2.0, 3.0]),
        other => panic!("{other:?}"),
    }
    let g = wrangle(
        &g,
        RunOver::Points,
        "@det = determinant(3@m); v@moved = set(0, 0, 0) * 4@xf;",
    )
    .unwrap();
    let m = mesh(&g);
    assert_eq!(floats(&m.point_attributes["det"]), [1.0, 8.0, 27.0, 64.0]);
    assert!(close(
        m.point_attributes["moved"].get(1).as_vector(),
        Vector3::new(1.0, 2.0, 3.0)
    ));
}

/// Arrays on points.
#[test]
fn array_attributes_are_written_and_read() {
    let g = wrangle(
        &square(),
        RunOver::Points,
        r#"i[]@near = neighbours(0, @ptnum);
           f[]@weights = array(0.5, 1.5 + @ptnum);
           v[]@path = array(@P, @P + set(0, 1, 0));
           s[]@tags = array("a", sprintf("p%d", @ptnum));"#,
    )
    .unwrap();
    let m = mesh(&g);
    match m.point_attributes["near"].datum(0) {
        Some(Datum::Ints(v)) => {
            let mut v = v.to_vec();
            v.sort();
            assert_eq!(v, [1, 3]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        m.point_attributes["weights"].datum(2),
        Some(&Datum::Floats([0.5, 3.5].into()))
    );
    match m.point_attributes["tags"].datum(3) {
        Some(Datum::Strs(v)) => assert_eq!(&*v[1], "p3"),
        other => panic!("{other:?}"),
    }
    let g = wrangle(
        &g,
        RunOver::Points,
        r#"@count = len(i[]@near); @sum = f[]@weights[0] + f[]@weights[1];
           v@top = v[]@path[1]; @tagged = s[]@tags[1] == "p1";
           append(f[]@weights, 9.0);"#,
    )
    .unwrap();
    let m = mesh(&g);
    assert_eq!(floats(&m.point_attributes["count"]), [2.0; 4]);
    assert_eq!(floats(&m.point_attributes["sum"]), [2.0, 3.0, 4.0, 5.0]);
    assert!(close(
        m.point_attributes["top"].get(2).as_vector(),
        Vector3::new(1.0, 1.0, 1.0)
    ));
    assert_eq!(floats(&m.point_attributes["tagged"]), [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(
        m.point_attributes["weights"].datum(0),
        Some(&Datum::Floats([0.5, 1.5, 9.0].into()))
    );
}

/// The geometry's own attributes: a Detail wrangle's `@name`, and
/// `detail` and `setdetailattrib` from any other.
#[test]
fn detail_attributes_are_written_and_read() {
    let g = wrangle(
        &square(),
        RunOver::Detail,
        r#"i@count = npoints(0); s@label = "a square"; @size = 2.5; v@up = set(0, 1, 0);"#,
    )
    .unwrap();
    assert_eq!(g.detail["count"].get(0), Value::Int(4));
    assert_eq!(g.detail["label"].string(0), Some("a square"));
    assert_eq!(g.detail["up"].get(0), Value::Vector(Vector3::UP));
    // The points are as they were.
    assert_eq!(mesh(&g).positions.len(), 4);

    // Read from points; a missing one is 0.
    let g = wrangle(
        &g,
        RunOver::Points,
        r#"@c = detail(0, "count") + detail(0, "nothing"); s@l = detail(0, "label");
           @has = hasdetailattrib(0, "size") + 2 * hasdetailattrib(0, "nope")
                + 4 * haspointattrib(0, "P") + 8 * haspointattrib(0, "nope");
           setdetailattrib(0, "sum", @P.x + @P.z, "add");
           setdetailattrib(0, "last", @ptnum);"#,
    )
    .unwrap();
    let m = mesh(&g);
    assert_eq!(floats(&m.point_attributes["c"]), [4.0; 4]);
    assert_eq!(m.point_attributes["l"].string(1), Some("a square"));
    assert_eq!(floats(&m.point_attributes["has"]), [5.0; 4]);
    assert_eq!(g.detail["sum"].get(0).as_float(), 4.0);
    assert_eq!(g.detail["last"].get(0).as_int(), 3);
    // What was there stays.
    assert_eq!(g.detail["count"].get(0), Value::Int(4));

    // A Detail wrangle reads and changes its own.
    let g = wrangle(
        &g,
        RunOver::Detail,
        r#"@size *= 2; s@label += "!"; @count += 1;"#,
    )
    .unwrap();
    assert_eq!(g.detail["size"].get(0).as_float(), 5.0);
    assert_eq!(g.detail["label"].string(0), Some("a square!"));
    assert_eq!(g.detail["count"].get(0), Value::Int(5));
    // A point attribute of the same name is another thing.
    let g = wrangle(&g, RunOver::Points, "@size = 1;").unwrap();
    assert_eq!(g.detail["size"].get(0).as_float(), 5.0);
    assert_eq!(floats(&mesh(&g).point_attributes["size"]), [1.0; 4]);
}

/// Over a mesh and a point cloud at once, what one adds to the geometry's
/// attribute the other adds to.
#[test]
fn detail_attributes_span_components() {
    let mut g = square();
    g.points = cloud(&[Vector3::ZERO, Vector3::UP, Vector3::UP]).points;
    let g = wrangle(&g, RunOver::Points, r#"setdetailattrib(0, "n", 1, "add");"#).unwrap();
    assert_eq!(g.detail["n"].get(0).as_float(), 7.0);
    assert!(g.mesh.is_some() && g.points.is_some());
}

/// New points copy the text of the point they are made from, and such
/// attributes go through baking and joining.
#[test]
fn data_attributes_are_carried() {
    let g = wrangle(
        &square(),
        RunOver::Points,
        r#"s@name = sprintf("p%d", @ptnum); f[]@w = array(@ptnum);"#,
    )
    .unwrap();
    let g = wrangle(
        &g,
        RunOver::Detail,
        "addpoint(0, 2); addpoint(0, set(5, 5, 5));",
    )
    .unwrap();
    let m = mesh(&g);
    assert_eq!(m.positions.len(), 6);
    assert_eq!(m.point_attributes["name"].string(4), Some("p2"));
    assert_eq!(m.point_attributes["name"].string(5), Some(""));
    assert_eq!(
        m.point_attributes["w"].datum(5),
        Some(&Datum::Floats([].into()))
    );

    let mut g = g;
    g.detail.insert("title".into(), Column::strings(["a bake"]));
    assert_eq!(bake::decode(&bake::encode(&g)).unwrap(), g);

    // Joined to a mesh without them, the other's points have none.
    let joined = nodes::join(&[g.clone(), square()]);
    let m = mesh(&joined);
    assert_eq!(m.positions.len(), 10);
    assert_eq!(m.point_attributes["name"].string(1), Some("p1"));
    assert_eq!(m.point_attributes["name"].string(8), Some(""));
    // And the other way round.
    let joined = nodes::join(&[square(), g]);
    assert_eq!(mesh(&joined).point_attributes["name"].string(5), Some("p1"));
    assert_eq!(mesh(&joined).point_attributes["name"].string(0), Some(""));
}
