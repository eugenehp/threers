use super::*;
use crate::exporters::{write_psb, write_psd};

const THREE: &[u8] = include_bytes!("../testdata/psd/three.psd");
const DEEP: &[u8] = include_bytes!("../testdata/psd/deep.psd");
const ZIP: &[u8] = include_bytes!("../testdata/psd/zip.psd");
const GRAY: &[u8] = include_bytes!("../testdata/psd/gray.psd");
const BIG: &[u8] = include_bytes!("../testdata/psd/big.psb");
const CMYK: &[u8] = include_bytes!("../testdata/psd/cmyk.psd");

fn pixel(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * w + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

/// What `testdata/psd/generate.sh` drew: a layer of one colour, and a half
/// clear blue square from (1, 1) to (3, 3) over it.
fn check_base_and_spot(psd: &Psd) {
    assert_eq!((psd.width, psd.height), (6, 5));
    let base = &psd.layers[0];
    assert_eq!(base.name, "Base");
    assert_eq!((base.left, base.top, base.width, base.height), (0, 0, 6, 5));
    assert!(base.rgba.chunks(4).all(|p| p == [200, 100, 50, 255]));
    assert!(base.visible && base.opacity == 1.0 && base.blend == LayerBlend::Normal);
    let spot = &psd.layers[1];
    let all = spot.spread(6, 5);
    for y in 0..5 {
        for x in 0..6 {
            let inside = (1..=3).contains(&x) && (1..=3).contains(&y);
            let want = if inside { [0, 0, 255, 128] } else { [0; 4] };
            let got = pixel(&all, 6, x, y);
            // A clear pixel's colour is nobody's business.
            assert_eq!(got[3], want[3], "{x},{y}");
            if inside {
                assert_eq!(got, want, "{x},{y}");
            }
        }
    }
}

#[test]
fn reads_layers_another_program_wrote() {
    let psd = parse_psd(THREE).unwrap();
    assert_eq!(psd.layers.len(), 3);
    check_base_and_spot(&psd);
    assert_eq!(psd.layers[1].name, "Spot é");
    let ramp = &psd.layers[2];
    assert_eq!(ramp.name, "Ramp");
    assert_eq!(pixel(&ramp.rgba, 6, 0, 0), [255, 255, 0, 255]);
    assert_eq!(pixel(&ramp.rgba, 6, 5, 4), [0, 64, 128, 255]);
    // The flat picture is the top layer, which covers the rest.
    let flat = psd.composite.as_ref().unwrap();
    assert_eq!(flat, &ramp.rgba);
}

#[test]
fn reads_sixteen_bits_zip_and_grey() {
    // The zipped file's flat picture is a stream a channel, as the program
    // that wrote it has it; the large document's lengths are twice as wide.
    for file in [DEEP, ZIP, BIG] {
        let psd = parse_psd(file).unwrap();
        assert_eq!(psd.layers.len(), 2);
        check_base_and_spot(&psd);
        assert_eq!(psd.layers[1].name, "Spot");
        // The square over the base, half and half.
        let flat = psd.composite.as_ref().unwrap();
        assert_eq!(pixel(flat, 6, 0, 0), [200, 100, 50, 255]);
        let mixed = pixel(flat, 6, 2, 2);
        for (got, want) in mixed.iter().zip([100u8, 50, 153, 255]) {
            assert!(got.abs_diff(want) <= 1, "{mixed:?}");
        }
    }
    let gray = parse_psd(GRAY).unwrap();
    // Its one picture is there as a layer too, grey in all three.
    assert_eq!(gray.layers.len(), 1);
    let flat = gray.composite.unwrap();
    assert_eq!(gray.layers[0].rgba, flat);
    let p = pixel(&flat, 6, 3, 2);
    assert!(p[0] == p[1] && p[1] == p[2] && p[3] == 255, "{p:?}");
    // 200, 100 and 50 by how bright each looks.
    assert!((110..=125).contains(&p[0]), "{p:?}");
}

fn sample() -> Psd {
    let mut layers = Vec::new();
    let mut seed = 7u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    };
    // A name, its groups, where, how big, how mixed, how strong, and shown.
    type Spec = (
        &'static str,
        &'static [&'static str],
        [i32; 2],
        [u32; 2],
        LayerBlend,
        f32,
        bool,
    );
    let specs: [Spec; 5] = [
        ("Paper", &[], [0, 0], [9, 7], LayerBlend::Normal, 1.0, true),
        (
            "Ink",
            &["Drawing"],
            [2, 1],
            [4, 3],
            LayerBlend::Multiply,
            0.5,
            true,
        ),
        (
            "Wash ü 水",
            &["Drawing", "Colour"],
            [-2, -1],
            [6, 5],
            LayerBlend::SoftLight,
            0.8,
            false,
        ),
        (
            "Glow",
            &["Drawing", "Colour"],
            [5, 4],
            [8, 6],
            LayerBlend::Add,
            1.0,
            true,
        ),
        (
            "Notes",
            &["Other"],
            [0, 0],
            [1, 1],
            LayerBlend::Divide,
            0.2,
            true,
        ),
    ];
    for (i, (name, group, at, size, blend, opacity, visible)) in specs.into_iter().enumerate() {
        let n = (size[0] * size[1] * 4) as usize;
        // Flat runs in one, noise in the next: each packs differently.
        let rgba: Vec<u8> = if i % 2 == 0 {
            (0..n)
                .map(|k| if k % 4 == 3 { 255 } else { (k / 40) as u8 * 30 })
                .collect()
        } else {
            (0..n).map(|_| next()).collect()
        };
        layers.push(PsdLayer {
            name: name.into(),
            group: group.iter().map(|g| g.to_string()).collect(),
            left: at[0],
            top: at[1],
            width: size[0],
            height: size[1],
            // What a byte can hold.
            opacity: (opacity * 255.0f32).round() / 255.0,
            visible,
            blend,
            rgba,
            // A mask smaller than its layer and partly off it, one that is
            // turned off, and layers with none.
            mask: match i {
                1 => Some(PsdMask {
                    left: 3,
                    top: 0,
                    width: 5,
                    height: 3,
                    outside: 0,
                    disabled: false,
                    pixels: (0..15).map(|k| (k * 17) as u8).collect(),
                }),
                3 => Some(PsdMask {
                    left: 5,
                    top: 4,
                    width: 2,
                    height: 2,
                    outside: 255,
                    disabled: true,
                    pixels: vec![0, 64, 128, 255],
                }),
                _ => None,
            },
            adjustment: None,
        });
    }
    Psd {
        width: 9,
        height: 7,
        layers,
        composite: None,
    }
}

