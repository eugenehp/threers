//! Biovision `.bvh` motion capture: a skeleton and its motion, read and
//! written.
//!
//! The format most motion-capture libraries are given in (CMU, Mixamo
//! exports, LAFAN1, AMASS conversions). A file is a tree of joints, each
//! with an offset from its parent and the channels it moves on, and then a
//! row of numbers for every frame.
//!
//! ```
//! use threers::loaders::bvh::BvhMotion;
//! use threers::Scene;
//!
//! let text = "HIERARCHY
//! ROOT Hips
//! {
//!   OFFSET 0 90 0
//!   CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
//!   JOINT Spine
//!   {
//!     OFFSET 0 10 0
//!     CHANNELS 3 Zrotation Xrotation Yrotation
//!     End Site
//!     {
//!       OFFSET 0 20 0
//!     }
//!   }
//! }
//! MOTION
//! Frames: 2
//! Frame Time: 0.0333333
//! 0 90 0 0 0 0 0 0 0
//! 5 90 0 0 0 0 90 0 0
//! ";
//! let motion = BvhMotion::parse(text)?;
//! assert_eq!(motion.joints.len(), 2);
//!
//! // In a scene, a hundredth the size (centimetres to metres), with a clip
//! // to play or to retarget onto a character.
//! let mut scene = Scene::new();
//! let root = scene.root;
//! let (nodes, clip) = motion.add_to(&mut scene, root, 0.01);
//! assert_eq!((nodes.len(), clip.tracks.len()), (2, 3));
//! # Ok::<(), threers::loaders::bvh::BvhError>(())
//! ```
//!
//! The joints are objects named as in the file, so
//! [`Bones::of`](crate::rigging::Bones::of) and
//! [`retarget`](crate::rigging::retarget()) carry the motion to a rigged
//! figure. Most files are in centimetres and have the figure in a T-pose at
//! no rotation.

use crate::animation::{AnimationClip, KeyframeTrack, TrackTarget};
use crate::core::{Object3D, ObjectId};
use crate::math::{Quaternion, Vector3};
use crate::scene::Scene;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BvhError(pub String);

impl std::fmt::Display for BvhError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BvhError {}

/// What one number of a frame moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BvhChannel {
    Xposition,
    Yposition,
    Zposition,
    Xrotation,
    Yrotation,
    Zrotation,
}

impl BvhChannel {
    const ALL: [(&'static str, BvhChannel); 6] = [
        ("Xposition", BvhChannel::Xposition),
        ("Yposition", BvhChannel::Yposition),
        ("Zposition", BvhChannel::Zposition),
        ("Xrotation", BvhChannel::Xrotation),
        ("Yrotation", BvhChannel::Yrotation),
        ("Zrotation", BvhChannel::Zrotation),
    ];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|c| c.1 == self).unwrap().0
    }

    /// The axis, and whether it is a turn about it.
    fn axis(self) -> (usize, bool) {
        let n = Self::ALL.iter().position(|c| c.1 == self).unwrap();
        (n % 3, n >= 3)
    }
}

/// One joint of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct BvhJoint {
    pub name: String,
    /// Its parent's number, lower than its own.
    pub parent: Option<usize>,
    /// Where it is from its parent when nothing moves.
    pub offset: Vector3,
    /// Its numbers in a frame, in the file's order. Rotations apply in that
    /// order, each about the axes as the ones before left them.
    pub channels: Vec<BvhChannel>,
    /// Where its bone ends, from the joint, if it has no child joints.
    pub end: Option<Vector3>,
    /// Where its first number is in a frame.
    pub first_channel: usize,
}

/// A skeleton and its motion.
#[derive(Debug, Clone, PartialEq)]
pub struct BvhMotion {
    /// Each after its parent.
    pub joints: Vec<BvhJoint>,
    /// Seconds from one frame to the next.
    pub frame_time: f32,
    /// A row a frame: positions in the file's units, rotations in degrees.
    pub frames: Vec<Vec<f32>>,
}

