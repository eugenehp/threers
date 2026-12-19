//! The BVH against brute force: a query through the tree must return
//! exactly the objects a test of every object alone accepts, whatever has
//! been done to the tree.

mod common;

use common::{random_box, random_camera};
use std::collections::HashMap;
use threers_cull::{BvhError, ObjectId, Overlap, SceneBvh};
use threers_math::{Box3, Frustum, Rng, Vector3};

/// The scene as the test knows it, independent of the tree.
type Truth = HashMap<ObjectId, Box3>;

fn check(tree: &SceneBvh, truth: &Truth, rng: &mut Rng, reach: f32, queries: usize) {
    tree.validate().unwrap();
    assert_eq!(tree.len(), truth.len());
    let listed: Truth = tree.iter().collect();
    assert_eq!(&listed, truth);

    for _ in 0..queries {
        let (_, view_proj) = random_camera(rng, reach, 1.5);
        let frustum = Frustum::from_projection_matrix(&view_proj);
        let mut expected: Vec<ObjectId> = truth
            .iter()
            .filter(|(_, b)| frustum.intersects_box(b))
            .map(|(id, _)| *id)
            .collect();
        expected.sort();
        let mut got = Vec::new();
        tree.query_frustum(&frustum, &mut got);
        got.sort();
        assert_eq!(got, expected, "frustum query differs from brute force");

        let volume = random_box(rng, reach, reach);
        let mut expected: Vec<ObjectId> = truth
            .iter()
            .filter(|(_, b)| volume.intersects_box(b))
            .map(|(id, _)| *id)
            .collect();
        expected.sort();
        let mut got = Vec::new();
        tree.query_box(&volume, &mut got);
        got.sort();
        assert_eq!(got, expected, "box query differs from brute force");
    }
}

fn pick(truth: &Truth, rng: &mut Rng) -> ObjectId {
    let mut ids: Vec<ObjectId> = truth.keys().copied().collect();
    ids.sort();
    ids[rng.below(ids.len())]
}

fn nudge(b: &Box3, rng: &mut Rng, by: f32) -> Box3 {
    b.translate(Vector3::new(
        rng.range(-by, by),
        rng.range(-by, by),
        rng.range(-by, by),
    ))
}

#[test]
fn built_trees_answer_like_brute_force() {
    let mut rng = Rng::new(1);
    for scene in 0..40 {
        let n = [0, 1, 2, 3, 17, 100, 400][scene % 7];
        let reach = 20.0;
        let boxes: Vec<Box3> = (0..n).map(|_| random_box(&mut rng, reach, 4.0)).collect();
        let tree = SceneBvh::build(&boxes).unwrap();
        let ids = tree.ids();
        assert_eq!(ids.len(), n);
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(id.index(), i);
            assert_eq!(tree.object_bounds(*id).unwrap(), boxes[i]);
        }
        let truth: Truth = ids.into_iter().zip(boxes).collect();
        check(&tree, &truth, &mut rng, reach, 25);
    }
}