#[test]
fn what_is_written_is_read_back() {
    let psd = sample();
    let file = write_psd(&psd);
    let back = parse_psd(&file).unwrap();
    assert_eq!(back.layers, psd.layers);
    // No flat picture was given, so the layers were mixed for one.
    let flat = back.composite.clone().unwrap();
    assert_eq!(flat.len(), 9 * 7 * 4);
    assert_eq!(pixel(&flat, 9, 8, 0)[3], 255);
    // Written again it is the same file.
    assert_eq!(write_psd(&back), file);
    // As a large document it holds the same, in a file that is not the same.
    let large = write_psb(&psd);
    assert_eq!(large[4..6], [0, 2]);
    let back_large = parse_psd(&large).unwrap();
    assert_eq!(back_large, back);
    assert_eq!(write_psb(&back_large), large);
    // Every blend mode has its letters.
    for blend in LayerBlend::ALL {
        let mut one = sample();
        one.layers.truncate(1);
        one.layers[0].blend = blend;
        assert_eq!(parse_psd(&write_psd(&one)).unwrap().layers[0].blend, blend);
    }
    // An image with no layers is its flat picture.
    let only = Psd {
        width: 2,
        height: 1,
        layers: Vec::new(),
        composite: Some(vec![10, 20, 30, 255, 250, 151, 52, 200]),
    };
    // Where it is clear it is kept over white, and comes back to within
    // what that loses.
    let back = parse_psd(&write_psd(&only)).unwrap();
    assert!(back.layers.is_empty());
    let flat = back.composite.unwrap();
    assert_eq!(flat[..4], [10, 20, 30, 255]);
    assert_eq!(flat[7], 200);
    for (got, want) in flat[4..7].iter().zip([250u8, 151, 52]) {
        assert!(got.abs_diff(want) <= 1, "{flat:?}");
    }
}