fn fail<T>(m: impl Into<String>) -> Result<T, BvhError> {
    Err(BvhError(m.into()))
}

struct Words<'a> {
    all: Vec<&'a str>,
    at: usize,
}

impl<'a> Words<'a> {
    fn next(&mut self) -> Result<&'a str, BvhError> {
        let w = self.all.get(self.at).copied();
        self.at += 1;
        w.map_or_else(|| fail("the file ends early"), Ok)
    }

    fn peek(&self) -> Option<&'a str> {
        self.all.get(self.at).copied()
    }

    fn expect(&mut self, word: &str) -> Result<(), BvhError> {
        let got = self.next()?;
        if got.eq_ignore_ascii_case(word) {
            Ok(())
        } else {
            fail(format!("expected {word:?}, and found {got:?}"))
        }
    }

    fn number(&mut self) -> Result<f32, BvhError> {
        let w = self.next()?;
        match w.parse::<f32>() {
            Ok(n) if n.is_finite() => Ok(n),
            _ => fail(format!("{w:?} is not a number")),
        }
    }

    fn vector(&mut self) -> Result<Vector3, BvhError> {
        Ok(Vector3::new(self.number()?, self.number()?, self.number()?))
    }
}

/// The deepest a skeleton may nest: far past any real one, and shallow
/// enough that a file of nothing but braces is refused, not followed.
const DEEPEST: usize = 256;

impl BvhMotion {
    pub fn parse(text: &str) -> Result<BvhMotion, BvhError> {
        let mut w = Words {
            all: text.split_whitespace().collect(),
            at: 0,
        };
        w.expect("HIERARCHY")?;
        let mut joints: Vec<BvhJoint> = Vec::new();
        let mut channels = 0;
        // The joints that are open, innermost last.
        let mut open: Vec<usize> = Vec::new();
        loop {
            let word = w.next()?;
            if word.eq_ignore_ascii_case("MOTION") {
                break;
            }
            if word == "}" {
                if open.pop().is_none() {
                    return fail("a brace closes nothing");
                }
                continue;
            }
            if word.eq_ignore_ascii_case("End") {
                w.expect("Site")?;
                w.expect("{")?;
                w.expect("OFFSET")?;
                let end = w.vector()?;
                w.expect("}")?;
                match open.last() {
                    Some(&j) => joints[j].end = Some(end),
                    None => return fail("an end site is in no joint"),
                }
                continue;
            }
            let root = word.eq_ignore_ascii_case("ROOT");
            if !root && !word.eq_ignore_ascii_case("JOINT") {
                return fail(format!("expected a joint, and found {word:?}"));
            }
            if root != open.is_empty() {
                return fail("a ROOT is inside a joint, or a JOINT is in none");
            }
            if open.len() >= DEEPEST {
                return fail("the joints nest too deep");
            }
            // A name may have spaces in it: everything up to the brace.
            let mut name = String::new();
            while w.peek().is_some_and(|n| n != "{") {
                if !name.is_empty() {
                    name.push(' ');
                }
                name.push_str(w.next()?);
            }
            w.expect("{")?;
            w.expect("OFFSET")?;
            let offset = w.vector()?;
            let mut list = Vec::new();
            if w.peek().is_some_and(|c| c.eq_ignore_ascii_case("CHANNELS")) {
                w.next()?;
                let count = w.number()?;
                if !(0.0..=6.0).contains(&count) || count.fract() != 0.0 {
                    return fail("a joint has up to six channels");
                }
                for _ in 0..count as usize {
                    let c = w.next()?;
                    let found = (BvhChannel::ALL.iter()).find(|k| k.0.eq_ignore_ascii_case(c));
                    match found {
                        Some(k) if !list.contains(&k.1) => list.push(k.1),
                        Some(_) => return fail(format!("the channel {c:?} is there twice")),
                        None => return fail(format!("{c:?} is not a channel")),
                    }
                }
            }
            joints.push(BvhJoint {
                name,
                parent: open.last().copied(),
                offset,
                first_channel: channels,
                end: None,
                channels: list,
            });
            channels += joints[joints.len() - 1].channels.len();
            open.push(joints.len() - 1);
        }
        if !open.is_empty() {
            return fail("a joint is not closed");
        }
        if joints.is_empty() {
            return fail("there are no joints");
        }
        w.expect("Frames:")?;
        let count = w.number()?;
        w.expect("Frame")?;
        w.expect("Time:")?;
        let frame_time = w.number()?;
        if frame_time <= 0.0 {
            return fail("the time of a frame must be above nothing");
        }
        let left = w.all.len().saturating_sub(w.at);
        let promised = (count as usize).checked_mul(channels);
        if count < 0.0 || count.fract() != 0.0 || promised != Some(left) {
            return fail(format!(
                "{count} frames of {channels} numbers were promised, and there are {left} numbers"
            ));
        }
        let mut frames = Vec::with_capacity(count as usize);
        for _ in 0..count as usize {
            let mut row = Vec::with_capacity(channels);
            for _ in 0..channels {
                row.push(w.number()?);
            }
            frames.push(row);
        }
        Ok(BvhMotion {
            joints,
            frame_time,
            frames,
        })
    }