#[test]
fn queries_stay_exact_through_refits_removals_and_inserts() {
    let mut rng = Rng::new(2);
    for scene in 0..12 {
        let reach = 20.0;
        let n = 60 + scene * 25;
        let boxes: Vec<Box3> = (0..n).map(|_| random_box(&mut rng, reach, 3.0)).collect();
        let mut tree = SceneBvh::build(&boxes).unwrap();
        let mut truth: Truth = tree.ids().into_iter().zip(boxes).collect();

        for round in 0..6 {
            // Objects drift: refitted one at a time.
            for _ in 0..n / 3 {
                let id = pick(&truth, &mut rng);
                let moved = nudge(&truth[&id], &mut rng, 2.0);
                tree.refit_object(id, moved).unwrap();
                truth.insert(id, moved);
            }
            check(&tree, &truth, &mut rng, reach, 8);

            // Everything moves at once, some of it far.
            let updates: Vec<(ObjectId, Box3)> = truth
                .iter()
                .map(|(id, b)| {
                    (
                        *id,
                        nudge(b, &mut rng, if round % 2 == 0 { 0.5 } else { 15.0 }),
                    )
                })
                .collect();
            tree.refit_many(&updates).unwrap();
            truth.extend(updates);
            check(&tree, &truth, &mut rng, reach, 8);

            // A third of the scene leaves.
            for _ in 0..truth.len() / 3 {
                let id = pick(&truth, &mut rng);
                assert_eq!(tree.remove(id).unwrap(), truth.remove(&id).unwrap());
                assert_eq!(tree.remove(id), Err(BvhError::StaleId));
                assert!(!tree.contains(id));
            }
            check(&tree, &truth, &mut rng, reach, 8);

            // New objects arrive, and some teleport.
            for _ in 0..n / 3 {
                let b = random_box(&mut rng, reach, 3.0);
                let id = tree.insert(b).unwrap();
                assert!(truth.insert(id, b).is_none(), "an id was handed out twice");
            }
            for _ in 0..n / 10 {
                let id = pick(&truth, &mut rng);
                let b = random_box(&mut rng, reach, 3.0);
                tree.reinsert(id, b).unwrap();
                truth.insert(id, b);
            }
            check(&tree, &truth, &mut rng, reach, 8);

            if round == 3 {
                tree.rebuild();
                check(&tree, &truth, &mut rng, reach, 8);
            }
        }

        // Down to nothing, and back.
        let mut ids: Vec<ObjectId> = truth.keys().copied().collect();
        ids.sort();
        rng.shuffle(&mut ids);
        for id in ids {
            tree.remove(id).unwrap();
            truth.remove(&id);
            if truth.len() < 4 {
                check(&tree, &truth, &mut rng, reach, 2);
            }
        }
        assert!(tree.is_empty() && tree.bounds().is_none());
        let id = tree.insert(Box3::new(Vector3::ZERO, Vector3::ONE)).unwrap();
        truth.insert(id, Box3::new(Vector3::ZERO, Vector3::ONE));
        check(&tree, &truth, &mut rng, reach, 4);
    }
}

#[test]
fn a_tree_grown_by_insertion_alone_is_exact() {
    let mut rng = Rng::new(3);
    let mut tree = SceneBvh::new();
    let mut truth = Truth::new();
    for i in 0..600 {
        // Clustered, coincident and degenerate boxes among the ordinary.
        let b = match i % 5 {
            0 => Box3::new(Vector3::new(1.0, 2.0, 3.0), Vector3::new(1.0, 2.0, 3.0)),
            1 => random_box(&mut rng, 1.0, 0.0),
            _ => random_box(&mut rng, 20.0, 5.0),
        };
        truth.insert(tree.insert(b).unwrap(), b);
        if i % 97 == 0 {
            check(&tree, &truth, &mut rng, 20.0, 5);
        }
    }
    check(&tree, &truth, &mut rng, 20.0, 40);
    // Rotations keep an inserted tree from degenerating into a list.
    assert!(tree.depth() < 60, "depth {}", tree.depth());
}

#[test]
fn degenerate_scenes_build() {
    // Every object in the same place: no split plane separates them.
    let same = vec![Box3::new(Vector3::ZERO, Vector3::ONE); 1000];
    let tree = SceneBvh::build(&same).unwrap();
    tree.validate().unwrap();
    assert!(
        tree.depth() <= 11,
        "an even split of 1000 is 11 deep, got {}",
        tree.depth()
    );

    // Sizes growing geometrically along a line, which the heuristic peels
    // one at a time: a tree thousands deep must neither overflow the stack
    // nor answer wrongly.
    let mut x = 0.0f32;
    let mut size = 1e-3f32;
    let line: Vec<Box3> = (0..3000)
        .map(|_| {
            let b = Box3::new(
                Vector3::new(x, 0.0, 0.0),
                Vector3::new(x + size, size, size),
            );
            x += size;
            size *= 1.01;
            b
        })
        .collect();
    let tree = SceneBvh::build(&line).unwrap();
    let truth: Truth = tree.ids().into_iter().zip(line).collect();
    check(&tree, &truth, &mut Rng::new(4), 20.0, 10);

    // Coordinates at the edge of what f32 holds.
    let huge = [
        Box3::new(
            Vector3::new(-3e38, -3e38, -3e38),
            Vector3::new(-2e38, -2e38, -2e38),
        ),
        Box3::new(
            Vector3::new(2e38, 2e38, 2e38),
            Vector3::new(3e38, 3e38, 3e38),
        ),
        Box3::new(Vector3::ZERO, Vector3::ONE),
    ];
    let tree = SceneBvh::build(&huge).unwrap();
    tree.validate().unwrap();
    let mut got = Vec::new();
    tree.query_box(&Box3::new(Vector3::ZERO, Vector3::ONE), &mut got);
    assert_eq!(got.len(), 1);
}

