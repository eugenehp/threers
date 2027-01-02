//! A motion made for one skeleton, played on another.

use super::{fail, RigError};
use crate::animation::{AnimationClip, KeyframeTrack, TrackTarget};
use crate::core::ObjectId;
use crate::math::{Matrix4, Quaternion, Vector3};
use crate::scene::Scene;
use std::collections::HashMap;

/// The joints of a figure in a scene, as they stand now.
#[derive(Debug, Clone)]
pub struct Bones {
    nodes: Vec<ObjectId>,
    names: Vec<String>,
    parents: Vec<Option<usize>>,
    local: Vec<(Vector3, Quaternion, Vector3)>,
    /// What the first of them is in.
    above: Matrix4,
    world: Vec<(Matrix4, Quaternion)>,
}

impl Bones {
    /// Everything under `root` and itself, in the pose it has: take it while
    /// the figure is in its rest pose, before any clip plays.
    pub fn of(scene: &mut Scene, root: ObjectId) -> Result<Bones, RigError> {
        scene.update_world();
        let Some(first) = scene.get(root) else {
            return fail("the skeleton is not in the scene");
        };
        let above = first
            .parent
            .and_then(|p| scene.get(p))
            .map_or(Matrix4::identity(), |p| p.matrix_world);
        let mut bones = Bones {
            nodes: Vec::new(),
            names: Vec::new(),
            parents: Vec::new(),
            local: Vec::new(),
            above,
            world: Vec::new(),
        };
        let mut stack = vec![(root, None)];
        while let Some((id, parent)) = stack.pop() {
            let Some(o) = scene.get(id) else { continue };
            let n = bones.nodes.len();
            bones.nodes.push(id);
            bones.names.push(o.name.clone());
            bones.parents.push(parent);
            bones.local.push((o.position, o.quaternion, o.scale));
            stack.extend(o.children.iter().rev().map(|&c| (c, Some(n))));
        }
        bones.world = bones.place(&bones.local);
        Ok(bones)
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn nodes(&self) -> &[ObjectId] {
        &self.nodes
    }

    /// The number of a joint by its name.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }

    /// Where each joint is in the world, and how it is turned.
    fn place(&self, local: &[(Vector3, Quaternion, Vector3)]) -> Vec<(Matrix4, Quaternion)> {
        let mut out: Vec<(Matrix4, Quaternion)> = Vec::with_capacity(local.len());
        let above = (self.above, self.above.decompose().1);
        for (i, &(p, q, s)) in local.iter().enumerate() {
            let under = self.parents[i].map_or(above, |p| out[p]);
            out.push((
                under.0.multiply(&Matrix4::compose(p, q, s)),
                under.1.multiply(q).normalize(),
            ));
        }
        out
    }

    /// Where a joint is in the world.
    pub fn at(&self, i: usize) -> Vector3 {
        place_of(&self.world[i].0)
    }
}

fn place_of(m: &Matrix4) -> Vector3 {
    let e = &m.elements;
    Vector3::new(e[12], e[13], e[14])
}

/// How [`retarget()`] carries a motion over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetargetOptions {
    /// Keys a second.
    pub rate: f32,
    /// How much further the other figure goes; `None` is by how high the hips
    /// of the two stand.
    pub stride: Option<f32>,
    /// Which way is up in the other figure's world.
    pub up: Vector3,
    /// Turns the first figure's world to the other's: for one that looks along
    /// another axis, or has another up.
    pub turn: Quaternion,
    /// Keeps a foot where it is while the first figure stands on it, which
    /// other legs would make slide.
    pub plant_feet: bool,
}

impl Default for RetargetOptions {
    fn default() -> Self {
        RetargetOptions {
            rate: 30.0,
            stride: None,
            up: Vector3::new(0.0, 1.0, 0.0),
            turn: Quaternion::IDENTITY,
            plant_feet: true,
        }
    }
}