    /// How long the motion is, in seconds: from its first frame to its last.
    pub fn duration(&self) -> f32 {
        self.frame_time * self.frames.len().saturating_sub(1) as f32
    }

    /// Where a joint is from its parent and how it is turned, at a frame.
    /// A joint's position channels are added to its offset.
    pub fn local(&self, joint: usize, frame: usize) -> (Vector3, Quaternion) {
        let j = &self.joints[joint];
        let mut at = j.offset.to_array();
        let mut q = Quaternion::identity();
        let row = self.frames.get(frame);
        for (k, c) in j.channels.iter().enumerate() {
            let v = row.and_then(|r| r.get(j.first_channel + k)).copied();
            let (axis, turns) = c.axis();
            let v = v.unwrap_or(0.0);
            if turns {
                let mut about = [0.0; 3];
                about[axis] = 1.0;
                let about = Vector3::new(about[0], about[1], about[2]);
                q = q * Quaternion::from_axis_angle(about, v.to_radians());
            } else {
                at[axis] += v;
            }
        }
        (Vector3::new(at[0], at[1], at[2]), q.normalize())
    }

    /// Adds the skeleton under `parent` as objects named as the joints are,
    /// in the pose of no rotation, `scale` times the file's size, and
    /// returns them in the joints' order with the motion as a clip on them:
    /// a rotation track for every joint that turns and a position track for
    /// every joint that moves.
    pub fn add_to(
        &self,
        scene: &mut Scene,
        parent: ObjectId,
        scale: f32,
    ) -> (Vec<ObjectId>, AnimationClip) {
        let mut nodes: Vec<ObjectId> = Vec::new();
        for j in &self.joints {
            let mut o = Object3D::group();
            o.name = j.name.clone();
            o.position = j.offset * scale;
            let over = j.parent.map_or(parent, |p| nodes[p]);
            nodes.push(scene.add_to(over, o));
        }
        let times: Vec<f32> = (0..self.frames.len())
            .map(|f| f as f32 * self.frame_time)
            .collect();
        let mut tracks = Vec::new();
        for (n, j) in self.joints.iter().enumerate() {
            let all: Vec<(Vector3, Quaternion)> =
                (0..self.frames.len()).map(|f| self.local(n, f)).collect();
            if j.channels.iter().any(|c| !c.axis().1) {
                let values = all.iter().map(|p| p.0 * scale).collect();
                let target = TrackTarget::Position;
                tracks.push(KeyframeTrack::vector(
                    nodes[n],
                    target,
                    times.clone(),
                    values,
                ));
            }
            if j.channels.iter().any(|c| c.axis().1) {
                // Each on the side of the one before, so that blending
                // between frames goes the short way.
                let mut values: Vec<Quaternion> = Vec::with_capacity(all.len());
                for (_, q) in &all {
                    let flip = values.last().is_some_and(|l| l.dot(*q) < 0.0);
                    values.push(if flip {
                        Quaternion::new(-q.x, -q.y, -q.z, -q.w)
                    } else {
                        *q
                    });
                }
                let target = TrackTarget::Quaternion;
                tracks.push(KeyframeTrack::quaternion(
                    nodes[n],
                    target,
                    times.clone(),
                    values,
                ));
            }
        }
        (nodes, AnimationClip::new("bvh", self.duration(), tracks))
    }