#[test]
fn a_layer_is_spread_onto_the_image() {
    let layer = PsdLayer {
        name: "L".into(),
        group: Vec::new(),
        left: -1,
        top: 1,
        width: 3,
        height: 3,
        opacity: 1.0,
        visible: true,
        blend: LayerBlend::Normal,
        rgba: (0..36).collect(),
        mask: None,
        adjustment: None,
    };
    let all = layer.spread(2, 3);
    // Its first column is off the left, its last row off the bottom.
    assert_eq!(pixel(&all, 2, 0, 0), [0; 4]);
    assert_eq!(pixel(&all, 2, 0, 1), [4, 5, 6, 7]);
    assert_eq!(pixel(&all, 2, 1, 1), [8, 9, 10, 11]);
    assert_eq!(pixel(&all, 2, 1, 2), [20, 21, 22, 23]);
    // Wholly outside it is nothing.
    let away = PsdLayer { left: 50, ..layer };
    assert!(away.spread(2, 3).iter().all(|b| *b == 0));
}

#[test]
fn broken_files_are_refused_and_do_not_panic() {
    assert!(parse_psd(b"").is_err());
    assert!(parse_psd(b"8BPS").is_err());
    assert!(parse_psd(b"not a psd file at all, no").is_err());
    // Said to be a large document, its lengths are read as other numbers.
    let mut psb = THREE.to_vec();
    psb[5] = 2;
    assert!(parse_psd(&psb).is_err());
    let mut odd = THREE.to_vec();
    odd[25] = 5;
    assert!(parse_psd(&odd).unwrap_err().0.contains("mode"));
    let mut huge = THREE.to_vec();
    huge[14..22].copy_from_slice(&[0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff]);
    assert!(parse_psd(&huge).is_err());
    // Cut anywhere, and with any one byte changed: an answer or an error.
    let own = write_psd(&sample());
    let large = write_psb(&sample());
    for file in [THREE, DEEP, ZIP, GRAY, BIG, CMYK, &own, &large] {
        for cut in 0..file.len() {
            let _ = parse_psd(&file[..cut]);
        }
        let mut seed = 99u32;
        for at in 0..file.len() {
            for _ in 0..4 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let mut bad = file.to_vec();
                bad[at] = (seed >> 24) as u8;
                let _ = parse_psd(&bad);
            }
        }
    }
}

/// Writes the sample for other programs to read: `PSD_OUT=dir cargo test
/// -- --ignored writes_a_sample`.
#[test]
#[ignore = "writes a file for checking against other readers"]
fn writes_a_sample() {
    let Ok(dir) = std::env::var("PSD_OUT") else {
        panic!("set PSD_OUT to a directory");
    };
    let psd = sample();
    std::fs::write(format!("{dir}/sample.psd"), write_psd(&psd)).unwrap();
    std::fs::write(format!("{dir}/sample.psb"), write_psb(&psd)).unwrap();
    for (i, l) in psd.layers.iter().enumerate() {
        std::fs::write(format!("{dir}/masked{i}.rgba"), l.masked_spread(9, 7)).unwrap();
    }
    let back = parse_psd(&write_psd(&psd)).unwrap();
    std::fs::write(format!("{dir}/sample.rgba"), back.composite.unwrap()).unwrap();
    for (i, l) in psd.layers.iter().enumerate() {
        std::fs::write(format!("{dir}/layer{i}.rgba"), l.spread(9, 7)).unwrap();
    }
}

