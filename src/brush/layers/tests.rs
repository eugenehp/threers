use super::*;
use crate::brush::{Brush, Tool};
use crate::exporters::write_psd;
use crate::geometries::SphereGeometry;
use crate::loaders::parse_psd;
use crate::math::Color;

#[test]
fn blend_modes_give_their_formulas() {
    use LayerBlend::*;
    let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
    // Each at (under, over) = (0.25, 0.5) and (0.75, 0.8).
    let want = [
        (Normal, 0.5, 0.8),
        (Multiply, 0.125, 0.6),
        (Screen, 0.625, 0.95),
        (Overlay, 0.25, 0.9),
        (Darken, 0.25, 0.75),
        (Lighten, 0.5, 0.8),
        (ColorDodge, 0.5, 1.0),
        (ColorBurn, 0.0, 0.6875),
        (HardLight, 0.25, 0.9),
        (SoftLight, 0.25, 0.75 + 0.6 * (0.75f32.sqrt() - 0.75)),
        (Difference, 0.25, 0.05),
        (Exclusion, 0.5, 0.35),
        (Add, 0.75, 1.0),
        (Subtract, 0.0, 0.0),
        (LinearBurn, 0.0, 0.55),
        (Divide, 0.5, 0.9375),
    ];
    assert_eq!(want.len(), LayerBlend::ALL.len());
    for (mode, a, b) in want {
        assert!(
            near(mode.channel(0.25, 0.5), a),
            "{mode:?}: {}",
            mode.channel(0.25, 0.5)
        );
        assert!(
            near(mode.channel(0.75, 0.8), b),
            "{mode:?}: {}",
            mode.channel(0.75, 0.8)
        );
        // Over nothing a layer is itself, and a clear one changes nothing.
        assert_eq!(
            mode.pixel([9, 9, 9, 0], [10, 200, 30, 255], 1.0),
            [10, 200, 30, 255]
        );
        assert_eq!(
            mode.pixel([1, 2, 3, 200], [10, 200, 30, 0], 1.0),
            [1, 2, 3, 200]
        );
        assert_eq!(
            mode.pixel([1, 2, 3, 200], [10, 200, 30, 255], 0.0),
            [1, 2, 3, 200]
        );
    }
    // Half of a colour over another, both solid.
    assert_eq!(
        Normal.pixel([0, 0, 0, 255], [255, 255, 255, 255], 0.5),
        [128, 128, 128, 255]
    );
    assert_eq!(
        Multiply.pixel([128, 128, 128, 255], [128, 0, 255, 255], 1.0),
        [64, 0, 128, 255]
    );
    // Half clear over half clear is three quarters there.
    assert_eq!(
        Normal.pixel([0, 0, 0, 128], [255, 255, 255, 128], 1.0)[3],
        192
    );
}

#[test]
fn paint_layers_flatten_hide_and_merge() {
    let mut layers = PaintLayers::new(4, 2);
    assert!(layers.flatten().iter().all(|b| *b == 0));
    layers.add_filled("Base", [200, 100, 50, 255]);
    let shade = layers.add_filled("Shade", [128, 128, 128, 255]);
    layers.layers[shade].blend = LayerBlend::Multiply;
    let flat = layers.flatten();
    assert!(
        flat.chunks(4).all(|p| p == [100, 50, 25, 255]),
        "{:?}",
        &flat[..4]
    );
    layers.layers[shade].opacity = 0.5;
    assert!(layers.flatten().chunks(4).all(|p| p == [150, 75, 38, 255]));
    layers.layers[shade].visible = false;
    assert!(layers.flatten().chunks(4).all(|p| p == [200, 100, 50, 255]));
    layers.layers[shade].visible = true;
    // Merged, the picture is the same and there is one layer fewer.
    let before = layers.flatten();
    layers.merge_down(shade);
    assert_eq!(layers.layers.len(), 1);
    assert_eq!(layers.layers[0].name, "Base");
    assert_eq!(layers.flatten(), before);
    layers.merge_down(0);
    assert_eq!(layers.layers.len(), 1);
    let t = layers.texture();
    assert_eq!((t.width, t.height, t.data.len()), (4, 2, 32));
}

