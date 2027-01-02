use super::*;
use crate::geometries::{BoxGeometry, SphereGeometry};
use crate::math::{Matrix4, Quaternion};

fn moved(g: &BufferGeometry, f: impl Fn(Vector3) -> Vector3) -> BufferGeometry {
    let all: Vec<Vector3> = g.positions().unwrap().map(f).collect();
    with_places(g, &all)
}

fn lumpy(radius: f32, across: usize) -> BufferGeometry {
    let g = SphereGeometry::new(radius, across, across * 2 / 3);
    moved(&g, |p| {
        p * (1.0 + 0.15 * (4.0 * p.x).sin() * (3.0 * p.y + 1.0).cos())
    })
}

fn sheet(y: f32) -> BufferGeometry {
    let mut g = BufferGeometry::new();
    let flat = vec![-2.0, y, -2.0, 2.0, y, -2.0, 2.0, y, 2.0, -2.0, y, 2.0];
    g.set_attribute("position", BufferAttribute::new(flat, 3));
    g.set_index(vec![0, 2, 1, 0, 3, 2]);
    g
}

fn pairs<'a>(
    a: &'a BufferGeometry,
    b: &'a BufferGeometry,
) -> impl Iterator<Item = (Vector3, Vector3)> + 'a {
    a.positions().unwrap().zip(b.positions().unwrap())
}

/// A surface moved, turned and scaled as a whole carries what is wrapped on
/// it the same way: nothing in the binding knows where the surface is.
#[test]
fn a_wrapped_mesh_follows_its_surface_as_a_whole() {
    let (body, coat) = (lumpy(1.0, 20), lumpy(1.1, 33));
    let wrap = Wrap::bind(&body, &coat).unwrap();
    for (a, b) in pairs(&wrap.apply(&body, &coat).unwrap(), &coat) {
        assert!((a - b).length() < 1e-5);
    }
    let q = Quaternion::from_euler_xyz(1.1, -0.4, 2.6).normalize();
    let m = Matrix4::compose(Vector3::new(4.0, -2.0, 1.0), q, Vector3::new(2.5, 2.5, 2.5));
    let there = moved(&body, |p| p.apply_matrix4(&m));
    for (a, b) in pairs(&wrap.apply(&there, &coat).unwrap(), &coat) {
        assert!((a - b.apply_matrix4(&m)).length() < 1e-4, "{a:?}");
    }
}