    /// The file's text.
    pub fn write(&self) -> String {
        let mut out = String::from("HIERARCHY\n");
        let depth = |mut j: usize| {
            let mut d = 0;
            while let Some(p) = self.joints[j].parent {
                (j, d) = (p, d + 1);
            }
            d
        };
        let mut open: Vec<usize> = Vec::new();
        let pad = |d: usize| "  ".repeat(d);
        let close = |out: &mut String, open: &mut Vec<usize>, to: usize| {
            while open.len() > to {
                let j = open.pop().unwrap();
                let d = open.len();
                if let Some(e) = self.joints[j].end {
                    let p = pad(d + 1);
                    out.push_str(&format!(
                        "{p}End Site\n{p}{{\n{p}  OFFSET {} {} {}\n{p}}}\n",
                        e.x, e.y, e.z
                    ));
                }
                out.push_str(&format!("{}}}\n", pad(d)));
            }
        };
        for (n, j) in self.joints.iter().enumerate() {
            let d = depth(n);
            close(&mut out, &mut open, d);
            let kind = if j.parent.is_none() { "ROOT" } else { "JOINT" };
            let p = pad(d);
            out.push_str(&format!("{p}{kind} {}\n{p}{{\n", j.name));
            let o = j.offset;
            out.push_str(&format!("{p}  OFFSET {} {} {}\n", o.x, o.y, o.z));
            let names: Vec<&str> = j.channels.iter().map(|c| c.name()).collect();
            let list = names.join(" ");
            out.push_str(&format!("{p}  CHANNELS {} {list}\n", names.len()));
            open.push(n);
        }
        close(&mut out, &mut open, 0);
        out.push_str(&format!(
            "MOTION\nFrames: {}\nFrame Time: {}\n",
            self.frames.len(),
            self.frame_time
        ));
        for row in &self.frames {
            let row: Vec<String> = row.iter().map(|v| v.to_string()).collect();
            out.push_str(&row.join(" "));
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WALK: &str = "HIERARCHY
ROOT Hips
{
	OFFSET 0.0 0.0 0.0
	CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
	JOINT Left Up Leg
	{
		OFFSET 10 0 0
		CHANNELS 3 Zrotation Xrotation Yrotation
		JOINT LeftLeg
		{
			OFFSET 0 -40 0
			CHANNELS 3 Zrotation Xrotation Yrotation
			End Site
			{
				OFFSET 0 -40 5
			}
		}
	}
	JOINT Spine
	{
		OFFSET 0 10 0
		CHANNELS 3 Yrotation Xrotation Zrotation
		End Site
		{
			OFFSET 0 50 0
		}
	}
}
MOTION
Frames:	3
Frame Time:	0.5
0 90 0   0 0 0    0 0 0    0 0 0   0 0 0
0 90 10  90 0 0   0 90 0   0 0 0   0 0 90
4 92 20  0 0 90   0 0 0    0 45 0  90 90 0
";

    fn near(a: Vector3, b: Vector3) {
        assert!((a - b).length() < 1e-4, "{a:?} {b:?}");
    }

    #[test]
    fn a_file_is_read_as_joints_and_frames() {
        let m = BvhMotion::parse(WALK).unwrap();
        let names: Vec<&str> = m.joints.iter().map(|j| j.name.as_str()).collect();
        assert_eq!(names, ["Hips", "Left Up Leg", "LeftLeg", "Spine"]);
        let parents: Vec<Option<usize>> = m.joints.iter().map(|j| j.parent).collect();
        assert_eq!(parents, [None, Some(0), Some(1), Some(0)]);
        assert_eq!(m.joints[2].end, Some(Vector3::new(0.0, -40.0, 5.0)));
        assert_eq!(m.joints[1].end, None);
        assert_eq!(m.joints[3].first_channel, 12);
        assert_eq!((m.frames.len(), m.frames[0].len()), (3, 15));
        assert_eq!((m.frame_time, m.duration()), (0.5, 1.0));
    }

    /// Rotations apply in the order they are listed, each about the axes as
    /// the ones before left them: checked against the turns worked by hand.
    #[test]
    fn a_pose_is_what_its_channels_say() {
        let m = BvhMotion::parse(WALK).unwrap();
        let mut scene = Scene::new();
        let root = scene.root;
        let (nodes, clip) = m.add_to(&mut scene, root, 1.0);
        let pose = |scene: &mut Scene, frame: usize| {
            for (n, &node) in nodes.iter().enumerate() {
                let (at, q) = m.local(n, frame);
                let o = scene.get_mut(node).unwrap();
                (o.position, o.quaternion) = (at, q);
            }
            scene.update_world();
        };
        let at = |scene: &Scene, n: usize| {
            let e = scene.get(nodes[n]).unwrap().matrix_world.elements;
            Vector3::new(e[12], e[13], e[14])
        };
        pose(&mut scene, 0);
        near(at(&scene, 2), Vector3::new(10.0, 50.0, 0.0));
        // Hips a quarter turn about z: the leg's +x offset points up. Then
        // the leg a quarter turn about its own x, which after the hips'
        // turn is the world's y: the shin's -y (the world's +x after the
        // hips) swings to the world's -z.
        pose(&mut scene, 1);
        near(at(&scene, 0), Vector3::new(0.0, 90.0, 10.0));
        near(at(&scene, 1), Vector3::new(0.0, 100.0, 10.0));
        near(at(&scene, 2), Vector3::new(0.0, 100.0, -30.0));
        // The spine lists y, x, z and turns about z alone here: its own
        // z, unmoved by the hips' turn about z.
        let tip =
            Vector3::new(0.0, 50.0, 0.0).apply_matrix4(&scene.get(nodes[3]).unwrap().matrix_world);
        near(tip, Vector3::new(-10.0, 40.0, 10.0));
        // Hips: z then x then y listed, only y turned.
        pose(&mut scene, 2);
        near(at(&scene, 1), Vector3::new(4.0, 92.0, 10.0));
        // Spine "Yrotation Xrotation Zrotation" = 90 90 0: about y, then
        // about the x that turn left.
        let (_, q) = m.local(3, 2);
        let y = Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 1.5707964);
        let x = Quaternion::from_axis_angle(Vector3::new(1.0, 0.0, 0.0), 1.5707964);
        assert!(q.dot(y * x).abs() > 0.99999);
        // The clip holds the same poses, on the joints that move.
        assert_eq!(clip.tracks.len(), 5);
        assert_eq!(clip.duration, 1.0);
        let hips = clip
            .tracks
            .iter()
            .find(|t| matches!(t.target, TrackTarget::Position))
            .unwrap();
        assert_eq!(hips.object, nodes[0]);
        near(
            hips.sample_vector(0.75).unwrap(),
            Vector3::new(2.0, 91.0, 15.0),
        );
        assert_eq!(scene.get(nodes[1]).unwrap().name, "Left Up Leg");
        // Scaled, offsets and positions both are.
        let mut small = Scene::new();
        let root = small.root;
        let (nodes, clip) = m.add_to(&mut small, root, 0.01);
        near(
            small.get(nodes[2]).unwrap().position,
            Vector3::new(0.0, -0.4, 0.0),
        );
        near(
            clip.tracks[0].sample_vector(0.0).unwrap(),
            Vector3::new(0.0, 0.9, 0.0),
        );
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let m = BvhMotion::parse(WALK).unwrap();
        let again = BvhMotion::parse(&m.write()).unwrap();
        assert_eq!(m, again);
        assert_eq!(m.write(), again.write());
    }

    #[test]
    fn broken_files_are_refused_and_none_panics() {
        for (text, why) in [
            ("", "ends early"),
            ("MOTION", "expected"),
            ("HIERARCHY MOTION Frames: 0 Frame Time: 1", "no joints"),
            ("HIERARCHY JOINT a { OFFSET 0 0 0 } MOTION", "ROOT"),
            ("HIERARCHY ROOT a { OFFSET 0 0 } }", "not a number"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 CHANNELS 1 Wrotation }", "not a channel"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 CHANNELS 2 Xrotation Xrotation }", "twice"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 CHANNELS 9 }", "six"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 MOTION", "not closed"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 BONE b", "expected a joint"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 } } MOTION", "closes nothing"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 CHANNELS 1 Xrotation } MOTION Frames: 2 Frame Time: 0.1 1", "promised"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 CHANNELS 1 Xrotation } MOTION Frames: 1 Frame Time: 0 1", "above nothing"),
            ("HIERARCHY ROOT a { OFFSET 0 0 0 CHANNELS 1 Xrotation } MOTION Frames: 1 Frame Time: 0.1 nan", "not a number"),
        ] {
            let e = BvhMotion::parse(text).unwrap_err();
            assert!(e.0.contains(why), "{text:?}: {e}");
        }
        // Cut anywhere, it is an error and not a panic.
        for end in 0..WALK.len() {
            if WALK.is_char_boundary(end) {
                let _ = BvhMotion::parse(&WALK[..end]);
            }
        }
        let deep = format!(
            "HIERARCHY ROOT a {{ OFFSET 0 0 0 {}",
            "JOINT b { OFFSET 0 0 0 ".repeat(5000)
        );
        assert!(BvhMotion::parse(&deep).unwrap_err().0.contains("deep"));
        // Nor does a file with its bytes changed at random, or a count of
        // frames past all counting.
        let huge = WALK.replace("Frames:\t3", "Frames: 1e30");
        assert!(BvhMotion::parse(&huge).unwrap_err().0.contains("promised"));
        let with = b"{} \n0123456789.-eE+:ROOTJINSMCHALFrames";
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        for _ in 0..4000 {
            let mut bytes = WALK.as_bytes().to_vec();
            for _ in 0..1 + next() % 4 {
                let at = next() % bytes.len();
                match next() % 3 {
                    0 => bytes[at] = with[next() % with.len()],
                    1 => {
                        bytes.remove(at);
                    }
                    _ => bytes.insert(at, with[next() % with.len()]),
                }
            }
            if let Ok(m) = BvhMotion::parse(&String::from_utf8_lossy(&bytes)) {
                // What does read can be posed, put in a scene and written.
                let mut scene = Scene::new();
                let root = scene.root;
                m.add_to(&mut scene, root, 1.0);
                let _ = m.write();
            }
        }

        let still =
            BvhMotion::parse("HIERARCHY ROOT a { OFFSET 1 2 3 } MOTION Frames: 0 Frame Time: 1")
                .unwrap();
        assert_eq!(still.duration(), 0.0);
        assert_eq!(still.local(0, 7).0, Vector3::new(1.0, 2.0, 3.0));
    }
}
