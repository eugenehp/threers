use super::*;
use crate::core::BufferGeometry;
use crate::geometries::{BoxGeometry, PlaneGeometry, SphereGeometry};
use crate::math::Color;
use crate::utils::mesh_check::edge_report;

fn v(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3::new(x, y, z)
}

fn ball() -> BufferGeometry {
    SphereGeometry::new(1.0, 64, 32)
}

fn places(g: &BufferGeometry) -> Vec<Vector3> {
    g.positions().unwrap().collect()
}

#[test]
fn rays_and_places_find_the_surface() {
    let s = Surface::new(&ball()).unwrap();
    for way in [v(1.0, 0.3, 0.2), v(-0.2, 1.0, 0.1), v(0.0, 0.0, -1.0)] {
        let way = way.normalize();
        let hit = s.cast(way * 5.0, way * -1.0).unwrap();
        assert!(hit.at.distance_to(way) < 0.01 && hit.normal.dot(way) > 0.99);
        let near = s.nearest(way * 3.0);
        assert!(near.at.distance_to(way) < 0.06, "{near:?}");
    }
    assert!(s.cast(v(2.0, 0.0, 5.0), v(0.0, 0.0, -1.0)).is_none());
    assert!(Surface::new(&BufferGeometry::new()).is_err());
}

#[test]
fn each_tool_does_what_it_says() {
    let top = v(0.0, 0.0, 1.0);
    let run = |tool: Tool, invert: bool, from: &BufferGeometry| {
        let mut s = Sculptor::new(from).unwrap();
        (s.tool, s.invert) = (tool, invert);
        s.brush = Brush::new(0.4).strength(1.0);
        s.start(top);
        s.move_to(v(0.25, 0.0, 0.97));
        s.end();
        s
    };
    let g = ball();
    let high = |s: &Sculptor| {
        s.surface()
            .cast(v(0.0, 0.0, 5.0), v(0.0, 0.0, -1.0))
            .unwrap()
            .at
            .z
    };
    assert!(high(&run(Tool::Draw, false, &g)) > 1.05);
    assert!(high(&run(Tool::Draw, true, &g)) < 0.95);
    assert!(high(&run(Tool::Inflate, false, &g)) > 1.05);
    assert!(high(&run(Tool::Clay, false, &g)) > 1.01);
    assert!(high(&run(Tool::Crease, false, &g)) < 0.97);
    assert!(high(&run(Tool::Flatten, false, &g)) < 0.99);
    // Smoothing takes a bump down again.
    let bump = run(Tool::Draw, false, &g);
    let smooth = run(Tool::Smooth, false, &bump.geometry());
    assert!(high(&smooth) < high(&bump) - 0.005);
    // Nothing moves beyond the brush.
    for (a, b) in places(&g).iter().zip(places(&bump.geometry())) {
        assert!(a.distance_to(top) < 0.7 || a.distance_to(b) < 1e-5);
    }
    // Pinching draws points nearer.
    let near = |g: &BufferGeometry| {
        places(g)
            .iter()
            .filter(|p| p.distance_to(top) < 0.2)
            .count()
    };
    assert!(near(&run(Tool::Pinch, false, &g).geometry()) > near(&g));
}

#[test]
fn a_grab_follows_the_pointer_and_both_sides_mirror() {
    let g = ball();
    let mut s = Sculptor::new(&g).unwrap();
    s.tool = Tool::Grab;
    s.brush = Brush::new(0.5).strength(0.5).mirror(true, false, false);
    s.start(v(1.0, 0.0, 0.0));
    s.move_to(v(1.5, 0.2, 0.0));
    s.move_to(v(1.4, 0.0, 0.0));
    s.end();
    let p = places(&s.geometry());
    let far = |way: f32| p.iter().map(|p| p.x * way).fold(0.0, f32::max);
    assert!((far(1.0) - 1.4).abs() < 0.01 && (far(-1.0) - 1.4).abs() < 0.01);
    assert!(s.undo());
    for (a, b) in places(&g).iter().zip(places(&s.geometry())) {
        assert!(a.distance_to(b) < 1e-6);
    }
    assert!(s.redo() && !s.redo());
    assert_eq!(places(&s.geometry()), p);
}

