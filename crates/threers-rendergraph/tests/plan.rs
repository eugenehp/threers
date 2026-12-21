//! Planning against the plainest way to run a frame: every pass, each
//! resource its own memory.
//!
//! Each random graph is run both ways on numbers. A pass mixes everything it
//! reads with its own name, and puts the result in every cell it writes, so
//! any wrong drop, order or share shows up in what the frame leaves behind.

use std::collections::HashMap;
use threers_rendergraph::{
    plan, Access, GraphError, Part, PassNode, ResourceId, ResourceNode, Use,
};

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % n as u64) as u32
    }
}

fn mix(a: u64, b: u64) -> u64 {
    (a ^ b.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .rotate_left(29)
        .wrapping_mul(0xbf58_476d_1ce4_e5b9)
}

/// Uses with their parts cut to the resource, as cells of its memory.
fn cells(u: &Use, r: &ResourceNode<u32>) -> Vec<usize> {
    let mut out = Vec::new();
    for l in u.part.layer..r.layers.min(u.part.layer.saturating_add(u.part.layers)) {
        for m in u.part.mip..r.mips.min(u.part.mip.saturating_add(u.part.mips)) {
            out.push((l * r.mips + m) as usize);
        }
    }
    out
}

/// Runs `order`, with resource `r` in memory `home(r)`, and returns what the
/// imported resources hold and what passes with effects saw.
fn run(
    resources: &[ResourceNode<u32>],
    passes: &[PassNode],
    order: &[usize],
    home: &dyn Fn(usize) -> usize,
) -> (Vec<Vec<u64>>, Vec<u64>) {
    let mut memory: HashMap<usize, Vec<u64>> = HashMap::new();
    for (i, r) in resources.iter().enumerate().filter(|(_, r)| r.imported) {
        memory.insert(
            home(i),
            (0..r.mips * r.layers)
                .map(|c| mix(i as u64, c as u64))
                .collect(),
        );
    }
    let mut seen = Vec::new();
    for &p in order {
        let pass = &passes[p];
        let mut sum = p as u64 + 1;
        for u in pass.uses.iter().filter(|u| u.access != Access::Replace) {
            let at = u.resource.index();
            for c in cells(u, &resources[at]) {
                sum = mix(sum, memory[&home(at)][c]);
            }
        }
        for u in pass.uses.iter().filter(|u| u.access != Access::Read) {
            let at = u.resource.index();
            let r = &resources[at];
            let m = memory
                .entry(home(at))
                .or_insert_with(|| vec![0; (r.mips * r.layers) as usize]);
            for c in cells(u, r) {
                m[c] = mix(sum, c as u64);
            }
        }
        if pass.effect {
            seen.push(sum);
        }
    }
    let kept = (0..resources.len())
        .filter(|&i| resources[i].imported)
        .map(|i| memory[&home(i)].clone())
        .collect();
    (kept, seen)
}

#[test]
fn a_planned_frame_leaves_what_the_plain_one_does() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let (mut valid, mut dropped, mut shared, mut refused) = (0, 0, 0, 0);
    for _ in 0..20_000 {
        let resources: Vec<ResourceNode<u32>> = (0..3 + rng.below(8))
            .map(|i| {
                let kind = rng.below(3);
                ResourceNode {
                    name: format!("r{i}"),
                    desc: kind,
                    mips: 1 + kind,
                    layers: 1 + kind % 2,
                    imported: i == 0 || rng.below(6) == 0,
                }
            })
            .collect();
        // Most graphs only read what has been written, so that they are worth
        // planning; the rest are anything, so that refusals are tried too.
        let careful = rng.below(5) != 0;
        let mut written: Vec<bool> = resources.iter().map(|r| r.imported).collect();
        let mut passes = Vec::new();
        for p in 0..2 + rng.below(10) {
            let mut uses: Vec<Use> = Vec::new();
            for _ in 0..1 + rng.below(3) {
                let r = rng.below(resources.len() as u32) as usize;
                let n = &resources[r];
                let mut access = match rng.below(8) {
                    0..=2 => Access::Read,
                    3 => Access::Modify,
                    _ => Access::Replace,
                };
                let part = if rng.below(4) == 0 {
                    Part::one(rng.below(n.mips), rng.below(n.layers))
                } else {
                    Part::ALL
                };
                if careful {
                    if !written[r] {
                        access = Access::Replace;
                    }
                    if uses.iter().any(|u| u.resource.index() == r) {
                        continue;
                    }
                }
                uses.push(Use {
                    resource: ResourceId::from_index(r),
                    access,
                    part,
                });
            }
            for u in &uses {
                let n = &resources[u.resource.index()];
                let whole = u.part == Part::ALL || (n.mips == 1 && n.layers == 1);
                if u.access == Access::Replace && whole {
                    written[u.resource.index()] = true;
                }
            }
            passes.push(PassNode {
                name: format!("p{p}"),
                effect: rng.below(12) == 0,
                uses,
            });
        }
        let Ok(p) = plan(&resources, &passes) else {
            refused += 1;
            continue;
        };
        valid += 1;
        dropped += p.dropped(passes.len());
        let transient = p.slots.iter().flatten().count();
        shared += transient - p.physical.len();

        let every: Vec<usize> = (0..passes.len()).collect();
        let plain = run(&resources, &passes, &every, &|r| r);
        // Shared memory after the imported resources' own.
        let planned = run(&resources, &passes, &p.passes, &|r| {
            p.slots[r].map_or(r, |s| 1000 + s)
        });
        assert_eq!(plain, planned, "{resources:?}\n{passes:?}\n{p:?}");
        for (r, slot) in p.slots.iter().enumerate() {
            if let Some(s) = slot {
                assert_eq!(resources[p.physical[*s].index()].desc, resources[r].desc);
            }
        }
    }
    // The random graphs reach all of it.
    assert!(
        valid > 2000 && refused > 2000,
        "{valid} valid, {refused} refused"
    );
    assert!(
        dropped > 1000 && shared > 100,
        "{dropped} dropped, {shared} shared"
    );
}