#[test]
fn bad_input_is_refused_and_changes_nothing() {
    let good = Box3::new(Vector3::ZERO, Vector3::ONE);
    let nan = Box3::new(Vector3::new(f32::NAN, 0.0, 0.0), Vector3::ONE);
    let infinite = Box3::new(Vector3::ZERO, Vector3::new(f32::INFINITY, 1.0, 1.0));
    let inverted = Box3::new(Vector3::ONE, Vector3::ZERO);

    for bad in [nan, infinite, inverted, Box3::empty()] {
        assert_eq!(
            SceneBvh::build(&[good, bad]).unwrap_err(),
            BvhError::InvalidBounds { index: 1 }
        );
        let mut tree = SceneBvh::build(&[good, good]).unwrap();
        let ids = tree.ids();
        assert_eq!(tree.insert(bad), Err(BvhError::InvalidBounds { index: 0 }));
        assert_eq!(
            tree.refit_object(ids[0], bad),
            Err(BvhError::InvalidBounds { index: 0 })
        );
        assert_eq!(
            tree.reinsert(ids[0], bad),
            Err(BvhError::InvalidBounds { index: 0 })
        );
        let moved = good.translate(Vector3::ONE);
        assert_eq!(
            tree.refit_many(&[(ids[0], moved), (ids[1], bad)]),
            Err(BvhError::InvalidBounds { index: 1 })
        );
        // The good half of the failed batch was not applied.
        assert_eq!(tree.object_bounds(ids[0]).unwrap(), good);
        assert_eq!(tree.len(), 2);
        tree.validate().unwrap();
    }

    // An id outlives its object, and its slot's next tenant is not it.
    let mut tree = SceneBvh::new();
    let first = tree.insert(good).unwrap();
    tree.remove(first).unwrap();
    let second = tree.insert(good).unwrap();
    assert_eq!(first.index(), second.index());
    assert_ne!(first, second);
    assert_eq!(tree.object_bounds(first), Err(BvhError::StaleId));
    assert_eq!(tree.refit_object(first, good), Err(BvhError::StaleId));
    assert_eq!(tree.refit_many(&[(first, good)]), Err(BvhError::StaleId));
    assert_eq!(tree.reinsert(first, good), Err(BvhError::StaleId));
    assert!(tree.contains(second));
}

#[test]
fn traverse_reports_each_object_once_with_its_bounds() {
    let mut rng = Rng::new(5);
    let boxes: Vec<Box3> = (0..300).map(|_| random_box(&mut rng, 10.0, 2.0)).collect();
    let tree = SceneBvh::build(&boxes).unwrap();
    // Objects wholly left of a plane, by a classifier that uses all three
    // answers.
    let limit = 1.5f32;
    let mut seen = Vec::new();
    tree.traverse(
        |b| {
            if b.min.x > limit {
                Overlap::Outside
            } else if b.max.x <= limit {
                Overlap::Inside
            } else {
                Overlap::Partial
            }
        },
        |id, b| {
            assert_eq!(*b, boxes[id.index()]);
            seen.push(id.index());
        },
    );
    seen.sort();
    let expected: Vec<usize> = (0..boxes.len())
        .filter(|&i| boxes[i].min.x <= limit)
        .collect();
    assert_eq!(seen, expected);
}

