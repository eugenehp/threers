use super::*;
use crate::math::{Euler, EulerOrder, Quaternion, Vector3};

fn number(v: Option<ParamValue>) -> f64 {
    match v {
        Some(ParamValue::Number(n)) => n,
        other => panic!("{other:?}"),
    }
}

#[test]
fn baking_reads_a_value_at_a_steady_rate() {
    let keys = Keys::bake(1.0, 2.0, 24.0, |t| Some((t * t).into()));
    assert_eq!(keys.keys().len(), 25);
    assert_eq!(keys.keys()[0].time, 1.0);
    assert_eq!(keys.keys()[24].time, 2.0);
    assert!((number(keys.sample(1.5)) - 2.25).abs() < 1e-12);
    // A span that is no whole number of steps still ends on its end.
    let odd = Keys::bake(0.0, 1.01, 10.0, |t| Some(t.into()));
    assert_eq!(odd.keys().last().unwrap().time, 1.01);
    assert!(Keys::bake(0.0, 1.0, 0.0, |t| Some(t.into())).is_empty());
    assert!(Keys::bake(2.0, 1.0, 10.0, |t| Some(t.into())).is_empty());
    // Eased keys come out as the curve they draw.
    let eased = Keys::new()
        .eased(0.0, 0.0, Ease::Smooth)
        .eased(1.0, 4.0, Ease::Smooth)
        .key(3.0, 1.0);
    let plain = eased.baked(0.0, 3.0, 60.0);
    assert!(plain.keys().iter().all(|k| k.ease == Ease::Linear));
    for i in 0..=180 {
        let t = i as f64 / 60.0;
        assert!((number(plain.sample(t)) - number(eased.sample(t))).abs() < 1e-9);
    }
}

#[test]
fn keys_that_say_nothing_are_dropped() {
    // Straight runs with corners at 1 and 2.5, keyed sixty times a second.
    let line = |t: f64| {
        if t < 1.0 {
            2.0 * t
        } else if t < 2.5 {
            2.0 - (t - 1.0)
        } else {
            0.5 + 4.0 * (t - 2.5)
        }
    };
    let dense = Keys::bake(0.0, 4.0, 60.0, |t| Some(line(t).into()));
    assert_eq!(dense.keys().len(), 241);
    let thin = dense.reduced(1e-9);
    let times: Vec<f64> = thin.keys().iter().map(|k| k.time).collect();
    assert_eq!(times, [0.0, 1.0, 2.5, 4.0]);
    // Fewer than three are left alone.
    assert_eq!(
        Keys::new()
            .key(0.0, 1.0)
            .key(1.0, 2.0)
            .reduced(10.0)
            .keys()
            .len(),
        2
    );
}

#[test]
fn thinned_keys_stay_within_their_tolerance() {
    let wave = |t: f64| (t * 2.0).sin() * 3.0 + (t * 7.0).cos();
    let dense = Keys::bake(0.0, 6.0, 120.0, |t| Some(wave(t).into()));
    let mut last = usize::MAX;
    for tolerance in [0.005, 0.05, 0.3] {
        let thin = dense.reduced(tolerance);
        let worst = (dense.keys().iter())
            .map(|k| (number(thin.sample(k.time)) - number(Some(k.value))).abs())
            .fold(0.0, f64::max);
        assert!(worst <= tolerance + 1e-12, "{worst} {tolerance}");
        // Looser, fewer; and far fewer than there were.
        assert!(
            thin.keys().len() < last && thin.keys().len() < 400,
            "{}",
            thin.keys().len()
        );
        last = thin.keys().len();
    }
    assert!(last < 60, "{last}");
    // Vectors are held to it in every number.
    let path = Keys::bake(0.0, 3.0, 60.0, |t| Some([t, wave(t), 0.0].into()));
    let thin = path.reduced(0.05);
    assert!(thin.keys().len() < path.keys().len() / 3);
    for k in path.keys() {
        let (a, b) = (thin.sample(k.time).unwrap(), k.value);
        let off = (a.components().iter().zip(b.components()))
            .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
        assert!(off <= 0.05 + 1e-12);
    }
}