/// Where the surface bends, the mesh bends with it and keeps its distance.
#[test]
fn a_wrapped_mesh_keeps_its_distance_when_the_surface_bends() {
    let flat = {
        let mut g = BufferGeometry::new();
        let (n, mut at, mut index) = (40u32, Vec::new(), Vec::new());
        for j in 0..=1 {
            for i in 0..=n {
                at.extend([i as f32 / n as f32 * 3.0, 0.0, j as f32]);
            }
        }
        for i in 0..n {
            let (a, b) = (i, i + n + 1);
            index.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
        g.set_attribute("position", BufferAttribute::new(at, 3));
        g.set_index(index);
        g
    };
    let above = moved(&flat, |p| {
        Vector3::new(p.x * 0.9 + 0.1, 0.2, p.z * 0.8 + 0.1)
    });
    let wrap = Wrap::bind(&flat, &above).unwrap();
    // Rolled into a third of a tube of radius 3 / angle, lengths kept.
    let angle = 2.0f32;
    let r = 3.0 / angle;
    let roll = |p: Vector3, off: f32| {
        let a = p.x / 3.0 * angle;
        Vector3::new((r - off) * a.sin(), r - (r - off) * a.cos(), p.z)
    };
    let rolled = moved(&flat, |p| roll(p, 0.0));
    let got = wrap.points(&rolled).unwrap();
    for (p, was) in got.iter().zip(above.positions().unwrap()) {
        // It lies 0.2 inside the tube, at the angle of the place under it.
        let far = r - (p.x * p.x + (p.y - r) * (p.y - r)).sqrt();
        assert!((far - 0.2).abs() < 2e-3, "{far}");
        assert!((*p - roll(was, 0.2)).length() < 6e-3 && (p.z - was.z).abs() < 1e-6);
    }
}

#[test]
fn another_surface_is_refused() {
    let wrap = Wrap::bind(&lumpy(1.0, 12), &lumpy(1.1, 9)).unwrap();
    assert!(wrap.apply(&lumpy(1.0, 15), &lumpy(1.1, 9)).is_err());
    assert!(Wrap::bind(&BufferGeometry::new(), &lumpy(1.0, 9)).is_err());
}

/// A cage's shares add up to the point: so whatever is done to the whole
/// cage that keeps straight lines straight — moved, turned, stretched,
/// sheared — is done to what it holds, exactly.
#[test]
fn a_cage_sheared_as_a_whole_shears_what_it_holds() {
    let cage = lumpy(2.0, 10);
    let inside = lumpy(1.2, 14);
    let held = Cage::bind(&cage, &inside).unwrap();
    for (a, b) in pairs(&held.apply(&cage, &inside).unwrap(), &inside) {
        assert!((a - b).length() < 2e-5, "{a:?} {b:?}");
    }
    let shear = |p: Vector3| {
        Vector3::new(
            1.5 * p.x + 0.4 * p.y - 0.2 * p.z + 3.0,
            -0.3 * p.x + 0.8 * p.y + 0.6 * p.z - 1.0,
            0.1 * p.x + 0.2 * p.y + 2.0 * p.z + 0.5,
        )
    };
    let there = moved(&cage, shear);
    for (a, b) in pairs(&held.apply(&there, &inside).unwrap(), &inside) {
        assert!((a - shear(b)).length() < 6e-5, "{a:?}");
    }
    assert!(held.apply(&lumpy(2.0, 11), &inside).is_err());
    assert!(held.apply(&cage, &lumpy(1.2, 13)).is_err());
}

#[test]
fn inside_a_box_every_corner_has_a_share_and_none_is_less_than_nothing() {
    let cage = BoxGeometry::new(2.0, 2.0, 2.0);
    let points = [
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(0.7, -0.2, 0.5),
        Vector3::new(-0.95, 0.9, -0.3),
    ];
    let held = Cage::bind_points(&cage, &points).unwrap();
    for row in &held.shares {
        let sum: f32 = row.iter().map(|w| w.1).sum();
        assert!((sum - 1.0).abs() < 1e-5);
        assert!(row.iter().all(|w| w.1 > 0.0));
    }
    // At the middle every corner of the box has a say: its vertices are
    // three to a corner, so count by place.
    let at: Vec<Vector3> = cage.positions().unwrap().collect();
    let mut say = std::collections::BTreeMap::new();
    for &(i, w) in &held.shares[0] {
        let key = at[i as usize].to_array().map(|c| c > 0.0);
        *say.entry(key).or_insert(0.0f32) += w;
    }
    assert_eq!(say.len(), 8);
    assert!(say.values().all(|w| *w > 0.05 && *w < 0.25), "{say:?}");
}

#[test]
fn points_on_the_cage_go_with_it() {
    let cage = BoxGeometry::new(2.0, 2.0, 2.0);
    let points = [
        Vector3::new(1.0, 1.0, 1.0),  // a corner
        Vector3::new(1.0, 0.25, 0.5), // on a face
        Vector3::new(3.0, 0.5, -4.0), // outside
    ];
    let held = Cage::bind_points(&cage, &points).unwrap();
    for (a, b) in held.points(&cage).unwrap().iter().zip(points) {
        assert!((*a - b).length() < 1e-5, "{a:?} {b:?}");
    }
    // The +x face pulled out takes the point on it, and the corner.
    let pulled = moved(&cage, |p| {
        if p.x > 0.0 {
            p + Vector3::new(0.5, 0.0, 0.0)
        } else {
            p
        }
    });
    let got = held.points(&pulled).unwrap();
    assert!((got[0] - Vector3::new(1.5, 1.0, 1.0)).length() < 1e-5);
    assert!((got[1] - Vector3::new(1.5, 0.25, 0.5)).length() < 1e-5);
    // One corner pulled alone moves the middle by that corner's share.
    let middle = Cage::bind_points(&cage, &[Vector3::ZERO]).unwrap();
    let corner = |p: Vector3| p.x > 0.0 && p.y > 0.0 && p.z > 0.0;
    let one = moved(&cage, |p| {
        if corner(p) {
            p + Vector3::new(0.0, 0.8, 0.0)
        } else {
            p
        }
    });
    let at: Vec<Vector3> = cage.positions().unwrap().collect();
    let share: f32 = (middle.shares[0].iter())
        .filter(|w| corner(at[w.0 as usize]))
        .map(|w| w.1)
        .sum();
    assert!(share > 0.05 && share < 0.2, "{share}");
    let got = middle.points(&one).unwrap()[0];
    assert!(
        (got - Vector3::new(0.0, 0.8 * share, 0.0)).length() < 1e-5,
        "{got:?}"
    );
}

#[test]
fn a_mesh_is_shrunk_onto_the_nearest_of_another() {
    let target = SphereGeometry::new(1.0, 64, 48);
    let mesh = lumpy(2.0, 12);
    let on = shrink_wrap(&mesh, &target, ShrinkWrap::Nearest, 0.0, 1.0).unwrap();
    for (a, b) in pairs(&on, &mesh) {
        // On the ball, to within its facets, and straight in from where it was.
        assert!(
            a.length() < 1.0 + 1e-5 && a.length() > 0.998,
            "{}",
            a.length()
        );
        assert!(a.normalize().dot(b.normalize()) > 0.999);
    }
    let off = shrink_wrap(&mesh, &target, ShrinkWrap::Nearest, 0.1, 1.0).unwrap();
    assert!(off
        .positions()
        .unwrap()
        .all(|p| (p.length() - 1.1).abs() < 3e-3));
    // From inside, the offset is inwards: the side the vertex came from.
    let within = shrink_wrap(&lumpy(0.3, 12), &target, ShrinkWrap::Nearest, 0.1, 1.0).unwrap();
    assert!(within
        .positions()
        .unwrap()
        .all(|p| (p.length() - 0.9).abs() < 3e-3));
    let half = shrink_wrap(&mesh, &target, ShrinkWrap::Nearest, 0.0, 0.5).unwrap();
    for ((a, b), c) in pairs(&half, &mesh).zip(on.positions().unwrap()) {
        assert!((a - (b + c) * 0.5).length() < 1e-5);
    }
}

#[test]
fn a_mesh_is_dropped_onto_a_sheet_and_what_misses_stays() {
    let ball = moved(&SphereGeometry::new(1.0, 12, 8), |p| {
        p + Vector3::new(1.5, 3.0, 0.0)
    });
    let down = ShrinkWrap::Along(Vector3::new(0.0, -2.0, 0.0));
    let on = shrink_wrap(&ball, &sheet(0.5), down, 0.0, 1.0).unwrap();
    let mut missed = 0;
    for (a, b) in pairs(&on, &ball) {
        if b.x > 2.0 {
            assert_eq!(a.to_array(), b.to_array());
            missed += 1;
        } else if b.x < 1.999 {
            assert!((a - Vector3::new(b.x, 0.5, b.z)).length() < 1e-5, "{a:?}");
        }
    }
    assert!(missed > 5);
    // A sheet above is found against the way.
    let up = shrink_wrap(&ball, &sheet(9.0), down, 0.25, 1.0).unwrap();
    for (a, b) in pairs(&up, &ball).filter(|p| p.1.x < 1.999) {
        assert!((a - Vector3::new(b.x, 8.75, b.z)).length() < 1e-5, "{a:?}");
    }
}

#[test]
fn a_mesh_is_shrunk_along_its_own_normals() {
    // Turned, so that no ray runs exactly through one of its poles.
    let q = Quaternion::from_euler_xyz(0.3, 0.2, 0.1).normalize();
    let target = moved(&SphereGeometry::new(1.0, 64, 48), |p| q * p);
    let big = SphereGeometry::new(1.8, 16, 12);
    let on = shrink_wrap(&big, &target, ShrinkWrap::Normal, 0.0, 1.0).unwrap();
    for (a, b) in pairs(&on, &big) {
        assert!(a.length() < 1.0 + 1e-5 && a.length() > 0.998);
        assert!(a.normalize().dot(b.normalize()) > 0.9999, "{a:?} {b:?}");
    }
    // Without normals nothing can be cast, and nothing moves.
    let mut bare = big.clone();
    bare.set_attribute("normal", BufferAttribute::new(Vec::new(), 3));
    let still = shrink_wrap(&bare, &target, ShrinkWrap::Normal, 0.0, 1.0).unwrap();
    assert!(pairs(&still, &big).all(|(a, b)| a.to_array() == b.to_array()));
}