#[test]
fn a_mask_holds_and_wipes() {
    let mut s = Sculptor::new(&ball()).unwrap();
    s.brush = Brush::new(0.4).strength(1.0).falloff(Falloff::Constant);
    s.tool = Tool::Mask;
    s.start(v(0.0, 0.0, 1.0));
    s.end();
    assert_eq!(s.mask().iter().copied().fold(0.0, f32::max), 1.0);
    let before = s.geometry();
    s.tool = Tool::Draw;
    s.brush.radius = 0.3;
    s.start(v(0.0, 0.0, 1.0));
    s.end();
    assert_eq!(places(&before), places(&s.geometry()));
    s.clear_mask();
    s.start(v(0.0, 0.0, 1.0));
    s.end();
    assert_ne!(places(&before), places(&s.geometry()));
    assert!(s.undo() && s.undo());
    assert_eq!(s.mask().iter().copied().fold(0.0, f32::max), 1.0);
}

#[test]
fn detail_grows_with_what_is_pulled_out_and_stays_closed() {
    let g = ball();
    let mut s = Sculptor::new(&g).unwrap();
    s.detail = Some(0.05);
    s.brush = Brush::new(0.3).strength(1.0);
    for _ in 0..3 {
        s.start(v(0.0, 0.0, 1.0));
        for i in 1..20 {
            let a = i as f32 * 0.08;
            let hit = s.surface().cast(
                v(a.sin(), 0.0, a.cos()) * 5.0,
                v(a.sin(), 0.0, a.cos()) * -1.0,
            );
            s.move_to(hit.unwrap().at);
        }
        s.end();
    }
    let out = s.geometry();
    assert!(out.triangle_count() > g.triangle_count());
    assert!(edge_report(&out).is_closed(), "{:?}", edge_report(&out));
    let p = places(&out);
    for t in 0..out.triangle_count() {
        let c = out.triangle(t).map(|i| p[i as usize]);
        let q = (c[0] + c[1] + c[2]) * (1.0 / 3.0);
        if q.distance_to(v(0.8, 0.0, 0.8)) < 0.2 {
            for k in 0..3 {
                let l = c[k].distance_to(c[(k + 1) % 3]);
                assert!(l < 0.11, "{l}");
            }
        }
    }
    while s.undo() {}
    assert_eq!(s.geometry().triangle_count(), g.triangle_count());
    assert!(s.geometry().get_attribute("uv").is_some());
}

#[test]
fn a_sheet_keeps_its_edge() {
    let g = PlaneGeometry::with_segments(2.0, 2.0, 10, 10);
    let mut s = Sculptor::new(&g).unwrap();
    s.detail = Some(0.08);
    (s.tool, s.brush) = (Tool::Smooth, Brush::new(0.5).strength(1.0));
    s.start(v(1.0, 0.0, 0.0));
    s.move_to(v(1.0, 0.8, 0.0));
    s.end();
    let p = places(&s.geometry());
    let edge = p.iter().map(|p| p.x).fold(0.0, f32::max);
    assert!((edge - 1.0).abs() < 1e-5);
    assert!(p.len() > places(&g).len());
}

#[test]
fn weights_are_painted_and_add_up() {
    let mut g = ball();
    let n = places(&g).len();
    g.set_attribute(
        "joint",
        crate::core::BufferAttribute::new([0.0, 1.0, 0.0, 0.0].repeat(n), 4),
    );
    g.set_attribute(
        "weight",
        crate::core::BufferAttribute::new([0.6, 0.4, 0.0, 0.0].repeat(n), 4),
    );
    let mut w = WeightPainter::new(&g).unwrap();
    let brush = Brush::new(0.5).strength(1.0);
    w.lock(1, true);
    w.paint(&brush, v(0.0, 0.0, 1.0), 2, 1.0);
    for ((p, two), one) in places(&g).iter().zip(w.shares(2)).zip(w.shares(1)) {
        assert!((one - 0.4).abs() < 1e-5);
        assert!(p.distance_to(v(0.0, 0.0, 1.0)) < 0.5 || two == 0.0);
    }
    let most = w.shares(2).into_iter().fold(0.0, f32::max);
    assert!((most - 0.6).abs() < 0.01, "{most}");
    w.lock(1, false);
    w.paint(&brush, v(0.0, 0.0, 1.0), 2, 1.0);
    w.smooth(&Brush::new(0.3).strength(1.0), v(0.0, 0.0, 1.0), 2);
    w.apply(&mut g);
    for w in g.get_attribute("weight").unwrap().array.as_chunks::<4>().0 {
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }
    assert!(WeightPainter::new(&ball()).is_err());
}

