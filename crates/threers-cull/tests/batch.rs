//! Batching against a brute-force reading of its rules.

use std::collections::HashSet;
use threers_cull::{build_batches, view_depth, BatchKey, Blend, DrawItem, DrawList};
use threers_math::{Matrix4, Quaternion, Rng, Vector3};

fn random_items(rng: &mut Rng, n: usize, keys: usize, on_grid: bool) -> Vec<DrawItem> {
    (0..n)
        .map(|_| {
            let position = if on_grid {
                // Whole numbers in a small range: depths are exact and
                // many of them tie.
                Vector3::new(
                    rng.below(5) as f32,
                    rng.below(5) as f32,
                    rng.below(7) as f32 - 3.0,
                )
            } else {
                Vector3::new(
                    rng.range(-50.0, 50.0),
                    rng.range(-50.0, 50.0),
                    rng.range(-50.0, 50.0),
                )
            };
            let k = rng.below(keys.max(1));
            DrawItem {
                geometry: (k % 3) as u32,
                material: (k / 3 % 2) as u32,
                pipeline: (k / 6) as u64 * 0x1_0000_0001,
                transform: Matrix4::compose(
                    position,
                    Quaternion::from_axis_angle(Vector3::UP, rng.f32()),
                    Vector3::ONE * rng.range(0.5, 2.0),
                ),
                blend: if rng.chance(0.4) {
                    Blend::Transparent
                } else {
                    Blend::Opaque
                },
            }
        })
        .collect()
}

fn position(item: &DrawItem) -> Vector3 {
    let e = &item.transform.elements;
    Vector3::new(e[12], e[13], e[14])
}

/// What every draw list must satisfy, whatever the depths.
fn check_structure(items: &[DrawItem], list: &DrawList) {
    // Every item exactly once.
    let mut seen = vec![0u32; items.len()];
    for &i in &list.instances {
        seen[i as usize] += 1;
    }
    assert!(
        seen.iter().all(|&n| n == 1),
        "an item is missing or repeated"
    );

    // The batches tile the instances in order, opaque first, and each
    // holds only its own key and blend.
    let mut next = 0;
    for (batch, blend) in list
        .opaque
        .iter()
        .map(|b| (b, Blend::Opaque))
        .chain(list.transparent.iter().map(|b| (b, Blend::Transparent)))
    {
        assert_eq!(batch.first_instance, next);
        assert!(batch.instance_count > 0);
        next += batch.instance_count;
        for &i in &list.instances[batch.range()] {
            let item = &items[i as usize];
            assert_eq!(item.key(), batch.key);
            assert_eq!(item.blend, blend);
        }
    }
    assert_eq!(next as usize, items.len());
    assert_eq!(
        list.batches().count(),
        list.opaque.len() + list.transparent.len()
    );

    // Opaque: one batch for each key, no more.
    let keys: HashSet<BatchKey> = items
        .iter()
        .filter(|i| i.blend == Blend::Opaque)
        .map(|i| i.key())
        .collect();
    assert_eq!(list.opaque.len(), keys.len());
    // Transparent: neighbours with the same key were merged.
    for pair in list.transparent.windows(2) {
        assert_ne!(pair[0].key, pair[1].key);
    }

    // The instance buffer follows the instance order.
    let transforms = list.instance_transforms(items);
    assert_eq!(transforms.len(), items.len());
    for (t, &i) in transforms.iter().zip(&list.instances) {
        // By bits, so that a NaN equals itself.
        assert_eq!(
            t.map(f32::to_bits),
            items[i as usize].transform.elements.map(f32::to_bits)
        );
    }
}

/// A stable insertion sort of item indices by a key.
fn stable_sorted(indices: Vec<u32>, before: impl Fn(u32, u32) -> bool) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for i in indices {
        // After every element that is not strictly after it.
        let mut at = out.len();
        while at > 0 && before(i, out[at - 1]) {
            at -= 1;
        }
        out.insert(at, i);
    }
    out
}

#[test]
fn order_is_exactly_the_stable_sort_the_rules_describe() {
    let mut rng = Rng::new(51);
    for round in 0..150 {
        let n = [0, 1, 2, 30, 200][round % 5];
        let keys = 1 + rng.below(12);
        let items = random_items(&mut rng, n, keys, true);
        // A camera on the z axis looking down -z: depth is 10 - z, exactly.
        let view = Matrix4::look_at(Vector3::new(0.0, 0.0, 10.0), Vector3::ZERO, Vector3::UP);
        let depth = |i: u32| 10.0 - position(&items[i as usize]).z;
        for (i, item) in items.iter().enumerate() {
            assert_eq!(view_depth(&view, position(item)), depth(i as u32));
        }
        let list = build_batches(&items, &view).unwrap();
        check_structure(&items, &list);

        let of = |blend: Blend| {
            (0..n as u32)
                .filter(|&i| items[i as usize].blend == blend)
                .collect::<Vec<_>>()
        };

        // Opaque: sorted nearest first, ties in the order given; then the
        // keys in order of first appearance, each taking all of its items.
        let sorted = stable_sorted(of(Blend::Opaque), |a, b| depth(a) < depth(b));
        let mut expected = Vec::new();
        let mut done: Vec<BatchKey> = Vec::new();
        for &i in &sorted {
            let key = items[i as usize].key();
            if !done.contains(&key) {
                done.push(key);
                expected.extend(sorted.iter().filter(|&&j| items[j as usize].key() == key));
            }
        }
        let opaque_len = expected.len();
        assert_eq!(&list.instances[..opaque_len], &expected[..]);
        assert_eq!(list.opaque.iter().map(|b| b.key).collect::<Vec<_>>(), done);
        for batch in &list.opaque {
            assert_eq!(
                batch.depth,
                depth(list.instances[batch.first_instance as usize])
            );
        }

        // Transparent: sorted farthest first, ties in the order given.
        let sorted = stable_sorted(of(Blend::Transparent), |a, b| depth(a) > depth(b));
        assert_eq!(&list.instances[opaque_len..], &sorted[..]);
        for batch in &list.transparent {
            assert_eq!(
                batch.depth,
                depth(list.instances[batch.first_instance as usize])
            );
        }
    }
}