#[test]
fn steps_and_eases_survive_thinning() {
    // A held key's step is kept where it is.
    let stepped = Keys::new()
        .key(0.0, 0.0)
        .key(0.5, 0.0)
        .eased(1.0, 0.0, Ease::Hold)
        .key(2.0, 5.0)
        .key(2.5, 5.0)
        .key(3.0, 5.0);
    let thin = stepped.reduced(0.01);
    for i in 0..=300 {
        let t = i as f64 / 100.0;
        assert_eq!(thin.sample(t), stepped.sample(t), "{t}");
    }
    assert!(thin.keys().len() < 6);
    // An ease between two keys is followed, not cut straight across.
    let eased = Keys::new()
        .eased(0.0, 0.0, Ease::Bezier(0.8, 0.0, 0.2, 1.0))
        .key(1.0, 1.0)
        .key(2.0, 1.0);
    let thin = eased.reduced(0.02);
    assert!(thin.keys().len() > 3);
    for i in 0..=200 {
        let t = i as f64 / 100.0;
        assert!(
            (number(thin.sample(t)) - number(eased.sample(t))).abs() < 0.03,
            "{t}"
        );
    }
    // A steady turn is two keys however it was sampled.
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let spin = Keys::bake(0.0, 1.0, 50.0, |t| {
        Some(Quaternion::from_axis_angle(axis, 2.5 * t as f32).into())
    });
    assert_eq!(spin.reduced(1e-3).keys().len(), 2);
    let yes = Keys::bake(0.0, 1.0, 10.0, |t| Some((t > 0.45).into()));
    let thin = yes.reduced(0.5);
    for i in 0..=100 {
        let t = i as f64 / 100.0;
        assert_eq!(thin.sample(t), yes.sample(t));
    }
}

fn turn_of(e: [f64; 3]) -> Quaternion {
    Euler::with_order(e[0] as f32, e[1] as f32, e[2] as f32, EulerOrder::XYZ).to_quaternion()
}

#[test]
fn angles_read_off_a_tumble_stop_jumping() {
    // Angles that run steadily on: round x and z more than once, and over
    // the top of the middle axis, where the same turn is written the other
    // way round it.
    let truth = |i: usize| {
        let t = i as f64 * 0.01;
        [0.7 * t + 0.2, 1.2 * t, 0.4 * t - 0.3]
    };
    // Read back off the turns, every angle is in its own range again.
    let mut read: Vec<[f64; 3]> = (0..600)
        .map(|i| {
            let e = Euler::from_quaternion(turn_of(truth(i)), EulerOrder::XYZ);
            [e.x as f64, e.y as f64, e.z as f64]
        })
        .collect();
    let jump = |a: &[[f64; 3]]| {
        (a.windows(2))
            .map(|w| {
                (0..3)
                    .map(|k| (w[1][k] - w[0][k]).abs())
                    .fold(0.0, f64::max)
            })
            .fold(0.0, f64::max)
    };
    assert!(jump(&read) > 3.0);
    read[0] = truth(0);
    let mut smooth = read.clone();
    euler_filter(&mut smooth);
    // Filtered, they are the angles that were turned by: found again from
    // the first alone, through every whole turn and every flip.
    let mut flipped = 0;
    for (i, (a, b)) in smooth.iter().zip(&read).enumerate() {
        assert!(turn_of(*a).dot(turn_of(*b)).abs() > 0.99999);
        flipped += usize::from((a[1] - b[1]).abs() > 1e-6);
        // (Just at the top, x and z are not told apart.)
        if truth(i)[1].cos().abs() > 0.05 {
            let off = (0..3)
                .map(|k| (a[k] - truth(i)[k]).abs())
                .fold(0.0, f64::max);
            assert!(off < 2e-3, "{i}: {a:?} {:?}", truth(i));
        }
    }
    assert!(flipped > 100);
    assert!(jump(&smooth) < 0.1, "{}", jump(&smooth));
    // As keys.
    let mut keys = Keys::new();
    for (i, e) in read.iter().enumerate() {
        keys = keys.key(i as f64 * 0.01, *e);
    }
    let filtered = keys.euler_filtered();
    assert_eq!(filtered.keys()[377].value, ParamValue::Vector(smooth[377]));
    let numbers = Keys::new().key(0.0, 1.0).key(1.0, 9.0);
    assert_eq!(numbers.euler_filtered(), numbers);
}

