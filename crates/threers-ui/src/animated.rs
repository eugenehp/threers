//! Images that move: a GIF's or an animated PNG's frames, each shown for
//! its time, looped as the file says. The frames are decoded already
//! (threers decodes GIF and APNG: `threers::ui::decode_animated_image`);
//! this plays them, as time goes by in [`Ui::step`] (or the input's tick).
//!
//! Out of sight (scrolled away, on a page not shown) it waits where it is,
//! and asks for no frames, as a spinner does.
//!
//! Where the system asks for reduced motion
//! ([`Ui::set_reduce_motion`](crate::Ui::set_reduce_motion)), an animated
//! image holds its first frame, as browsers do for `prefers-reduced-motion`
//! where the page asks; [`Ui::set_animation_playing`] plays or pauses one
//! (a play button over it).
//!
//! ```
//! use threers_ui::animated::AnimatedImage;
//! use threers_ui::image::Image;
//! use threers_ui::{style, Ui};
//!
//! let frame = |v: u8| Image::new(2, 2, vec![v; 16]).unwrap();
//! let spin = AnimatedImage::new(vec![(frame(0), 0.1), (frame(255), 0.1)], 0).unwrap();
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let n = ui.add_animated_image(root, style! { width: 2px; height: 2px; }, spin);
//! // (it plays while it shows)
//! ui.layout(100.0, 100.0, &mut threers_ui::FixedWidthText(7.0));
//! assert_eq!(ui.animation_frame(n), Some(0));
//! ui.step(0.15);
//! assert_eq!(ui.animation_frame(n), Some(1));
//! ui.step(0.1);
//! assert_eq!(ui.animation_frame(n), Some(0), "round again");
//! ```

use crate::image::ImageRef;
use crate::tree::{NodeId, Ui};

/// Frames and how long each shows, and how many times it plays.
#[derive(Debug, Clone)]
pub struct AnimatedImage {
    frames: Vec<(ImageRef, f32)>,
    /// Times through (0: for ever).
    plays: u32,
    total: f32,
}

impl AnimatedImage {
    /// `frames` (each an image and its seconds), played `plays` times (0:
    /// for ever). A frame shown for no time at all is shown for a 100th of a
    /// second, as browsers do for GIFs that say 0.
    pub fn new(frames: Vec<(ImageRef, f32)>, plays: u32) -> Result<AnimatedImage, String> {
        if frames.is_empty() {
            return Err("an animated image needs a frame".into());
        }
        let frames: Vec<(ImageRef, f32)> = frames
            .into_iter()
            .map(|(i, d)| (i, if d.is_finite() && d > 0.0 { d } else { 0.01 }))
            .collect();
        let total = frames.iter().map(|f| f.1).sum();
        Ok(AnimatedImage {
            frames,
            plays,
            total,
        })
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// One time through, in seconds.
    pub fn duration(&self) -> f32 {
        self.total
    }

    /// The frame showing `t` seconds in, and whether it has stopped (played
    /// its times: on its last frame).
    pub fn frame_at(&self, t: f32) -> (usize, bool) {
        if self.plays > 0 && t >= self.total * self.plays as f32 {
            return (self.frames.len() - 1, true);
        }
        let mut t = t.max(0.0) % self.total.max(1e-6);
        for (i, (_, d)) in self.frames.iter().enumerate() {
            if t < *d {
                return (i, false);
            }
            t -= d;
        }
        (self.frames.len() - 1, false)
    }

    pub fn frame(&self, i: usize) -> Option<&ImageRef> {
        self.frames.get(i).map(|f| &f.0)
    }
}

/// An animated image playing in a node.
#[derive(Debug, Clone)]
pub(crate) struct Playing {
    pub image: AnimatedImage,
    pub elapsed: f32,
    pub playing: bool,
    pub shown: usize,
}

impl Ui {
    /// An image node under `parent` showing `image`'s frames in turn (see
    /// the [module docs](self)).
    pub fn add_animated_image(
        &mut self,
        parent: NodeId,
        style: crate::Style,
        image: AnimatedImage,
    ) -> NodeId {
        let first = image.frames[0].0.clone();
        let n = self.add_image(parent, style, first);
        if self.semantics(n).is_none() {
            self.set_semantics(n, crate::Semantics::new(crate::Role::Image));
        }
        self.env.animated.insert(
            n,
            Playing {
                image,
                elapsed: 0.0,
                playing: true,
                shown: 0,
            },
        );
        n
    }

    /// Plays or pauses the animated image in `node`.
    pub fn set_animation_playing(&mut self, node: NodeId, playing: bool) {
        if let Some(p) = self.env.animated.get_mut(&node) {
            p.playing = playing;
        }
    }

    /// Whether `node`'s animated image is playing (not paused, not held by
    /// reduced motion, not done).
    pub fn animation_playing(&self, node: NodeId) -> bool {
        self.env
            .animated
            .get(&node)
            .is_some_and(|p| p.playing && !self.env.reduce_motion && !p.image.frame_at(p.elapsed).1)
    }

    /// The frame `node`'s animated image shows.
    pub fn animation_frame(&self, node: NodeId) -> Option<usize> {
        self.env.animated.get(&node).map(|p| p.shown)
    }

    /// Back to its first frame, playing again.
    pub fn restart_animation(&mut self, node: NodeId) {
        if let Some(p) = self.env.animated.get_mut(&node) {
            p.elapsed = 0.0;
            p.playing = true;
        }
        self.step_animated(0.0);
    }

    /// Moves the animated images on by `dt`.
    pub(crate) fn step_animated(&mut self, dt: f32) {
        if self.env.animated.is_empty() {
            return;
        }
        let still = self.env.reduce_motion;
        let mut changes = vec![];
        let ids: Vec<NodeId> = self.env.animated.keys().copied().collect();
        for id in ids {
            if !self.contains(id) {
                self.env.animated.remove(&id);
                continue;
            }
            // Out of sight, it waits where it is (as a spinner does).
            let seen = self.is_on_screen(id);
            let p = self.env.animated.get_mut(&id).expect("listed");
            if p.playing && !still && seen {
                p.elapsed += dt.max(0.0);
            }
            let want = if still {
                0
            } else {
                p.image.frame_at(p.elapsed).0
            };
            if want != p.shown {
                p.shown = want;
                changes.push((id, p.image.frames[want].0.clone()));
            }
        }
        for (id, img) in changes {
            self.set_image(id, img);
        }
    }

    /// Whether a Lottie animation is playing.
    pub(crate) fn lotties_playing_any(&self) -> bool {
        #[cfg(feature = "json")]
        return self.lotties_playing();
        #[cfg(not(feature = "json"))]
        false
    }

    /// Whether an animated image will change frame.
    pub(crate) fn animated_playing(&self) -> bool {
        !self.env.reduce_motion
            && self.env.animated.iter().any(|(n, p)| {
                self.contains(*n)
                    && self.is_on_screen(*n)
                    && p.playing
                    && !p.image.frame_at(p.elapsed).1
            })
    }
}