#[test]
fn depth_order_holds_from_any_camera() {
    let mut rng = Rng::new(52);
    for _ in 0..100 {
        let keys = 1 + rng.below(20);
        let items = random_items(&mut rng, 300, keys, false);
        let eye = Vector3::new(
            rng.range(-60.0, 60.0),
            rng.range(-60.0, 60.0),
            rng.range(-60.0, 60.0),
        );
        let target = Vector3::new(
            rng.range(-20.0, 20.0),
            rng.range(-20.0, 20.0),
            rng.range(-20.0, 20.0),
        );
        let view = Matrix4::look_at(eye, target, Vector3::UP);
        let list = build_batches(&items, &view).unwrap();
        check_structure(&items, &list);

        // Depth worked from the geometry: how far along the line of sight.
        let forward = (target - eye).normalize();
        let depth = |i: u32| (position(&items[i as usize]) - eye).dot(forward);
        let tolerance = 1e-3;
        for (i, item) in items.iter().enumerate() {
            assert!((view_depth(&view, position(item)) - depth(i as u32)).abs() < tolerance);
        }
        // Opaque: front to back within a batch, and batches by their
        // nearest instance.
        let mut last_batch = f32::NEG_INFINITY;
        for batch in &list.opaque {
            let instances = &list.instances[batch.range()];
            for pair in instances.windows(2) {
                assert!(depth(pair[0]) <= depth(pair[1]) + tolerance);
            }
            assert!((batch.depth - depth(instances[0])).abs() < tolerance);
            assert!(batch.depth >= last_batch);
            last_batch = batch.depth;
        }
        // Transparent: back to front across the lot, batch boundaries or not.
        let first = list
            .opaque
            .iter()
            .map(|b| b.instance_count as usize)
            .sum::<usize>();
        for pair in list.instances[first..].windows(2) {
            assert!(depth(pair[0]) + tolerance >= depth(pair[1]));
        }
    }
}

#[test]
fn identical_items_collapse_and_strange_ones_do_no_harm() {
    let view = Matrix4::look_at(Vector3::new(0.0, 0.0, 10.0), Vector3::ZERO, Vector3::UP);
    let item = |z: f32, material: u32, blend: Blend| DrawItem {
        geometry: 7,
        material,
        pipeline: 1,
        transform: Matrix4::translation(Vector3::new(0.0, 0.0, z)),
        blend,
    };
    // A thousand of the same thing is one draw call, opaque or not.
    for blend in [Blend::Opaque, Blend::Transparent] {
        let items: Vec<DrawItem> = (0..1000).map(|i| item((i % 10) as f32, 0, blend)).collect();
        let list = build_batches(&items, &view).unwrap();
        check_structure(&items, &list);
        assert_eq!(list.batches().count(), 1);
        assert_eq!(list.batches().next().unwrap().instance_count, 1000);
    }

    // Transparent A, B, A from back to front cannot merge the two As: B
    // has to be blended between them.
    let items = [
        item(-5.0, 0, Blend::Transparent),
        item(0.0, 1, Blend::Transparent),
        item(5.0, 0, Blend::Transparent),
    ];
    let list = build_batches(&items, &view).unwrap();
    assert_eq!(list.instances, [0, 1, 2]);
    assert_eq!(list.transparent.len(), 3);
    // Opaque, the same three are two batches, the nearer A's first.
    let opaque = items.map(|i| DrawItem {
        blend: Blend::Opaque,
        ..i
    });
    let list = build_batches(&opaque, &view).unwrap();
    assert_eq!(list.instances, [2, 0, 1]);
    assert_eq!(
        list.opaque
            .iter()
            .map(|b| b.instance_count)
            .collect::<Vec<_>>(),
        [2, 1]
    );

    // Positive and negative zero are one depth.
    assert_eq!(
        view_depth(&view, Vector3::new(0.0, 0.0, 10.0)).to_bits(),
        0.0f32.to_bits()
    );
    assert_eq!(
        view_depth(&Matrix4::identity(), Vector3::ZERO).to_bits(),
        0.0f32.to_bits()
    );

    // A transform that is not a number is still drawn, once, and the rest
    // keep their order.
    let mut items = vec![
        item(1.0, 0, Blend::Opaque),
        item(f32::NAN, 0, Blend::Opaque),
        item(3.0, 0, Blend::Opaque),
        item(2.0, 1, Blend::Transparent),
        item(f32::NAN, 1, Blend::Transparent),
        item(-2.0, 1, Blend::Transparent),
    ];
    let list = build_batches(&items, &view).unwrap();
    check_structure(&items, &list);
    let rest: Vec<u32> = list
        .instances
        .iter()
        .copied()
        .filter(|&i| i != 1 && i != 4)
        .collect();
    assert_eq!(rest, [2, 0, 5, 3]);
    items.clear();
    assert_eq!(build_batches(&items, &view).unwrap(), DrawList::default());
}