#[test]
fn inks_become_colours() {
    let psd = parse_psd(CMYK).unwrap();
    assert_eq!((psd.width, psd.height, psd.layers.len()), (6, 5, 2));
    // What the program that wrote it gives for the same pixels.
    let near = |got: [u8; 4], want: [u8; 3]| {
        got[3] == 255 && got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1)
    };
    let ramp = &psd.layers[0];
    assert_eq!(ramp.name, "Ramp");
    assert!(
        near(pixel(&ramp.rgba, 6, 0, 0), [255, 255, 0]),
        "{:?}",
        &ramp.rgba[..4]
    );
    assert!(near(pixel(&ramp.rgba, 6, 5, 4), [0, 64, 128]));
    let base = &psd.layers[1];
    assert!(base
        .rgba
        .chunks(4)
        .all(|p| near([p[0], p[1], p[2], p[3]], [200, 100, 50])));
    let flat = psd.composite.unwrap();
    assert!(flat
        .chunks(4)
        .all(|p| near([p[0], p[1], p[2], p[3]], [200, 100, 50])));
}

#[test]
fn a_mask_hides_without_changing_the_pixels() {
    let psd = sample();
    let ink = &psd.layers[1];
    let mask = ink.mask.as_ref().unwrap();
    // In the image the layer is at (2, 1) and the mask at (3, 0).
    assert_eq!(mask.at(3, 0), 0);
    assert_eq!(mask.at(4, 1), 6 * 17);
    assert_eq!(mask.at(2, 1), 0);
    assert_eq!(mask.at(100, -5), 0);
    let shown = ink.masked();
    assert_eq!(shown.len(), ink.rgba.len());
    for (i, (a, b)) in ink.rgba.chunks(4).zip(shown.chunks(4)).enumerate() {
        let (x, y) = (i as i32 % 4 + 2, i as i32 / 4 + 1);
        assert_eq!(a[..3], b[..3]);
        let want = (u32::from(a[3]) * u32::from(mask.at(x, y)) + 127) / 255;
        assert_eq!(u32::from(b[3]), want, "{x},{y}");
    }
    // One that is turned off hides nothing, and one that is not there.
    assert_eq!(&*psd.layers[3].masked(), &psd.layers[3].rgba[..]);
    assert_eq!(&*psd.layers[0].masked(), &psd.layers[0].rgba[..]);
    // The flat picture is mixed with the mask: without it the ink shows
    // where it had been hidden.
    let with = parse_psd(&write_psd(&psd)).unwrap().composite.unwrap();
    let mut bare = psd.clone();
    bare.layers[1].mask = None;
    let without = parse_psd(&write_psd(&bare)).unwrap().composite.unwrap();
    assert_ne!(pixel(&with, 9, 2, 1), pixel(&without, 9, 2, 1));
    assert_eq!(pixel(&with, 9, 0, 6), pixel(&without, 9, 0, 6));
    // Spread, a mask is the size of the image.
    let all = mask.spread(9, 7);
    assert_eq!((all.len(), all[3], all[9 + 4]), (63, 0, 6 * 17));
}

/// Reads every file under `PSD_CORPUS` and writes what it found to
/// `PSD_OUT`, for `testdata/psd/compare.py` to hold against another
/// reader: `PSD_CORPUS=dir PSD_OUT=dir cargo test -- --ignored
/// reads_a_corpus`.
/// A file with no layers: a header, the colours' list if there is one,
/// what the file says of itself, and the flat picture's channels as they
/// are.
fn bare(
    mode: u16,
    depth: u16,
    size: (u32, u32),
    list: &[u8],
    said: &[u8],
    planes: &[&[u8]],
) -> Vec<u8> {
    let mut out = b"8BPS".to_vec();
    out.extend([0, 1, 0, 0, 0, 0, 0, 0]);
    out.extend((planes.len() as u16).to_be_bytes());
    out.extend(size.1.to_be_bytes());
    out.extend(size.0.to_be_bytes());
    out.extend(depth.to_be_bytes());
    out.extend(mode.to_be_bytes());
    out.extend((list.len() as u32).to_be_bytes());
    out.extend(list);
    out.extend((said.len() as u32).to_be_bytes());
    out.extend(said);
    // No layers, and the channels not packed.
    out.extend([0; 6]);
    for p in planes {
        out.extend(*p);
    }
    out
}