#[test]
fn colours_go_on_vertices() {
    let mut g = ball();
    let mut c = ColorPainter::new(&g).unwrap();
    let brush = Brush::new(0.5).strength(1.0).falloff(Falloff::Constant);
    c.paint(&brush, v(0.0, 1.0, 0.0), Color::new(1.0, 0.0, 0.0));
    c.apply(&mut g);
    let colors = g
        .get_attribute("color")
        .unwrap()
        .array
        .as_chunks::<3>()
        .0
        .to_vec();
    for (p, c) in places(&g).iter().zip(colors) {
        let on = p.distance_to(v(0.0, 1.0, 0.0)) < 0.49;
        assert_eq!(c[1] < 0.5, on, "{p:?}");
    }
}

#[test]
fn paint_is_round_on_the_mesh_and_goes_over_seams() {
    // Where two faces of a box meet, which lie apart in the texture.
    let g = BoxGeometry::new(1.0, 1.0, 1.0);
    let mut c = Canvas::new(&g, 128, 128, [255; 4]).unwrap();
    let brush = Brush::new(0.3).strength(1.0).falloff(Falloff::Constant);
    c.start(&brush, v(0.5, 0.0, 0.5), Color::from_hex(0x0000ff));
    c.end();
    // Look each texel up through the mesh.
    let s = Surface::new(&g).unwrap();
    let uv = &g.get_attribute("uv").unwrap().array;
    let tex = c.texture();
    let look = |t: &Touch| {
        let tri = g.triangle(t.triangle);
        let mut at = [0.0; 2];
        for k in 0..3 {
            at[0] += uv[tri[k] as usize * 2] * t.shares[k];
            at[1] += uv[tri[k] as usize * 2 + 1] * t.shares[k];
        }
        let x = ((at[0] * 128.0) as usize).min(127);
        let y = (((1.0 - at[1]) * 128.0) as usize).min(127);
        tex.data[(y * 128 + x) * 4]
    };
    for z in [-1.0f32, 1.0] {
        for i in -40..=40 {
            let x = i as f32 * 0.012;
            let hit = s.cast(v(x, 0.0, 5.0 * z), v(0.0, 0.0, -z)).unwrap();
            let far = hit.at.distance_to(v(0.5, 0.0, 0.5));
            if (far - 0.3).abs() > 0.02 {
                // All faces of this box share the whole texture: z = −1 shows
                // what the others have.
                if z > 0.0 && far < 0.3 {
                    assert_eq!(look(&hit), 0, "{x}");
                }
            }
        }
    }
    // Erased, a stroke over itself goes on once.
    let painted = tex.data.clone();
    c.blend = Blend::Multiply;
    let half = Brush::new(0.3).strength(0.5).falloff(Falloff::Constant);
    c.start(&half, v(0.0, 0.0, 0.5), Color::from_hex(0x000000));
    c.move_to(v(0.2, 0.0, 0.5));
    c.move_to(v(0.0, 0.0, 0.5));
    c.end();
    let least = c
        .texture()
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[2])
        .min()
        .unwrap();
    assert_eq!(least, 128);
    assert!(c.undo());
    assert_eq!(c.texture().data, painted);
    assert!(c.undo() && !c.undo());
    assert!(c.texture().data.iter().all(|&b| b == 255));
}

/// A ray along an axis that starts level with a face of one of the boxes
/// round the triangles is inside that pair of faces, not outside it: down
/// a ball's own axis, the near pole is met and not the far one.
#[test]
fn a_ray_through_a_pole_meets_the_near_side() {
    let s = Surface::new(&crate::geometries::SphereGeometry::new(1.0, 64, 48)).unwrap();
    for (from, way) in [
        (v(0.0, 1.8, 0.0), v(0.0, -1.0, 0.0)),
        (v(0.0, -1.8, 0.0), v(0.0, 1.0, 0.0)),
        (v(0.0, 1.8, 0.0), v(-0.0, -1.0, -0.0)),
    ] {
        let hit = s.cast(from, way).unwrap();
        assert!((hit.at - from).length() < 0.81, "{:?}", hit.at);
    }
}