/// A joint's name in words: its side, what it is, and its number.
fn words(name: &str) -> Option<(char, &'static str, u32)> {
    let name = name.rsplit([':', '|']).next().unwrap_or(name);
    // Words start at capitals, and end at signs and digits.
    let mut parts: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in name.chars() {
        let new = !c.is_alphanumeric()
            || c.is_uppercase() && !last.is_uppercase()
            || c.is_ascii_digit() != last.is_ascii_digit();
        if new || parts.is_empty() {
            parts.push(String::new());
        }
        if c.is_alphanumeric() {
            parts.last_mut()?.extend(c.to_lowercase());
        }
        last = c;
    }
    parts.retain(|p| !p.is_empty());
    let mut side = ' ';
    let mut number = 0;
    let mut text = String::new();
    for p in &parts {
        match p.as_str() {
            "l" | "left" => side = 'l',
            "r" | "right" => side = 'r',
            "mixamorig" | "bip" | "def" | "org" | "bone" | "jnt" | "joint" | "b" | "j" => {}
            p if p.parse::<u32>().is_ok() => {
                number = if text.is_empty() {
                    0
                } else {
                    p.parse().unwrap_or(0)
                };
            }
            p => text.push_str(p),
        }
    }
    for (word, s) in [("left", 'l'), ("right", 'r')] {
        if let Some(t) = text.strip_prefix(word).or(text.strip_suffix(word)) {
            (text, side) = (t.to_string(), s);
        }
    }
    const KNOWN: [(&str, &[&str]); 20] = [
        ("hips", &["hips", "hip", "pelvis"]),
        (
            "spine",
            &["spine", "chest", "upperchest", "torso", "abdomen"],
        ),
        ("neck", &["neck"]),
        ("head", &["head"]),
        ("shoulder", &["shoulder", "clavicle", "collar"]),
        ("arm", &["arm", "upperarm", "uparm", "armupper"]),
        (
            "forearm",
            &["forearm", "lowerarm", "lowarm", "elbow", "armlower"],
        ),
        ("hand", &["hand", "wrist"]),
        ("upleg", &["upleg", "upperleg", "thigh", "legupper"]),
        (
            "leg",
            &[
                "leg", "lowerleg", "lowleg", "calf", "shin", "knee", "leglower",
            ],
        ),
        ("foot", &["foot", "ankle"]),
        ("toe", &["toe", "toebase", "ball", "toes"]),
        ("thumb", &["thumb", "handthumb"]),
        ("index", &["index", "handindex", "findex"]),
        ("middle", &["middle", "handmiddle", "fmiddle"]),
        ("ring", &["ring", "handring", "fring"]),
        (
            "pinky",
            &["pinky", "handpinky", "little", "handlittle", "fpinky"],
        ),
        ("eye", &["eye"]),
        ("jaw", &["jaw"]),
        ("tail", &["tail"]),
    ];
    let known = KNOWN.iter().find(|k| k.1.contains(&text.as_str()))?;
    // A hip on one side is a thigh's.
    let word = if known.0 == "hips" && side != ' ' {
        "upleg"
    } else {
        known.0
    };
    Some((side, word, number))
}