#[test]
fn every_kind_of_colour_is_read() {
    let flat = |bytes: Vec<u8>| parse_psd(&bytes).unwrap().composite.unwrap();
    // A list of colours — the reds, the greens, the blues — and which of
    // them each pixel is.
    let mut list = vec![0u8; 768];
    (list[1], list[257], list[513]) = (200, 100, 50);
    assert_eq!(
        flat(bare(2, 8, (2, 1), &list, &[], &[&[1, 0]])),
        [200, 100, 50, 255, 0, 0, 0, 255]
    );
    // A bit a pixel, a row to a whole byte: a set bit is black.
    assert_eq!(
        flat(bare(0, 1, (3, 1), &[], &[], &[&[0b0100_0000]])),
        [255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255]
    );
    // Lightness, and two axes of colour about their middle: white, black,
    // and a red worked out by hand.
    let lab = flat(bare(
        9,
        8,
        (3, 1),
        &[],
        &[],
        &[&[255, 0, 138], &[128, 128, 208], &[128, 128, 197]],
    ));
    assert_eq!(lab[..8], [255, 255, 255, 255, 0, 0, 0, 255]);
    for (got, want) in lab[8..11].iter().zip([253u8, 7, 2]) {
        assert!(got.abs_diff(want) <= 1, "{lab:?}");
    }
    // Light in 32 bits is made what a screen shows: half the light is well
    // over half the number.
    let light: Vec<u8> = [1.0f32, 0.5].iter().flat_map(|v| v.to_be_bytes()).collect();
    let seen = flat(bare(3, 32, (2, 1), &[], &[], &[&light, &light, &light]));
    assert_eq!(seen[..4], [255; 4]);
    assert!((187..=188).contains(&seen[4]), "{seen:?}");
    // Inks with no black: what is kept is what is left unprinted.
    assert_eq!(
        flat(bare(
            7,
            8,
            (2, 1),
            &[],
            &[],
            &[&[255, 0], &[255, 255], &[255, 255]]
        )),
        [255, 255, 255, 255, 0, 255, 255, 255]
    );
    // Two inks on grey are read as the grey.
    assert_eq!(
        flat(bare(8, 8, (1, 1), &[], &[], &[&[77]])),
        [77, 77, 77, 255]
    );
}

#[test]
fn a_channel_of_ink_is_not_how_clear_the_picture_is() {
    let planes: [&[u8]; 4] = [&[10], &[20], &[30], &[40]];
    // With nothing said of it, a fourth channel is how clear the picture
    // is, and the colours are taken off the white they were kept over.
    let clear = parse_psd(&bare(3, 8, (1, 1), &[], &[], &planes)).unwrap();
    assert_eq!(clear.composite.unwrap()[3], 40);
    // Said to be an ink, it is not.
    let mut said = b"8BIM".to_vec();
    said.extend(1077u16.to_be_bytes());
    said.extend([0, 0, 0, 0, 0, 17, 0, 0, 0, 1]);
    said.extend([0; 12]);
    said.extend([2, 0]);
    let inked = parse_psd(&bare(3, 8, (1, 1), &[], &said, &planes)).unwrap();
    assert_eq!(inked.composite.unwrap(), [10, 20, 30, 255]);
}

