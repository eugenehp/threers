//! Video as a layer of a UI: a clip decoded in-process (MP4, MOV, WebM, IVF;
//! H.264, HEVC, VP9, AV1) and shown on an image node frame by frame, by the
//! time a render asks for, as a compositor's footage layer is.
//!
//! [`VideoClip::decode`] reads a file once and keeps its pictures, scaled
//! to fit the box they will fill: memory is the frame count times that box,
//! which suits the clips a motion graphic holds (seconds, not films). A
//! [`VideoLayer`] puts one on a node: [`VideoLayer::seek`] each frame, with
//! where on the timeline it starts, from where in the clip, at what speed,
//! looping or held on its last picture. Show it only while it plays with
//! [`Timeline::span`](threers_ui::timeline::Timeline::span); its sound goes
//! to a [`Mix`](crate::codec::mix::Mix).
//!
//! ```no_run
//! use threers::ui::media::{VideoClip, VideoLayer};
//! use threers::ui::{style, Ui};
//!
//! let bytes = std::fs::read("sparks.mp4").unwrap();
//! let clip = VideoClip::decode(&bytes, Some((960, 540))).unwrap();
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let mut sparks = VideoLayer::new(&mut ui, root, style! { width: 960px; height: 540px; }, clip);
//! sparks.start = 2.0;
//! for frame in 0..120 {
//!     sparks.seek(&mut ui, frame as f32 / 30.0);
//!     // ... lay out and paint the frame ...
//! }
//! ```

use threers_ui::image::{Image, ImageRef};
use threers_ui::{NodeId, Style, Ui};

/// A video's pictures, each with when it shows. See the [module docs](self).
#[derive(Clone)]
pub struct VideoClip {
    /// `(seconds, picture)`, in display order.
    frames: Vec<(f64, ImageRef)>,
    duration: f64,
}

impl std::fmt::Debug for VideoClip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoClip")
            .field("frames", &self.frames.len())
            .field("duration", &self.duration)
            .finish()
    }
}

impl VideoClip {
    /// Every picture of the video file `bytes`, scaled down (keeping its
    /// shape) to fit `fit` if it is larger.
    pub fn decode(bytes: &[u8], fit: Option<(u32, u32)>) -> Result<Self, String> {
        let mut frames: Vec<(f64, ImageRef)> = Vec::new();
        let mut index = 0usize;
        crate::codec::decode::decode_video(bytes, |time, frame| {
            let rgba = frame.to_rgba();
            let (w, h) = (frame.width, frame.height);
            let (rgba, w, h) = match fit {
                Some((fw, fh)) if w > fw || h > fh => {
                    let k = (fw as f32 / w as f32).min(fh as f32 / h as f32);
                    let (nw, nh) = (
                        ((w as f32 * k).round() as u32).max(1),
                        ((h as f32 * k).round() as u32).max(1),
                    );
                    (shrink(&rgba, w, h, nw, nh), nw, nh)
                }
                _ => (rgba, w, h),
            };
            let at = time.unwrap_or(index as f64 / 30.0);
            index += 1;
            frames.push((at, Image::new(w, h, rgba)?));
            Ok(())
        })?;
        if frames.is_empty() {
            return Err("no pictures".into());
        }
        frames.sort_by(|a, b| a.0.total_cmp(&b.0));
        let step = if frames.len() > 1 {
            (frames[frames.len() - 1].0 - frames[0].0) / (frames.len() - 1) as f64
        } else {
            1.0 / 30.0
        };
        let duration = frames[frames.len() - 1].0 + step;
        Ok(Self { frames, duration })
    }

    /// Its length in seconds.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// How many pictures it has.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// The picture showing `seconds` in (the first before its start, the
    /// last after its end), and its index.
    pub fn frame_at(&self, seconds: f64) -> (usize, &ImageRef) {
        let i = self
            .frames
            .partition_point(|f| f.0 <= seconds)
            .saturating_sub(1);
        (i, &self.frames[i].1)
    }
}

/// A box-filter downscale of RGBA `src` (`w` × `h`) to `nw` × `nh`.
fn shrink(src: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut sum = [0u32; 4];
            for sy in y0..y1.min(h) {
                for sx in x0..x1.min(w) {
                    let i = ((sy * w + sx) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += src[i + c] as u32;
                    }
                }
            }
            let n = ((y1.min(h) - y0) * (x1.min(w) - x0)).max(1);
            let o = ((y * nw + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (sum[c] / n) as u8;
            }
        }
    }
    out
}