/// The joints of two figures that are the same, by their names, as numbers in
/// the first and the other.
///
/// Knows the names of Mixamo, Unreal, Unity, Blender, 3ds Max and VRM, with
/// left and right in front or behind. Spines of another number of joints are
/// matched by how far along they are. What is left over keeps its place.
///
/// ```
/// use threers::rigging::{match_names, Bones};
/// use threers::{Object3D, Scene};
///
/// let mut scene = Scene::new();
/// let mut chain = |names: [&str; 3]| {
///     let mut at = scene.root;
///     let mut first = None;
///     for n in names {
///         let mut o = Object3D::group();
///         o.name = n.into();
///         at = scene.add_to(at, o);
///         first.get_or_insert(at);
///     }
///     Bones::of(&mut scene, first.unwrap()).unwrap()
/// };
/// let a = chain(["mixamorig:LeftUpLeg", "mixamorig:LeftLeg", "mixamorig:LeftFoot"]);
/// let b = chain(["thigh_l", "calf_l", "foot_l"]);
/// assert_eq!(match_names(&a, &b), [(0, 0), (1, 1), (2, 2)]);
/// ```
pub fn match_names(from: &Bones, to: &Bones) -> Vec<(usize, usize)> {
    type Kind = (char, &'static str);
    // Those of one kind, in the order of their numbers.
    let kinds = |b: &Bones| {
        let mut all: HashMap<Kind, Vec<(u32, usize)>> = HashMap::new();
        for (i, n) in b.names.iter().enumerate() {
            if let Some((side, word, number)) = words(n) {
                all.entry((side, word)).or_default().push((number, i));
            }
        }
        for (kind, list) in &mut all {
            // Spines are as they follow each other, whatever they are called.
            if kind.1 != "spine" {
                list.sort();
            }
        }
        all
    };
    let (a, b) = (kinds(from), kinds(to));
    let mut out = Vec::new();
    for (kind, other) in b {
        let Some(own) = a.get(&kind) else { continue };
        let (n, m) = (own.len(), other.len());
        let chain = ["spine", "thumb", "index", "middle", "ring", "pinky", "tail"];
        if !chain.contains(&kind.1) {
            out.push((own[0].1, other[0].1));
        } else if kind.1 == "spine" && n != m && n > 1 {
            let mut last = None;
            for (k, o) in other.iter().enumerate() {
                let t = if m == 1 {
                    1.0
                } else {
                    k as f64 / (m - 1) as f64
                };
                let i = (t * (n - 1) as f64).round() as usize;
                if last != Some(i) {
                    out.push((own[i].1, o.1));
                }
                last = Some(i);
            }
        } else {
            out.extend(own.iter().zip(&other).map(|(a, b)| (a.1, b.1)));
        }
    }
    out.sort_by_key(|p| p.1);
    out
}

/// Makes a clip for `from` into one for `to`, whose joints are `pairs`.
///
/// Each joint is turned in the world as the first figure's is from its rest
/// pose, so names, axes and proportions may differ, and so may the rest poses:
/// one with its arms down follows one with its arms out. The hips go as far as
/// the legs are long. Joints that are not in `pairs` keep their place on their
/// parent.
pub fn retarget(
    clip: &AnimationClip,
    from: &Bones,
    to: &Bones,
    pairs: &[(usize, usize)],
    options: &RetargetOptions,
) -> Result<AnimationClip, RigError> {
    if pairs.is_empty() {
        return fail("no joints of the two are the same");
    }
    if pairs
        .iter()
        .any(|p| p.0 >= from.nodes.len() || p.1 >= to.nodes.len())
    {
        return fail("there is no joint of that number");
    }
    if !(options.rate > 0.0 && options.rate.is_finite() && clip.duration.is_finite()) {
        return fail("the keys a second are not above 0");
    }
    let of: HashMap<usize, usize> = pairs.iter().map(|&(a, b)| (b, a)).collect();
    let over = |mut i: usize| {
        while let Some(p) = to.parents[i] {
            if of.contains_key(&p) {
                return Some(p);
            }
            i = p;
        }
        None
    };
    let turn = options.turn.normalize();
    let back = turn.conjugate();

    // What lays the other's bone along the first's, both at rest.
    let mut lay: Vec<Quaternion> = vec![Quaternion::IDENTITY; to.nodes.len()];
    let mut mapped: Vec<usize> = of.keys().copied().collect();
    mapped.sort_unstable();
    let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
    for &j in &mapped {
        if let Some(p) = over(j) {
            children.entry(p).or_default().push(j);
        }
    }
    for &j in &mapped {
        lay[j] = match children.get(&j).map(Vec::as_slice) {
            Some([c]) => {
                let a = (to.at(*c) - to.at(j)).normalize();
                let b = (from.at(of[c]) - from.at(of[&j])).normalize();
                let b = b.apply_quaternion(turn);
                if a.length() > 0.5 && b.length() > 0.5 {
                    Quaternion::from_unit_vectors(a, b)
                } else {
                    Quaternion::IDENTITY
                }
            }
            // A hand follows the arm it is on.
            None => over(j).map_or(Quaternion::IDENTITY, |p| lay[p]),
            Some(_) => Quaternion::IDENTITY,
        };
    }
    let Some(&hips) = mapped.iter().find(|&&j| over(j).is_none()) else {
        return fail("no joints of the two are the same");
    };
    let up = options.up.normalize();
    let tall = |low: f32, high: f32| (high - low).abs();
    let stride = options.stride.unwrap_or_else(|| {
        let low = |f: &dyn Fn(usize) -> f32| mapped.iter().map(|&j| f(j)).fold(f32::MAX, f32::min);
        let own = |j: usize| to.at(j).dot(up);
        let his = |j: usize| from.at(of[&j]).apply_quaternion(turn).dot(up);
        let (a, b) = (tall(low(&own), own(hips)), tall(low(&his), his(hips)));
        if a > 1e-6 && b > 1e-6 {
            a / b
        } else {
            1.0
        }
    });

    let mut tracks: HashMap<ObjectId, Vec<&KeyframeTrack>> = HashMap::new();
    for t in &clip.tracks {
        tracks.entry(t.object).or_default().push(t);
    }
    let steps = ((clip.duration * options.rate).ceil() as usize).max(1);
    let times: Vec<f32> = (0..=steps)
        .map(|i| (i as f32 / options.rate).min(clip.duration))
        .collect();
    let mut poses: Vec<Vec<(Vector3, Quaternion, Vector3)>> = Vec::new();
    let mut his: Vec<Vec<Vector3>> = Vec::new();
    for &t in &times {
        let mut local = from.local.clone();
        for (l, node) in local.iter_mut().zip(&from.nodes) {
            for track in tracks.get(node).into_iter().flatten() {
                match track.target {
                    TrackTarget::Position => l.0 = track.sample_vector(t).unwrap_or(l.0),
                    TrackTarget::Quaternion => l.1 = track.sample_quaternion(t).unwrap_or(l.1),
                    TrackTarget::Scale => l.2 = track.sample_vector(t).unwrap_or(l.2),
                    _ => {}
                }
            }
        }
        let world = from.place(&local);
        his.push(world.iter().map(|w| place_of(&w.0)).collect());
        let mut own = to.local.clone();
        let mut placed: Vec<(Matrix4, Quaternion)> = Vec::with_capacity(own.len());
        let above = (to.above, to.above.decompose().1);
        for j in 0..own.len() {
            let under = to.parents[j].map_or(above, |p| placed[p]);
            if let Some(&i) = of.get(&j) {
                let turned = world[i].1.multiply(from.world[i].1.conjugate());
                let turned = turn.multiply(turned).multiply(back);
                let now = turned.multiply(lay[j]).multiply(to.world[j].1);
                own[j].1 = under.1.conjugate().multiply(now).normalize();
                if j == hips {
                    let gone = place_of(&world[i].0) - from.at(i);
                    let gone = gone.apply_quaternion(turn) * stride;
                    own[j].0 = (to.at(j) + gone).apply_matrix4(&under.0.invert());
                }
            }
            let (p, q, s) = own[j];
            placed.push((
                under.0.multiply(&Matrix4::compose(p, q, s)),
                under.1.multiply(q).normalize(),
            ));
        }
        poses.push(own);
    }
    if options.plant_feet {
        for &j in &mapped {
            let foot = matches!(words(&to.names[j]), Some((_, "foot", _)));
            let knee = to.parents[j];
            if let (true, Some(knee), Some(thigh)) = (foot, knee, knee.and_then(|k| to.parents[k]))
            {
                let size = to.at(j).distance_to(to.at(thigh)) / stride.max(1e-6);
                plant(to, [thigh, knee, j], &his, of[&j], size, &times, &mut poses);
            }
        }
    }

    let mut out = Vec::new();
    for &j in &mapped {
        let node = to.nodes[j];
        let turns: Vec<Quaternion> = poses.iter().map(|p| p[j].1).collect();
        let target = TrackTarget::Quaternion;
        out.push(KeyframeTrack::quaternion(
            node,
            target,
            times.clone(),
            turns,
        ));
        if j == hips {
            let places = poses.iter().map(|p| p[j].0).collect();
            let target = TrackTarget::Position;
            out.push(KeyframeTrack::vector(node, target, times.clone(), places));
        }
    }
    Ok(AnimationClip::new(clip.name.clone(), clip.duration, out))
}

/// Holds a foot where it is for as long as the first figure's does not move,
/// by bending the leg to it.
fn plant(
    to: &Bones,
    leg: [usize; 3],
    his: &[Vec<Vector3>],
    own: usize,
    size: f32,
    times: &[f32],
    poses: &mut [Vec<(Vector3, Quaternion, Vector3)>],
) {
    /// As much of a leg as a standing foot moves in a second.
    const STILL: f32 = 0.25;
    /// How long it takes to let go, in seconds.
    const EASE: f32 = 0.1;
    let n = times.len();
    let still = |i: usize| {
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let d = his[b][own].distance_to(his[a][own]);
        d <= STILL * size * (times[b] - times[a]).max(1e-6)
    };
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for i in (0..n).filter(|&i| still(i)) {
        match runs.last_mut() {
            Some(r) if r.1 + 1 == i => r.1 = i,
            _ => runs.push((i, i)),
        }
    }
    let world: Vec<Vec<(Matrix4, Quaternion)>> = poses.iter().map(|p| to.place(p)).collect();
    let foot = |i: usize| place_of(&world[i][leg[2]].0);
    let mut moved = vec![Vector3::ZERO; n];
    let mut share = vec![0.0f32; n];
    for (a, b) in runs {
        if times[b] - times[a] < 0.05 {
            continue;
        }
        let mean = (a..=b).fold(Vector3::ZERO, |s, i| s + foot(i)) * (1.0 / (b - a + 1) as f32);
        for i in 0..n {
            let off = (times[a] - times[i]).max(times[i] - times[b]).max(0.0);
            let w = 1.0 - off / EASE;
            if w > share[i] {
                let end = foot(i.clamp(a, b));
                share[i] = w;
                moved[i] = (mean - end) * w;
            }
        }
    }
    for i in 0..n {
        if moved[i].length() < 1e-7 {
            continue;
        }
        let w = &world[i];
        let [a, b, c] = leg.map(|j| place_of(&w[j].0));
        let goal = c + moved[i];
        let (l, m) = (a.distance_to(b), b.distance_to(c));
        let far = a
            .distance_to(goal)
            .clamp((l - m).abs() * 1.001, (l + m) * 0.9999);
        if l < 1e-6 || m < 1e-6 {
            continue;
        }
        let way = (goal - a).normalize();
        // The knee stays on the side it is on.
        let old = (c - a).normalize();
        let bend = (b - a) - old * (b - a).dot(old);
        let bend = bend.apply_quaternion(Quaternion::from_unit_vectors(old, way));
        let side = if bend.length() > 1e-6 {
            bend.normalize()
        } else {
            continue;
        };
        let along = (l * l - m * m + far * far) / (2.0 * far);
        let up = (l * l - along * along).max(0.0).sqrt();
        let knee = a + way * along + side * up;
        let end = a + way * far;
        let first = Quaternion::from_unit_vectors((b - a).normalize(), (knee - a).normalize());
        let thigh = first.multiply(w[leg[0]].1);
        let low = first.multiply(w[leg[1]].1);
        let shin = (c - b).normalize().apply_quaternion(first);
        let second = Quaternion::from_unit_vectors(shin, (end - knee).normalize());
        let low = second.multiply(low);
        let above = to.parents[leg[0]].map_or(to.above.decompose().1, |p| w[p].1);
        poses[i][leg[0]].1 = above.conjugate().multiply(thigh).normalize();
        poses[i][leg[1]].1 = thigh.conjugate().multiply(low).normalize();
        poses[i][leg[2]].1 = low.conjugate().multiply(w[leg[2]].1).normalize();
    }
}