#[test]
fn a_layer_overrides_or_adds_by_its_weight() {
    let base = Keys::new().key(0.0, 0.0).key(2.0, 10.0);
    let mut layers = KeyLayers::new(base.clone());
    let over = layers.push(KeyLayer::new(
        "pose",
        Keys::new().key(0.0, 100.0),
        LayerMode::Override,
    ));
    assert_eq!(number(layers.sample(1.0)), 100.0);
    layers.layers_mut()[over].weight = 0.25;
    assert_eq!(number(layers.sample(1.0)), 28.75);
    // Its weight keyed in and out.
    layers.layers_mut()[over].weight_keys =
        Some(Keys::new().key(0.0, 0.0).key(1.0, 1.0).key(2.0, 0.0));
    assert_eq!(number(layers.sample(0.0)), 0.0);
    assert_eq!(number(layers.sample(1.0)), 100.0);
    assert_eq!(number(layers.sample(2.0)), 10.0);
    // Another on top adds to whatever is under it.
    layers.push(KeyLayer::new(
        "lift",
        Keys::new().key(0.0, 1.0),
        LayerMode::Add,
    ));
    assert_eq!(number(layers.sample(1.0)), 101.0);
    layers.layers_mut()[over].muted = true;
    assert_eq!(number(layers.sample(1.0)), 6.0);
    // One of another type is passed over, as is one without keys.
    layers.push(KeyLayer::new(
        "odd",
        Keys::new().key(0.0, [1.0, 2.0, 3.0]),
        LayerMode::Add,
    ));
    layers.push(KeyLayer::new("empty", Keys::new(), LayerMode::Override));
    assert_eq!(number(layers.sample(1.0)), 6.0);
    assert_eq!(layers.layers().len(), 4);
    assert_eq!(layers.remove(1).unwrap().name, "lift");
    assert!(layers.remove(9).is_none());
    // Flat, it is the same curve.
    let flat = layers.flatten(0.0, 2.0, 20.0);
    assert_eq!(flat.keys().len(), 41);
    assert!((number(flat.sample(0.7)) - number(layers.sample(0.7))).abs() < 1e-12);
    // With nothing under them, layers lie on the first that has keys.
    let mut bare = KeyLayers::new(Keys::new());
    assert_eq!(bare.sample(0.0), None);
    bare.push(KeyLayer::new(
        "a",
        Keys::new().key(0.0, 2.0),
        LayerMode::Add,
    ));
    bare.push(KeyLayer::new(
        "b",
        Keys::new().key(0.0, 3.0),
        LayerMode::Add,
    ));
    assert_eq!(number(bare.sample(0.0)), 5.0);
}

#[test]
fn a_turn_is_added_after_the_one_under_it() {
    let x = Vector3::new(1.0, 0.0, 0.0);
    let y = Vector3::new(0.0, 1.0, 0.0);
    let base = Keys::new().key(0.0, Quaternion::from_axis_angle(y, 0.8));
    let mut layers = KeyLayers::new(base);
    layers.push(KeyLayer::new(
        "lean",
        Keys::new().key(0.0, Quaternion::from_axis_angle(x, 1.0)),
        LayerMode::Add,
    ));
    layers.layers_mut()[0].weight = 0.5;
    let Some(ParamValue::Rotation(q)) = layers.sample(0.0) else {
        panic!()
    };
    let got = Quaternion::new(q[0] as f32, q[1] as f32, q[2] as f32, q[3] as f32);
    let want = Quaternion::from_axis_angle(x, 0.5) * Quaternion::from_axis_angle(y, 0.8);
    assert!(got.dot(want).abs() > 0.999999);
    // A yes or no is one or the other.
    let mut door = KeyLayers::new(Keys::new().key(0.0, false));
    door.push(KeyLayer::new(
        "open",
        Keys::new().key(0.0, true),
        LayerMode::Override,
    ));
    assert_eq!(door.sample(0.0), Some(true.into()));
    door.layers_mut()[0].weight = 0.4;
    assert_eq!(door.sample(0.0), Some(false.into()));
}