#[test]
fn a_layer_is_painted_through_the_mesh() {
    let ball = SphereGeometry::new(1.0, 32, 16);
    let mut layers = PaintLayers::new(64, 32);
    layers.add_filled("Base", [255, 255, 255, 255]);
    let mark = layers.add("Mark");
    let mut canvas = layers.canvas(mark, &ball).unwrap();
    let brush = Brush::new(0.5).strength(1.0);
    canvas.start(
        &brush,
        crate::math::Vector3::new(0.0, 0.0, 1.0),
        Color::from_hex(0xff0000),
    );
    canvas.end();
    layers.take(mark, &canvas);
    let painted = layers.layers[mark]
        .pixels
        .chunks(4)
        .filter(|p| p[3] > 0)
        .count();
    assert!(painted > 20 && painted < 64 * 32 / 2, "{painted}");
    let red = |p: &[u8]| p[0] == 255 && p[1] < 40 && p[2] < 40 && p[3] > 215;
    assert!(layers.layers[mark].pixels.chunks(4).any(red));
    let flat = layers.flatten();
    assert!(flat.chunks(4).any(red));
    assert!(flat.chunks(4).any(|p| p == [255, 255, 255, 255]));
    assert!(flat.chunks(4).all(|p| p[3] == 255));
}

#[test]
fn paint_layers_go_to_a_file_and_back() {
    let mut layers = PaintLayers::new(5, 3);
    layers.add_filled("Base", [10, 20, 30, 255]);
    let glow = layers.add_filled("Glow é", [200, 180, 40, 128]);
    layers.layers[glow].blend = LayerBlend::Screen;
    layers.layers[glow].opacity = 102.0 / 255.0;
    let hidden = layers.add_filled("Hidden", [0, 255, 0, 255]);
    layers.layers[hidden].visible = false;
    // The glow masked off the left: hidden there, its pixels as they were.
    let mask: Vec<u8> = (0..15).map(|i| [0, 0, 128, 255, 255][i % 5]).collect();
    let bare = layers.flatten();
    layers.layers[glow].mask = Some(mask);
    let flat = layers.flatten();
    assert_eq!(flat[..4], [10, 20, 30, 255]);
    assert_eq!(flat[12..16], bare[12..16]);
    assert_ne!(flat[8..12], bare[8..12]);
    assert_ne!(flat[8..12], [10, 20, 30, 255]);
    assert_eq!(layers.layers[glow].pixels[..4], [200, 180, 40, 128]);
    let file = write_psd(&layers.to_psd());
    let psd = parse_psd(&file).unwrap();
    assert_eq!(psd.composite.as_deref(), Some(layers.flatten().as_slice()));
    assert_eq!(PaintLayers::from_psd(&psd), layers);
    // A file with a flat picture only is one layer of it.
    let flat = crate::loaders::Psd {
        width: 5,
        height: 3,
        layers: Vec::new(),
        composite: Some(layers.flatten()),
    };
    let one = PaintLayers::from_psd(&flat);
    assert_eq!(one.layers.len(), 1);
    assert_eq!(one.flatten(), layers.flatten());
}

fn top(g: &BufferGeometry) -> f32 {
    g.positions().unwrap().fold(f32::MIN, |m, p| m.max(p.z))
}

fn sculpt(layers: &SculptLayers, at: Vector3, tool: Tool) -> BufferGeometry {
    let mut s = layers.sculptor().unwrap();
    s.tool = tool;
    s.brush = Brush::new(0.4).strength(0.5);
    s.start(at);
    s.end();
    s.geometry()
}