fn texture(name: &str, imported: bool) -> ResourceNode<u32> {
    ResourceNode {
        name: name.into(),
        desc: 0,
        mips: 2,
        layers: 1,
        imported,
    }
}

fn pass(name: &str, uses: &[(usize, Access, Part)]) -> PassNode {
    PassNode {
        name: name.into(),
        uses: uses
            .iter()
            .map(|&(r, access, part)| Use {
                resource: ResourceId::from_index(r),
                access,
                part,
            })
            .collect(),
        effect: false,
    }
}

#[test]
fn a_chain_of_effects_takes_two_textures() {
    // screen <- e <- d <- c <- b <- a: each needed only by the next.
    let mut resources: Vec<_> = "abcde"
        .chars()
        .map(|c| texture(&c.to_string(), false))
        .collect();
    resources.push(texture("screen", true));
    let mut passes = vec![pass("first", &[(0, Access::Replace, Part::ALL)])];
    for i in 1..6 {
        passes.push(pass(
            &format!("step {i}"),
            &[
                (i - 1, Access::Read, Part::ALL),
                (i, Access::Replace, Part::ALL),
            ],
        ));
    }
    let p = plan(&resources, &passes).unwrap();
    assert_eq!(p.passes, [0, 1, 2, 3, 4, 5]);
    assert_eq!(p.physical.len(), 2);

    // Nothing wants the screen's old picture, so overwriting it drops the lot.
    passes.push(pass("clear", &[(5, Access::Replace, Part::ALL)]));
    assert_eq!(plan(&resources, &passes).unwrap().passes, [6]);
}

#[test]
fn what_cannot_run_is_refused_by_name() {
    let resources = [texture("a", false), texture("screen", true)];
    let err = |passes: &[PassNode]| plan(&resources, passes).unwrap_err();
    let (pass_name, resource) = ("bad".to_owned(), "a".to_owned());

    let read = pass(
        "bad",
        &[
            (0, Access::Read, Part::ALL),
            (1, Access::Replace, Part::ALL),
        ],
    );
    assert_eq!(
        err(std::slice::from_ref(&read)),
        GraphError::ReadBeforeWrite {
            pass: pass_name.clone(),
            resource: resource.clone()
        }
    );
    // Half written is not written.
    let half = pass("half", &[(0, Access::Replace, Part::mip(0))]);
    assert!(matches!(
        err(&[half.clone(), read.clone()]),
        GraphError::ReadBeforeWrite { .. }
    ));
    let rest = pass(
        "rest",
        &[
            (0, Access::Read, Part::mip(0)),
            (0, Access::Replace, Part::mip(1)),
        ],
    );
    assert_eq!(
        plan(&resources, &[half.clone(), rest, read])
            .unwrap()
            .passes,
        [0, 1, 2]
    );
    // Drawing to what it samples.
    let both = pass(
        "bad",
        &[
            (0, Access::Read, Part::mip(0)),
            (0, Access::Modify, Part::ALL),
        ],
    );
    assert_eq!(
        err(&[half, both]),
        GraphError::Conflict {
            pass: pass_name.clone(),
            resource: resource.clone()
        }
    );
    assert_eq!(
        err(&[pass("bad", &[(0, Access::Replace, Part::mip(2))])]),
        GraphError::OutOfRange {
            pass: pass_name.clone(),
            resource
        }
    );
    assert_eq!(
        err(&[pass("bad", &[(7, Access::Read, Part::ALL)])]),
        GraphError::UnknownResource { pass: pass_name }
    );
}