/// Layers and a driver as where parameters get their values, with the
/// driver reading the layered one, saved and read back.
#[test]
fn layers_and_drivers_are_sources_of_parameters() {
    use crate::rigging::{Kernel, PoseDriver};
    let mut elbow = KeyLayers::new(Keys::new().key(0.0, 0.0).key(2.0, 2.0));
    let wave = Keys::new().key(0.0, 0.0).key(1.0, 0.5).key(2.0, 0.0);
    let mut layer = KeyLayer::new("wave", wave, LayerMode::Add);
    layer.weight_keys = Some(Keys::new().key(0.0, 1.0).key(2.0, 0.0));
    elbow.push(layer);
    elbow.push(KeyLayer::new("later", Keys::new(), LayerMode::Override));
    // A bulge that is 0 with the arm straight, 1 at a right angle (1.5)
    // and back to 0.2 folded (3), wherever the shoulder is.
    let poses = [
        vec![0.0, 0.0],
        vec![1.5, 0.0],
        vec![3.0, 0.0],
        vec![1.5, 1.0],
    ];
    let values = [
        vec![0.0, 9.0],
        vec![1.0, 9.0],
        vec![0.2, 9.0],
        vec![1.0, 9.0],
    ];
    let driver = PoseDriver::new(&poses, &values, Kernel::Gaussian(1.0)).unwrap();

    let mut p = Params::new();
    // The driver first: what it reads may come later.
    p.set_driver("bulge", driver.clone(), &["elbow", "shoulder.x"], 0)
        .unwrap();
    p.set_layers("elbow", elbow.clone()).unwrap();
    p.set("shoulder", ParamValue::Vector([0.3, 7.0, 7.0]))
        .unwrap();
    p.set_expr("twice", "bulge * 2").unwrap();
    p.update(1.0).unwrap();
    // 1 from the base, and half of the wave's 0.5.
    assert_eq!(p.number("elbow"), Some(1.25));
    let want = driver.eval(&[1.25, 0.3])[0];
    assert!(want > 0.5 && want < 1.1, "{want}");
    assert_eq!(p.number("bulge"), Some(want));
    assert_eq!(p.number("twice"), Some(want * 2.0));
    p.update(0.0).unwrap();
    assert!(p.number("bulge").unwrap().abs() < 0.1 && p.changed("bulge"));
    assert!(matches!(p.source("elbow"), Some(ParamSource::Layers(l)) if *l == elbow));
    assert!(matches!(
        p.source("bulge"),
        Some(ParamSource::Driver { inputs, output: 0, .. }) if inputs.len() == 2
    ));
    // A range holds a driven value as it does any other.
    p.set_range("bulge", 0.0, 0.5).unwrap();
    p.update(1.0).unwrap();
    assert_eq!(p.number("bulge"), Some(0.5));
    p.set_range("bulge", f64::NEG_INFINITY, f64::INFINITY)
        .unwrap();

    // Saved and read, it comes to the same at every time.
    let text = p.to_json();
    let mut q = Params::from_json(&text).unwrap();
    assert_eq!(q.to_json(), text);
    for t in [0.0, 0.4, 1.0, 1.7, 2.0, 5.0] {
        p.update(t).unwrap();
        q.update(t).unwrap();
        for name in ["elbow", "bulge", "twice"] {
            assert_eq!(p.get(name), q.get(name), "{name} at {t}");
        }
    }

    // A rotation is a pose of four numbers.
    let turns = [
        Quaternion::identity(),
        Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), 1.0),
    ];
    let by_turn = PoseDriver::rotations(&turns, &[vec![0.0], vec![1.0]], Kernel::Linear).unwrap();
    let half = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), 0.5);
    p.set("wrist", half).unwrap();
    p.set_driver("tendon", by_turn.clone(), &["wrist"], 0)
        .unwrap();
    p.update(0.0).unwrap();
    assert_eq!(p.number("tendon"), Some(by_turn.eval_rotation(half)[0]));
    assert!((p.number("tendon").unwrap() - 0.5).abs() < 1e-4);

    // What cannot be.
    assert!(p.set_driver("x", driver.clone(), &["elbow"], 2).is_err());
    assert!(p.set_driver("x", driver.clone(), &["1 + 2"], 0).is_err());
    assert!(p.set_layers("x", KeyLayers::default()).is_err());
    let mixed = Keys::new().key(0.0, 1.0).key(1.0, true);
    assert!(p.set_layers("x", KeyLayers::new(mixed)).is_err());
    // Too few numbers, a name there is not, and a ring: errors of update,
    // that leave the rest working.
    p.set_driver("short", driver.clone(), &["elbow"], 0)
        .unwrap();
    p.set_driver("lost", driver.clone(), &["elbow", "nobody"], 0)
        .unwrap();
    p.set_driver("ring", driver, &["elbow", "back"], 0).unwrap();
    p.set_expr("back", "ring + 1").unwrap();
    assert!(p.update(1.0).is_err());
    let failed: Vec<&str> = p.errors().iter().map(|e| e.param.as_str()).collect();
    for name in ["short", "lost", "ring", "back"] {
        assert!(failed.contains(&name), "{name}: {failed:?}");
    }
    assert_eq!(failed.len(), 4);
    assert_eq!(p.number("elbow"), Some(1.25));
    let said = |name: &str| &p.errors().iter().find(|e| e.param == name).unwrap().message;
    assert!(
        said("short").contains("2 numbers, and it reads 1"),
        "{}",
        said("short")
    );
    assert!(said("lost").contains("nobody") && said("ring").contains("depends on itself"));

    // Files with layers or drivers gone wrong are refused, not read wrongly.
    for (from, to) in [
        ("\"mode\":\"Add\"", "\"mode\":\"Mul\""),
        ("\"base\":", "\"bass\":"),
        ("\"over\":", "\"under\":"),
        ("\"inputs\":", "\"outputs\":"),
        ("\"output\":0", "\"output\":0.5"),
        ("\"output\":0", "\"output\":7"),
        ("\"kernel\":", "\"colonel\":"),
        ("\"shares\":[[", "\"shares\":[[1,"),
    ] {
        assert!(text.contains(from), "{from}");
        assert!(
            Params::from_json(&text.replacen(from, to, 1)).is_err(),
            "{to}"
        );
    }
    for end in (0..text.len()).step_by(5) {
        let _ = Params::from_json(&text[..end]);
    }
}