#[test]
fn sculpt_layers_add_up_and_come_apart() {
    let ball: BufferGeometry = SphereGeometry::new(1.0, 48, 24);
    let mut layers = SculptLayers::new(&ball).unwrap();
    assert_eq!(
        layers.geometry().positions().unwrap().count(),
        layers.positions().len()
    );
    let front = Vector3::new(0.0, 0.0, 1.0);
    let side = Vector3::new(1.0, 0.0, 0.0);
    let (a, b) = (layers.add("Front"), layers.add("Side"));
    let shaped = sculpt(&layers, front, Tool::Draw);
    layers.capture(a, &shaped).unwrap();
    let full = top(&layers.geometry());
    assert!(full > 1.01, "{full}");
    // The stack makes what was sculpted.
    for (p, q) in layers.positions().iter().zip(shaped.positions().unwrap()) {
        assert!(p.distance_to(q) < 1e-6);
    }
    // The second layer takes only what the first does not account for.
    let both = sculpt(&layers, side, Tool::Draw);
    layers.capture(b, &both).unwrap();
    let moved = |l: &SculptLayer| l.offsets().iter().filter(|o| o.length() > 1e-6).count();
    assert!(moved(&layers.layers[b]) > 0);
    assert!(layers.layers[b].offsets().iter().all(|o| o.z.abs() < 0.05));
    let right = |g: &BufferGeometry| g.positions().unwrap().fold(f32::MIN, |m, p| m.max(p.x));
    assert!(right(&layers.geometry()) > 1.01);

    // Strength scales one and leaves the other.
    layers.layers[a].strength = 0.5;
    let half = top(&layers.geometry());
    assert!(
        (half - (1.0 + (full - 1.0) * 0.5)).abs() < 1e-4,
        "{half} of {full}"
    );
    assert!(right(&layers.geometry()) > 1.01);
    layers.layers[a].strength = -1.0;
    assert!(top(&layers.geometry()) < 1.0 - (full - 1.0) * 0.9);
    layers.layers[a].visible = false;
    assert!((top(&layers.geometry()) - 1.0).abs() < 1e-5);

    // A capture at half strength still ends at what was sculpted.
    layers.layers[a].visible = true;
    layers.layers[a].strength = 0.5;
    let again = sculpt(&layers, front, Tool::Draw);
    layers.capture(a, &again).unwrap();
    assert!((top(&layers.geometry()) - top(&again)).abs() < 1e-5);
    // A hidden layer cannot take anything, nor a mesh of other vertices.
    layers.layers[b].visible = false;
    assert!(layers.capture(b, &again).is_err());
    assert!(layers.capture(9, &again).is_err());
    let other: BufferGeometry = SphereGeometry::new(1.0, 8, 4);
    assert!(layers.capture(a, &other).is_err());

    // As morph targets, and baked into the base.
    let morphs = layers.morph_targets();
    assert_eq!(morphs.morph_attributes["position"].len(), 2);
    assert!(morphs.morph_targets_relative);
    let shown = layers.positions();
    layers.bake(a);
    layers.bake(a);
    assert!(layers.layers.is_empty());
    for (p, q) in layers.positions().iter().zip(&shown) {
        assert!(p.distance_to(*q) < 1e-6);
    }
}

#[test]
fn merging_down_takes_the_mask_into_the_pixels() {
    let mut layers = PaintLayers::new(2, 1);
    layers.add_filled("Base", [0, 0, 0, 255]);
    let top = layers.add_filled("Top", [255, 255, 255, 255]);
    layers.layers[top].mask = Some(vec![0, 255]);
    let before = layers.flatten();
    assert_eq!(before, [0, 0, 0, 255, 255, 255, 255, 255]);
    layers.merge_down(top);
    assert_eq!(layers.layers.len(), 1);
    assert_eq!(layers.layers[0].mask, None);
    assert_eq!(layers.flatten(), before);
}