#[test]
fn an_adjustment_changes_what_is_under_it() {
    let made = |key: &[u8; 4], data: &[u16]| PsdAdjustment {
        key: *key,
        data: data.iter().flat_map(|v| v.to_be_bytes()).collect(),
    };
    let invert = made(b"nvrt", &[]);
    assert_eq!(invert.name(), "invert");
    // Only where its mask lets it, and only as much as it is there.
    let mut px = [10, 20, 30, 255, 10, 20, 30, 255];
    assert!(invert.apply(&mut px, 1.0, Some(&[255, 0])));
    assert_eq!(px, [245, 235, 225, 255, 10, 20, 30, 255]);
    let mut px = [0, 0, 0, 255];
    invert.apply(&mut px, 0.5, None);
    assert_eq!(px, [128, 128, 128, 255]);

    let mut px = [127, 127, 127, 255, 128, 128, 128, 9];
    made(b"thrs", &[128, 0]).apply(&mut px, 1.0, None);
    assert_eq!(px, [0, 0, 0, 255, 255, 255, 255, 9]);

    let mut px = [63, 64, 200, 255];
    made(b"post", &[4, 0]).apply(&mut px, 1.0, None);
    assert_eq!(px, [0, 85, 255, 255]);

    // Levels: all three as they are, and red's upper half cut off.
    let mut levels = vec![2, 0, 255, 0, 255, 100, 0, 128, 0, 255, 100];
    levels.extend([0, 255, 0, 255, 100, 0, 255, 0, 255, 100]);
    let mut px = [32, 32, 32, 255, 200, 200, 200, 255];
    made(b"levl", &levels).apply(&mut px, 1.0, None);
    assert_eq!(px, [64, 32, 32, 255, 255, 200, 200, 255]);

    // A curve for all three through a lifted middle: what comes out, then
    // what goes in.
    let mut curve = vec![0u8];
    for v in [1u16, 0, 1, 3, 0, 0, 191, 128, 255, 255] {
        curve.extend(v.to_be_bytes());
    }
    let curves = PsdAdjustment {
        key: *b"curv",
        data: curve,
    };
    let mut px = [0, 128, 255, 255, 64, 64, 64, 255];
    curves.apply(&mut px, 1.0, None);
    assert_eq!(px[..4], [0, 191, 255, 255]);
    assert!(px[4] > 64 && px[4] < 191, "{px:?}");

    // One that is not worked out says so and leaves the pixels.
    let mut px = [1, 2, 3, 4];
    assert!(!made(b"hue2", &[2, 0]).apply(&mut px, 1.0, None));
    assert_eq!(px, [1, 2, 3, 4]);
}

#[test]
fn adjustments_and_outlines_go_through_a_file() {
    let base = PsdLayer {
        name: "Base".into(),
        group: Vec::new(),
        left: 0,
        top: 0,
        width: 4,
        height: 2,
        opacity: 1.0,
        visible: true,
        blend: LayerBlend::Normal,
        rgba: [10, 20, 30, 255].repeat(8),
        mask: None,
        adjustment: None,
    };
    // Over it, an invert that its mask keeps to the left half.
    let invert = PsdLayer {
        name: "Invert".into(),
        width: 0,
        height: 0,
        rgba: Vec::new(),
        mask: Some(PsdMask {
            left: 0,
            top: 0,
            width: 2,
            height: 2,
            outside: 0,
            disabled: false,
            pixels: vec![255; 4],
        }),
        adjustment: Some(PsdAdjustment {
            key: *b"nvrt",
            data: Vec::new(),
        }),
        ..base.clone()
    };
    // And a layer with an outline, as a file has one: a box over the left
    // one and a half of its four pixels, each knot three points, down
    // before across, in 2²⁴ths of the picture.
    let mut path = vec![0, 0, 0, 3, 0, 0, 0, 0];
    let mut record = |kind: u16, rest: &[u8]| {
        path.extend(kind.to_be_bytes());
        path.extend(rest);
        path.extend(vec![0; 24 - rest.len()]);
    };
    record(6, &[]);
    record(8, &[]);
    record(0, &[0, 4, 0, 1]);
    for (x, y) in [(0.0, 0.0), (0.375, 0.0), (0.375, 1.0), (0.0, 1.0)] {
        let at = |v: f64| ((v * 16_777_216.0) as i32).to_be_bytes();
        let point = [at(y), at(x)].concat();
        record(1, &point.repeat(3));
    }
    let shape = PsdLayer {
        name: "Shape".into(),
        rgba: [200, 0, 0, 255].repeat(8),
        adjustment: Some(PsdAdjustment {
            key: *b"vmsk",
            data: path,
        }),
        ..base.clone()
    };
    let psd = Psd {
        width: 4,
        height: 2,
        layers: vec![base, invert.clone(), shape],
        composite: None,
    };
    for bytes in [write_psd(&psd), write_psb(&psd)] {
        let back = parse_psd(&bytes).unwrap();
        assert_eq!(back.layers.len(), 3);
        assert_eq!(back.layers[1], invert);
        // The outline comes back as a mask over the layer: all of the
        // first pixel, half of the second and none of the rest.
        let shape = &back.layers[2];
        assert_eq!(shape.adjustment, None);
        let mask = shape.mask.as_ref().unwrap();
        assert_eq!((mask.at(0, 0), mask.at(2, 1), mask.at(3, 0)), (255, 0, 0));
        assert!(mask.at(1, 0).abs_diff(128) <= 2, "{}", mask.at(1, 0));
    }
    // The flat picture of the two under it: turned over on the left.
    let under = Psd {
        layers: psd.layers[..2].to_vec(),
        ..psd.clone()
    };
    let flat = parse_psd(&write_psd(&under)).unwrap().composite.unwrap();
    assert_eq!(pixel(&flat, 4, 1, 1), [245, 235, 225, 255]);
    assert_eq!(pixel(&flat, 4, 2, 0), [10, 20, 30, 255]);
}