/// A [`VideoClip`] on an image node, timed. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct VideoLayer {
    pub node: NodeId,
    pub clip: VideoClip,
    /// When on the timeline it starts playing, seconds.
    pub start: f32,
    /// Where in the clip it starts from, seconds.
    pub offset: f32,
    /// How fast it plays (2 twice as fast, 0.5 slow motion).
    pub speed: f32,
    /// Round again at its end, rather than held on its last picture.
    pub looped: bool,
    shown: Option<usize>,
}

impl VideoLayer {
    /// An image node under `parent` in `style` showing `clip`'s first
    /// picture.
    pub fn new(ui: &mut Ui, parent: NodeId, style: Style, clip: VideoClip) -> Self {
        let first = clip.frame_at(0.0).1.clone();
        let node = ui.add_image(parent, style, first);
        Self {
            node,
            clip,
            start: 0.0,
            offset: 0.0,
            speed: 1.0,
            looped: false,
            shown: Some(0),
        }
    }

    /// Where in the clip timeline time `t` falls.
    pub fn clip_time(&self, t: f32) -> f64 {
        let local = ((t - self.start).max(0.0) * self.speed + self.offset) as f64;
        if self.looped && self.clip.duration > 0.0 {
            local.rem_euclid(self.clip.duration)
        } else {
            local
        }
    }

    /// Shows the picture for timeline time `t` (setting the node's image
    /// only when it changes).
    pub fn seek(&mut self, ui: &mut Ui, t: f32) {
        let (i, image) = self.clip.frame_at(self.clip_time(t));
        if self.shown != Some(i) {
            ui.set_image(self.node, image.clone());
            self.shown = Some(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of 10 frames, each a flat grey a step lighter, as an MP4.
    fn ramp(w: u32, h: u32) -> Vec<u8> {
        let frames = (0..10u8)
            .map(|i| vec![i * 25; (w * h * 4) as usize])
            .map(|mut f| {
                f.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
                f
            });
        let mut out = std::io::Cursor::new(Vec::new());
        crate::codec::mix::write_mp4_with_audio(
            &mut out,
            w,
            h,
            10,
            crate::codec::mix::Mp4Video::H264 {
                qp: 10,
                keyframe_interval: 4,
            },
            frames,
            None,
            0,
            None,
        )
        .unwrap();
        out.into_inner()
    }

    fn grey(image: &ImageRef) -> u8 {
        image.rgba[0]
    }

    #[test]
    fn a_clip_shows_the_picture_for_its_time_scaled_to_fit() {
        let clip = VideoClip::decode(&ramp(64, 48), Some((32, 32))).unwrap();
        assert_eq!(clip.len(), 10);
        assert!((clip.duration() - 1.0).abs() < 1e-6);
        let (i, img) = clip.frame_at(0.55);
        assert_eq!(i, 5);
        assert_eq!((img.width, img.height), (32, 24), "fitted, its shape kept");
        assert!(grey(img).abs_diff(125) <= 3, "{}", grey(img));
        assert_eq!(clip.frame_at(-1.0).0, 0);
        assert_eq!(clip.frame_at(9.0).0, 9, "held on its last");
    }

    #[test]
    fn a_layer_starts_late_plays_fast_and_loops() {
        let clip = VideoClip::decode(&ramp(32, 32), None).unwrap();
        let mut ui = Ui::new();
        let root = ui.root();
        let mut layer = VideoLayer::new(&mut ui, root, threers_ui::Style::default(), clip);
        layer.start = 1.0;
        layer.speed = 2.0;
        layer.looped = true;
        assert_eq!(layer.clip_time(0.5), 0.0, "not started");
        assert!((layer.clip_time(1.25) - 0.5).abs() < 1e-6);
        assert!((layer.clip_time(1.75) - 0.5).abs() < 1e-6, "round again");
        layer.seek(&mut ui, 1.25);
        let shown = match ui.kind(layer.node) {
            threers_ui::NodeKind::Image { image } => grey(image),
            _ => panic!("an image node"),
        };
        assert!(shown.abs_diff(125) <= 3, "{shown}");
    }
}