/// The least surface-area cost any binary tree over these boxes can have,
/// in the units of `SceneBvh::sah_cost`, by trying every tree: the best
/// tree over a set is its own box plus the best trees over the two halves
/// of its best split.
fn optimal_cost(boxes: &[Box3]) -> f32 {
    let n = boxes.len();
    let area = |b: &Box3| {
        let s = b.max - b.min;
        (s.x * s.y + s.y * s.z + s.z * s.x) as f64
    };
    let full = (1usize << n) - 1;
    let mut bounds = vec![Box3::empty(); full + 1];
    let mut best = vec![0.0f64; full + 1];
    for set in 1..=full {
        let low = set.trailing_zeros() as usize;
        bounds[set] = bounds[set & (set - 1)].union(&boxes[low]);
        if set.count_ones() < 2 {
            continue;
        }
        let mut least = f64::INFINITY;
        // Every way to split the set in two, each counted once: the part
        // that holds the lowest member.
        let rest = set & (set - 1);
        let mut part = rest;
        loop {
            part = (part.wrapping_sub(1)) & rest;
            let left = part | (1 << low);
            let right = set & !left;
            if right != 0 {
                least = least.min(best[left] + best[right]);
            }
            if part == 0 {
                break;
            }
        }
        best[set] = area(&bounds[set]) + least;
    }
    (best[full] / area(&bounds[full])) as f32
}

#[test]
fn tree_cost_is_bounded_below_by_the_optimum_and_stays_near_it() {
    let mut rng = Rng::new(6);
    let (mut built_sum, mut grown_sum, mut optimal_sum) = (0.0, 0.0, 0.0);
    for _ in 0..60 {
        let n = 2 + rng.below(8);
        let boxes: Vec<Box3> = (0..n).map(|_| random_box(&mut rng, 10.0, 3.0)).collect();
        let optimum = optimal_cost(&boxes);

        let built = SceneBvh::build(&boxes).unwrap().sah_cost();
        let mut grown = SceneBvh::new();
        for b in &boxes {
            grown.insert(*b).unwrap();
        }
        let grown = grown.sah_cost();
        // No tree beats the best tree: this is what holds sah_cost itself
        // to account.
        assert!(
            built >= optimum * 0.9999,
            "built {built} below optimum {optimum}"
        );
        assert!(
            grown >= optimum * 0.9999,
            "grown {grown} below optimum {optimum}"
        );
        built_sum += built;
        grown_sum += grown;
        optimal_sum += optimum;
    }
    // And both builders, greedy as they are, land close to it.
    assert!(
        built_sum < optimal_sum * 1.15,
        "built {built_sum} vs optimal {optimal_sum}"
    );
    assert!(
        grown_sum < optimal_sum * 1.25,
        "grown {grown_sum} vs optimal {optimal_sum}"
    );
}

#[test]
fn rebuilding_repairs_a_tree_that_refits_wore_out() {
    let mut rng = Rng::new(7);
    let boxes: Vec<Box3> = (0..500).map(|_| random_box(&mut rng, 20.0, 1.0)).collect();
    let mut tree = SceneBvh::build(&boxes).unwrap();
    let fresh = tree.sah_cost();
    // Every object goes somewhere unrelated to where the tree filed it.
    let updates: Vec<(ObjectId, Box3)> = tree
        .ids()
        .into_iter()
        .map(|id| (id, random_box(&mut rng, 20.0, 1.0)))
        .collect();
    tree.refit_many(&updates).unwrap();
    let worn = tree.sah_cost();
    tree.rebuild();
    let rebuilt = tree.sah_cost();
    tree.validate().unwrap();
    assert!(worn > 3.0 * fresh, "worn {worn}, fresh {fresh}");
    assert!(rebuilt < 1.2 * fresh, "rebuilt {rebuilt}, fresh {fresh}");
    for (id, b) in updates {
        assert_eq!(tree.object_bounds(id).unwrap(), b);
    }
}