#[test]
#[ignore = "reads files that are not in the repository"]
fn reads_a_corpus() {
    use std::fmt::Write;
    let (Ok(corpus), Ok(out)) = (std::env::var("PSD_CORPUS"), std::env::var("PSD_OUT")) else {
        panic!("set PSD_CORPUS and PSD_OUT to directories");
    };
    fn walk(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, files);
            } else if matches!(p.extension().and_then(|e| e.to_str()), Some("psd" | "psb")) {
                files.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(std::path::Path::new(&corpus), &mut files);
    files.sort();
    let mut list = String::new();
    for (n, path) in files.iter().enumerate() {
        let data = std::fs::read(path).unwrap();
        let rel = path.strip_prefix(&corpus).unwrap().display().to_string();
        let parsed = std::panic::catch_unwind(|| parse_psd(&data));
        let psd = match parsed {
            Ok(Ok(psd)) => psd,
            Ok(Err(e)) => {
                writeln!(list, "{n}\terr\t{rel}\t{e}").unwrap();
                continue;
            }
            Err(_) => {
                writeln!(list, "{n}\tpanic\t{rel}").unwrap();
                continue;
            }
        };
        writeln!(
            list,
            "{n}\tok\t{rel}\t{}\t{}\t{}\t{}",
            psd.width,
            psd.height,
            psd.layers.len(),
            u8::from(psd.composite.is_some())
        )
        .unwrap();
        if let Some(flat) = &psd.composite {
            std::fs::write(format!("{out}/{n}.flat"), flat).unwrap();
        }
        let mixed = crate::exporters::psd_flattened(&psd);
        std::fs::write(format!("{out}/{n}.mixed"), mixed).unwrap();
        for (i, l) in psd.layers.iter().enumerate() {
            let mask = l.mask.as_ref().map_or(String::from("-"), |m| {
                format!(
                    "{},{},{},{},{},{}",
                    m.left,
                    m.top,
                    m.width,
                    m.height,
                    m.outside,
                    u8::from(m.disabled)
                )
            });
            writeln!(
                list,
                "{n}\tlayer\t{i}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}\t{mask}\t{}\t{made}",
                l.left,
                l.top,
                l.width,
                l.height,
                (l.opacity * 255.0).round(),
                u8::from(l.visible),
                l.blend,
                l.name.replace(['\t', '\n', '\r'], " "),
                made = l.adjustment.as_ref().map_or("-", |a| a.name()),
            )
            .unwrap();
            std::fs::write(format!("{out}/{n}.{i}.rgba"), &l.rgba).unwrap();
            if let Some(m) = &l.mask {
                std::fs::write(format!("{out}/{n}.{i}.mask"), &m.pixels).unwrap();
            }
        }
    }
    std::fs::write(format!("{out}/list.tsv"), list).unwrap();
}
