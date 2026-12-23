//! Video export: a frame sequence encoded, with its sound and captions, into
//! a file, entirely in-process. Every codec is threers' own (H.264, HEVC,
//! VP9, GIF, APNG, AAC) or the platform's hardware encoder where one is asked
//! for; nothing is run outside the process and nothing needs installing.
//!
//! | [`VideoCodec`] | Container | Sound ([`VideoOptions::audio`]) |
//! |---|---|---|
//! | [`H264`](VideoCodec::H264) | MP4 | AAC |
//! | [`Hevc`](VideoCodec::Hevc) | MP4 | AAC |
//! | [`HevcVideoToolbox`](VideoCodec::HevcVideoToolbox) | MP4 (hardware HEVC; the native encoder where there is none, and for sound or embedded captions) | AAC |
//! | [`Vp9`](VideoCodec::Vp9) | WebM, alpha with `transparent` | Opus |
//! | [`Gif`](VideoCodec::Gif), [`Apng`](VideoCodec::Apng) | GIF, PNG | none |
//!
//! In-process H.264 uses P-frames: a keyframe every
//! [`keyframe_interval`](VideoOptions::keyframe_interval) frames (two seconds by
//! default) and pictures predicted from the one before between them, with only
//! the keyframes marked as sync samples. For rendered animation, where most of
//! each picture repeats the last, that is an order of magnitude smaller than
//! coding every picture on its own (a 71 s 1600×1000 tour: 7.5 MB against
//! 91 MB). `keyframe_interval(1)`, a bitrate target, or embedded captions use
//! the all-intra encoder instead, which has the rate control and the text track.
//!
//! For browser / wasm downloads (GIF, APNG, WebM, MP4) use
//! [`threers::encode_animation_rgba`] with [`threers::BrowserCodec`] instead — that
//! API returns bytes rather than writing a file.
//!
//! Engine-agnostic: you supply a closure that returns the RGBA bytes for a frame
//! index (e.g. from [`HeadlessRenderer::render_to_rgba`](threers::HeadlessRenderer)).
//!
//! Trace progress with [`VideoExporter`] events (mirrors the JS API):
//!
//! ```no_run
//! use threers_video::{VideoCodec, VideoExporter, VideoExportEvent};
//! # fn render(_i: usize) -> Vec<u8> { vec![0; 4] }
//! VideoExporter::new("out.gif")
//!     .size(64, 64)
//!     .frames(8)
//!     .fps(10)
//!     .codec(VideoCodec::Gif)
//!     .on_event(|ev| match ev {
//!         VideoExportEvent::Progress(p) => eprintln!("{}", p.message),
//!         VideoExportEvent::Complete { output, .. } => eprintln!("wrote {output}"),
//!         _ => {}
//!     })
//!     .export(render)
//!     .unwrap();
//! ```
//!
//! # Subtitles and captions
//!
//! Attach a [`threers::captions::CaptionTrack`] and pick how it ships:
//!
//! ```no_run
//! use threers::CaptionTrack;
//! use threers_video::{CaptionMode, VideoCodec, VideoExporter};
//! # fn render(_i: usize) -> Vec<u8> { vec![0; 1280 * 720 * 4] }
//! let track = CaptionTrack::parse_srt(&std::fs::read_to_string("dialogue.srt").unwrap()).unwrap();
//! VideoExporter::new("out.mp4")
//!     .size(1280, 720)
//!     .frames(300)
//!     .fps(30)
//!     .codec(VideoCodec::H264)
//!     .captions(track)
//!     // Burn the text into the pixels *and* drop `out.srt` next to the video.
//!     .caption_mode(CaptionMode::BurnAndSidecar)
//!     .export(render)
//!     .unwrap();
//! ```
//!
//! | [`CaptionMode`] | Result |
//! |------|--------|
//! | [`Burn`](CaptionMode::Burn) (default) | text composited into the frames; works with every codec |
//! | [`Sidecar`](CaptionMode::Sidecar) | a separate `out.srt` / `out.vtt` |
//! | [`Embed`](CaptionMode::Embed) | a soft subtitle track in the container (MP4 `mov_text`, WebM `webvtt`) |
//! | [`BurnAndSidecar`](CaptionMode::BurnAndSidecar) | both of the first two |
//!
//! Burned-in text uses the built-in bitmap face unless you supply a TrueType
//! font with [`VideoOptions::caption_font`], and scales itself to the export
//! height unless you pin a [`threers::captions::CaptionStyle`].
//!
//! See examples `export_h264`, `export_hevc`, `export_vp9`, `export_gif`,
//! `captions_video`, … and the web demo `web/examples/export-video.html`.
//!
//! ```no_run
//! use threers::{HeadlessRenderer, Scene, PerspectiveCamera};
//! use threers_video::{VideoOptions, VideoCodec, export_video};
//! let (w, h) = (1280, 720);
//! let mut hr = HeadlessRenderer::builder().size(w, h).build().unwrap();
//! let mut scene = Scene::new();
//! let cam = PerspectiveCamera::new(50.0, w as f32 / h as f32, 0.1, 1000.0);
//! let opts = VideoOptions::new("out.mp4").fps(30).codec(VideoCodec::H264);
//! export_video(w, h, 90, &opts, |_frame| {
//!     // ...advance the scene for this frame...
//!     hr.render_to_rgba(&mut scene, &cam)
//! }).unwrap();
//! ```

/// Called with export progress as frames are written.
type ProgressCallback = Box<dyn FnMut(&VideoExportProgress) + Send>;
/// Called for each notable event during an export.
type EventCallback = Box<dyn FnMut(&VideoExportEvent) + Send>;

use std::io::Write;

use threers::captions::{CaptionFont, CaptionFormat, CaptionPainter, CaptionStyle, CaptionTrack};

/// How a caption track reaches the exported video.
///
/// Burned-in captions are pixels — they survive any player, any codec, and any
/// re-encode, but the viewer cannot switch them off. Soft captions (sidecar or
/// embedded) stay selectable and searchable, which is what accessibility
/// guidelines ask for, but need a player that reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CaptionMode {
    /// Composite the text into the frames ("open captions"). Works with every
    /// codec, including GIF and APNG.
    #[default]
    Burn,
    /// Write a separate `.srt` / `.vtt` file next to the video.
    Sidecar,
    /// Mux a soft subtitle track into the container — MP4 gets `mov_text`
    /// (`tx3g`), WebM gets `webvtt`. Not available for GIF or APNG, which have
    /// no subtitle track.
    Embed,
    /// Burn the text in *and* write a sidecar, so the captions are both always
    /// visible and machine-readable.
    BurnAndSidecar,
}

impl CaptionMode {
    /// Whether this mode paints the text into the frames.
    pub fn burns(self) -> bool {
        matches!(self, CaptionMode::Burn | CaptionMode::BurnAndSidecar)
    }

    /// Whether this mode writes a separate subtitle file.
    pub fn writes_sidecar(self) -> bool {
        matches!(self, CaptionMode::Sidecar | CaptionMode::BurnAndSidecar)
    }

    /// Whether this mode muxes a subtitle track into the container.
    pub fn embeds(self) -> bool {
        matches!(self, CaptionMode::Embed)
    }
}

/// A caption track plus how to render and deliver it.
///
/// Build one with [`VideoOptions::captions`] and refine it with the
/// `caption_*` builders.
#[derive(Clone, Debug)]
pub struct CaptionExport {
    /// The cues to show.
    pub track: CaptionTrack,
    /// How the cues reach the output.
    pub mode: CaptionMode,
    /// Look of burned-in text. `None` uses [`CaptionStyle::default`] rescaled
    /// to the export height, which keeps captions proportionate at any
    /// resolution.
    pub style: Option<CaptionStyle>,
    /// TrueType font bytes for burned-in text. `None` uses the built-in
    /// bitmap face (see [`CaptionFont::builtin`]).
    pub font: Option<Vec<u8>>,
    /// Sidecar file format.
    pub format: CaptionFormat,
    /// Sidecar path. `None` derives it from the video path — `out.mp4` becomes
    /// `out.srt`.
    pub sidecar_path: Option<String>,
}

impl CaptionExport {
    /// Burn `track` into the frames using the default style.
    pub fn new(track: CaptionTrack) -> Self {
        Self {
            track,
            mode: CaptionMode::default(),
            style: None,
            font: None,
            format: CaptionFormat::Srt,
            sidecar_path: None,
        }
    }

    /// Where the sidecar goes for a given video `output` path.
    pub fn sidecar_for(&self, output: &str) -> String {
        self.sidecar_path
            .clone()
            .unwrap_or_else(|| replace_extension(output, self.format.extension()))
    }
}

/// `"a/b.mp4"` + `"srt"` → `"a/b.srt"`. Paths with no extension gain one.
fn replace_extension(path: &str, extension: &str) -> String {
    // Only treat a dot in the last path segment as an extension separator.
    let start = path.rfind(['/', '\\']).map(|i| i + 1).unwrap_or(0);
    match path[start..].rfind('.') {
        Some(dot) if dot > 0 => format!("{}.{extension}", &path[..start + dot]),
        _ => format!("{path}.{extension}"),
    }
}

/// Output video codec / container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    /// H.264 → `.mp4`, with P-frames. Plays everywhere.
    H264,
    /// HEVC → `.mp4` (`hvc1`), every picture on its own.
    Hevc,
    /// HEVC from the platform's hardware encoder (VideoToolbox, NVENC or
    /// VAAPI, with the `videotoolbox`, `nvidia` or `vaapi` feature) → `.mp4`;
    /// the native encoder where there is none. Fast.
    HevcVideoToolbox,
    /// VP9 → `.webm`, every picture on its own (width and height multiples
    /// of 8). Set `transparent` for an alpha channel.
    Vp9,
    /// Animated GIF.
    Gif,
    /// Animated PNG.
    Apng,
}

impl VideoCodec {
    /// Short label for progress messages (`"gif"`, `"h264"`, …).
    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::H264 => "h264",
            VideoCodec::Hevc => "hevc",
            VideoCodec::HevcVideoToolbox => "hevc-vt",
            VideoCodec::Vp9 => "webm",
            VideoCodec::Gif => "gif",
            VideoCodec::Apng => "apng",
        }
    }

    /// The kind of subtitle track this container takes, by ffmpeg's name
    /// for it (MP4's 3GPP timed text is `mov_text`), or `None` when it has no
    /// subtitle track at all (GIF, APNG).
    ///
    /// ```
    /// use threers_video::VideoCodec;
    /// assert_eq!(VideoCodec::H264.subtitle_encoder(), Some("mov_text"));
    /// assert_eq!(VideoCodec::Vp9.subtitle_encoder(), Some("webvtt"));
    /// assert_eq!(VideoCodec::Gif.subtitle_encoder(), None);
    /// ```
    pub fn subtitle_encoder(self) -> Option<&'static str> {
        match self {
            // MP4 carries 3GPP timed text; ffmpeg calls that `mov_text`.
            VideoCodec::H264 | VideoCodec::Hevc | VideoCodec::HevcVideoToolbox => Some("mov_text"),
            VideoCodec::Vp9 => Some("webvtt"),
            VideoCodec::Gif | VideoCodec::Apng => None,
        }
    }
}

/// Encoding quality — a target bitrate or a constant-rate-factor.
#[derive(Clone, Debug)]
pub enum VideoQuality {
    /// Codec default.
    Default,
    /// Target bitrate string, e.g. `"12M"`.
    Bitrate(String),
    /// Constant rate factor (lower = higher quality; ~18–28 typical). Ignored by
    /// hardware/GIF codecs, which fall back to bitrate/default.
    Crf(u32),
}

/// Options for [`export_video`].
#[derive(Clone, Debug)]
pub struct VideoOptions {
    /// Output file path (extension should match the codec/container).
    pub output: String,
    /// Frames per second.
    pub fps: u32,
    /// Codec / container.
    pub codec: VideoCodec,
    /// Quality target.
    pub quality: VideoQuality,
    /// Preserve the alpha channel where the codec supports it (VP9 → yuva420p,
    /// GIF → transparent index, APNG → RGBA).
    pub transparent: bool,
    /// Ignored: kept so code written for the ffmpeg-backed exporter still
    /// builds. Every codec is threers' own now.
    pub extra_args: Vec<String>,
    /// GIF palette size when using the native encoder (`2..=256`, default 256).
    pub gif_colors: u16,
    /// Subtitles / captions to deliver with the video. See
    /// [`VideoOptions::captions`].
    pub captions: Option<CaptionExport>,
    /// Distance between keyframes, in frames. `None` leaves the codec default
    /// (x264/x265 use 250; VideoToolbox is much shorter; threers' native H.264
    /// uses two seconds, and `1` makes it code every picture on its own). See
    /// [`VideoOptions::keyframe_interval`] — this is the single biggest lever on
    /// file size for rendered animation.
    pub keyframe_interval: Option<u32>,
    /// Ignored, as [`extra_args`](Self::extra_args) is.
    pub preset: Option<String>,
    /// Sound to play under the pictures (see [`VideoOptions::audio`]).
    pub audio: Option<threers_codec::pcm::Pcm>,
    /// Bits a second for the sound (160 000 unless set).
    pub audio_bitrate: u32,
}

impl VideoOptions {
    /// New options for `output` with sensible defaults (30 fps, H.264).
    pub fn new(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            fps: 30,
            codec: VideoCodec::H264,
            quality: VideoQuality::Default,
            transparent: false,
            extra_args: Vec::new(),
            gif_colors: 256,
            captions: None,
            keyframe_interval: None,
            preset: None,
            audio: None,
            audio_bitrate: 160_000,
        }
    }

    /// Sound under the pictures, from their first frame, encoded as AAC (MP4
    /// codecs) or Opus (WebM) and cut to their length. Decode a file with
    /// [`threers_codec::audio_file::read`], or mix clips on a timeline with
    /// [`threers_codec::mix::Mix`]. GIF and APNG have no sound, and refuse
    /// it.
    ///
    /// ```
    /// use threers_codec::pcm::Pcm;
    /// use threers_video::VideoOptions;
    /// let beep = Pcm { sample_rate: 48_000, channels: vec![vec![0.0; 48_000]] };
    /// let opts = VideoOptions::new("out.mp4").audio(beep);
    /// assert!(opts.audio.is_some());
    /// ```
    pub fn audio(mut self, pcm: threers_codec::pcm::Pcm) -> Self {
        self.audio = Some(pcm);
        self
    }

    /// Bits a second for the sound.
    pub fn audio_bitrate(mut self, bits: u32) -> Self {
        self.audio_bitrate = bits.max(16_000);
        self
    }
    /// Frames per second (minimum 1).
    pub fn fps(mut self, fps: u32) -> Self {
        self.fps = fps.max(1);
        self
    }
    /// Output codec / container.
    pub fn codec(mut self, codec: VideoCodec) -> Self {
        self.codec = codec;
        self
    }
    /// Target bitrate (e.g. `"12M"`, `"800k"`).
    pub fn bitrate(mut self, bitrate: impl Into<String>) -> Self {
        self.quality = VideoQuality::Bitrate(bitrate.into());
        self
    }
    /// Constant rate factor (lower = higher quality).
    pub fn crf(mut self, crf: u32) -> Self {
        self.quality = VideoQuality::Crf(crf);
        self
    }
    /// Request an alpha channel where the codec supports it.
    pub fn transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }
    /// Ignored (see [`VideoOptions::extra_args`]).
    pub fn extra_args(mut self, args: Vec<String>) -> Self {
        self.extra_args = args;
        self
    }
    /// Native GIF palette size (`2..=256`).
    pub fn gif_colors(mut self, n: u16) -> Self {
        self.gif_colors = n.clamp(2, 256);
        self
    }

    /// Distance between keyframes, in frames (minimum 1; `1` is all-intra).
    ///
    /// Rendered animation is highly redundant frame to frame, so the encoder
    /// only pays for a keyframe when it cannot predict — forcing them often is
    /// what makes a high-fps export balloon. A keyframe every few seconds
    /// (`fps * 5` or more) is plenty unless the file is being seeked hard or
    /// segmented for streaming.
    ///
    /// ```
    /// use threers_video::VideoOptions;
    /// let opts = VideoOptions::new("out.mp4").fps(60).keyframe_interval(300);
    /// assert_eq!(opts.keyframe_interval, Some(300));
    /// ```
    pub fn keyframe_interval(mut self, frames: u32) -> Self {
        self.keyframe_interval = Some(frames.max(1));
        self
    }

    /// Ignored (see [`VideoOptions::preset`]).
    pub fn preset(mut self, preset: impl Into<String>) -> Self {
        self.preset = Some(preset.into());
        self
    }

    /// Attach a subtitle / caption track, burned into the frames by default.
    ///
    /// ```
    /// use threers::CaptionTrack;
    /// use threers_video::VideoOptions;
    /// let track = CaptionTrack::parse_srt(
    ///     "1\n00:00:00,000 --> 00:00:02,000\nHello\n",
    /// ).unwrap();
    /// let opts = VideoOptions::new("out.mp4").captions(track);
    /// assert!(opts.captions.is_some());
    /// ```
    ///
    /// Follow with [`caption_mode`](Self::caption_mode) to ship the cues as a
    /// sidecar or an embedded soft-subtitle track instead.
    pub fn captions(mut self, track: CaptionTrack) -> Self {
        self.captions = Some(CaptionExport::new(track));
        self
    }

    /// How the captions reach the output. No-op without a caption track.
    pub fn caption_mode(mut self, mode: CaptionMode) -> Self {
        if let Some(c) = self.captions.as_mut() {
            c.mode = mode;
        }
        self
    }

    /// Look of burned-in captions. Set explicitly, the style is used verbatim —
    /// use [`CaptionStyle::for_height`] if you want it to track the export size.
    pub fn caption_style(mut self, style: CaptionStyle) -> Self {
        if let Some(c) = self.captions.as_mut() {
            c.style = Some(style);
        }
        self
    }

    /// TrueType font for burned-in captions. Without this the built-in bitmap
    /// face is used.
    pub fn caption_font(mut self, ttf: impl Into<Vec<u8>>) -> Self {
        if let Some(c) = self.captions.as_mut() {
            c.font = Some(ttf.into());
        }
        self
    }

    /// Sidecar / embedded subtitle format (default [`CaptionFormat::Srt`]).
    pub fn caption_format(mut self, format: CaptionFormat) -> Self {
        if let Some(c) = self.captions.as_mut() {
            c.format = format;
        }
        self
    }

    /// Explicit sidecar path, instead of deriving it from the video path.
    pub fn caption_sidecar_path(mut self, path: impl Into<String>) -> Self {
        if let Some(c) = self.captions.as_mut() {
            c.sidecar_path = Some(path.into());
        }
        self
    }
}

/// Progress phase — mirrors the JS `VideoExportPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoExportPhase {
    Capture,
    Encode,
    Done,
}

impl VideoExportPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Encode => "encode",
            Self::Done => "done",
        }
    }
}

/// Progress tick — mirrors the JS `VideoExportProgress`.
#[derive(Clone, Debug)]
pub struct VideoExportProgress {
    pub phase: VideoExportPhase,
    /// 1-based capture index, or encode cursor.
    pub frame: u32,
    pub frames: u32,
    /// Overall 0..=1 estimate.
    pub ratio: f32,
    pub codec: VideoCodec,
    /// Ready-to-display status line from [`format_video_progress`].
    pub message: String,
}

/// Lifecycle / progress events — mirrors the JS `VideoExportEvent` names.
#[derive(Clone, Debug)]
pub enum VideoExportEvent {
    Start {
        phase: VideoExportPhase,
        frames: u32,
        codec: VideoCodec,
    },
    Progress(VideoExportProgress),
    Capture(VideoExportProgress),
    Encode(VideoExportProgress),
    Complete {
        output: String,
        frames: u32,
        codec: VideoCodec,
    },
    Error {
        message: String,
    },
}

/// Ready-to-display progress line (e.g. `"Rendering 12/30 (40%)"`).
pub fn format_video_progress(info: &VideoExportProgress) -> String {
    let pct = (info.ratio.clamp(0.0, 1.0) * 100.0).round() as i32;
    match info.phase {
        VideoExportPhase::Capture => {
            format!("Rendering {}/{} ({pct}%)", info.frame, info.frames)
        }
        VideoExportPhase::Encode => {
            format!(
                "Encoding {}… ({pct}%)",
                info.codec.label().to_ascii_uppercase()
            )
        }
        VideoExportPhase::Done => format!("Done ({} frames)", info.frames),
    }
}

fn make_progress(
    phase: VideoExportPhase,
    frame: u32,
    frames: u32,
    ratio: f32,
    codec: VideoCodec,
) -> VideoExportProgress {
    let mut info = VideoExportProgress {
        phase,
        frame,
        frames,
        ratio: ratio.clamp(0.0, 1.0),
        codec,
        message: String::new(),
    };
    info.message = format_video_progress(&info);
    info
}

/// Collects progress / lifecycle listeners for [`VideoExporter`].
#[derive(Default)]
struct VideoExportTracer {
    on_progress: Option<ProgressCallback>,
    on_event: Option<EventCallback>,
}

impl VideoExportTracer {
    fn emit_event(&mut self, event: VideoExportEvent) {
        if let VideoExportEvent::Progress(ref p)
        | VideoExportEvent::Capture(ref p)
        | VideoExportEvent::Encode(ref p) = event
            && let Some(cb) = self.on_progress.as_mut()
        {
            cb(p);
        }
        if let Some(cb) = self.on_event.as_mut() {
            cb(&event);
        }
    }

    fn emit_progress(&mut self, info: VideoExportProgress) {
        match info.phase {
            VideoExportPhase::Capture => {
                self.emit_event(VideoExportEvent::Progress(info.clone()));
                self.emit_event(VideoExportEvent::Capture(info));
            }
            VideoExportPhase::Encode => {
                self.emit_event(VideoExportEvent::Progress(info.clone()));
                self.emit_event(VideoExportEvent::Encode(info));
            }
            VideoExportPhase::Done => {
                self.emit_event(VideoExportEvent::Progress(info));
            }
        }
    }
}

/// Fluent video exporter with JS-style progress events.
///
/// ```no_run
/// use threers_video::{VideoCodec, VideoExporter, VideoExportEvent};
/// # fn render(_: usize) -> Vec<u8> { vec![0; 8 * 8 * 4] }
/// VideoExporter::new("out.gif")
///     .size(8, 8)
///     .frames(4)
///     .fps(10)
///     .codec(VideoCodec::Gif)
///     .on_progress(|p| println!("{}", p.message))
///     .export(render)
///     .unwrap();
/// ```
pub struct VideoExporter {
    options: VideoOptions,
    width: u32,
    height: u32,
    frames: usize,
    tracer: VideoExportTracer,
}

impl VideoExporter {
    /// Start a fluent export targeting `output`.
    pub fn new(output: impl Into<String>) -> Self {
        Self {
            options: VideoOptions::new(output),
            width: 0,
            height: 0,
            frames: 0,
            tracer: VideoExportTracer::default(),
        }
    }

    /// Frame size in pixels.
    pub fn size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Number of frames to capture / encode.
    pub fn frames(mut self, frames: usize) -> Self {
        self.frames = frames;
        self
    }

    pub fn fps(mut self, fps: u32) -> Self {
        self.options = self.options.fps(fps);
        self
    }

    pub fn codec(mut self, codec: VideoCodec) -> Self {
        self.options = self.options.codec(codec);
        self
    }

    pub fn bitrate(mut self, bitrate: impl Into<String>) -> Self {
        self.options = self.options.bitrate(bitrate);
        self
    }

    pub fn crf(mut self, crf: u32) -> Self {
        self.options = self.options.crf(crf);
        self
    }

    pub fn transparent(mut self, transparent: bool) -> Self {
        self.options = self.options.transparent(transparent);
        self
    }

    pub fn gif_colors(mut self, n: u16) -> Self {
        self.options = self.options.gif_colors(n);
        self
    }

    pub fn extra_args(mut self, args: Vec<String>) -> Self {
        self.options = self.options.extra_args(args);
        self
    }

    /// Attach a subtitle / caption track. See [`VideoOptions::captions`].
    pub fn captions(mut self, track: CaptionTrack) -> Self {
        self.options = self.options.captions(track);
        self
    }

    /// How the captions reach the output.
    pub fn caption_mode(mut self, mode: CaptionMode) -> Self {
        self.options = self.options.caption_mode(mode);
        self
    }

    /// Look of burned-in captions.
    pub fn caption_style(mut self, style: CaptionStyle) -> Self {
        self.options = self.options.caption_style(style);
        self
    }

    /// TrueType font for burned-in captions.
    pub fn caption_font(mut self, ttf: impl Into<Vec<u8>>) -> Self {
        self.options = self.options.caption_font(ttf);
        self
    }

    /// Sidecar / embedded subtitle format.
    pub fn caption_format(mut self, format: CaptionFormat) -> Self {
        self.options = self.options.caption_format(format);
        self
    }

    /// Explicit sidecar path.
    pub fn caption_sidecar_path(mut self, path: impl Into<String>) -> Self {
        self.options = self.options.caption_sidecar_path(path);
        self
    }

    /// Replace options wholesale (keeps size / frame count / listeners).
    pub fn options(mut self, options: VideoOptions) -> Self {
        self.options = options;
        self
    }

    /// Progress callback (JS `onProgress` / `progress` event).
    pub fn on_progress(mut self, cb: impl FnMut(&VideoExportProgress) + Send + 'static) -> Self {
        self.tracer.on_progress = Some(Box::new(cb));
        self
    }

    /// Lifecycle + progress callback (JS `addEventListener` / `.on(...)`).
    pub fn on_event(mut self, cb: impl FnMut(&VideoExportEvent) + Send + 'static) -> Self {
        self.tracer.on_event = Some(Box::new(cb));
        self
    }

    /// Capture frames via `frame(index)` and encode to the configured output.
    pub fn export<F>(mut self, frame: F) -> Result<(), VideoError>
    where
        F: FnMut(usize) -> Vec<u8>,
    {
        if self.width == 0 || self.height == 0 {
            return Err(VideoError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "VideoExporter: size(width, height) required",
            )));
        }
        export_video_traced(
            self.width,
            self.height,
            self.frames,
            &self.options,
            frame,
            &mut self.tracer,
        )
    }
}

/// Errors from [`export_video`].
#[derive(Debug)]
pub enum VideoError {
    /// No longer produced: the exporter ran ffmpeg once, and this was its
    /// launch failing.
    Spawn(std::io::Error),
    /// No longer produced (writing frames to ffmpeg).
    Write(std::io::Error),
    /// Failed to write the output file (native animation path).
    Io(std::io::Error),
    /// A frame closure returned the wrong number of bytes (`expected`, `got`).
    FrameSize {
        frame: usize,
        expected: usize,
        got: usize,
    },
    /// No longer produced (ffmpeg's exit status).
    Ffmpeg(Option<i32>),
    /// `frames` was zero.
    NoFrames,
    /// The caption track could not be applied — an unreadable font, or an
    /// [`CaptionMode::Embed`] request for a container with no subtitle track.
    Captions(String),
    /// The sound could not be written: a codec without sound, or sound the
    /// AAC encoder refused (its rate or channels).
    Audio(String),
}

impl std::fmt::Display for VideoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VideoError::Spawn(e) => {
                write!(f, "failed to launch ffmpeg (installed and on PATH?): {e}")
            }
            VideoError::Write(e) => write!(f, "failed to write a frame to ffmpeg: {e}"),
            VideoError::Io(e) => write!(f, "failed to write output: {e}"),
            VideoError::FrameSize {
                frame,
                expected,
                got,
            } => write!(
                f,
                "frame {frame} returned {got} bytes, expected {expected} (width*height*4)"
            ),
            VideoError::Ffmpeg(code) => write!(f, "ffmpeg exited with status {code:?}"),
            VideoError::NoFrames => write!(f, "frame count was zero"),
            VideoError::Captions(m) => write!(f, "captions could not be applied: {m}"),
            VideoError::Audio(m) => write!(f, "the sound could not be written: {m}"),
        }
    }
}
impl std::error::Error for VideoError {}

/// Encode `frames` frames of `width × height` RGBA into `options.output`.
///
/// `frame` is called with each index `0..frames` and must return exactly
/// `width * height * 4` bytes (tightly-packed RGBA8, top-left origin).
///
/// Prefer [`VideoExporter`] when you want progress events.
pub fn export_video<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    frame: F,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    let mut tracer = VideoExportTracer::default();
    export_video_traced(width, height, frames, options, frame, &mut tracer)
}

/// Like [`export_video`], but reports progress through `on_progress`.
pub fn export_video_with_progress<F, P>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    frame: F,
    on_progress: P,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
    P: FnMut(&VideoExportProgress) + Send + 'static,
{
    VideoExporter::new(options.output.clone())
        .size(width, height)
        .frames(frames)
        .options(options.clone())
        .on_progress(on_progress)
        .export(frame)
}

fn export_video_traced<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    frame: F,
    tracer: &mut VideoExportTracer,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    if frames == 0 {
        let err = VideoError::NoFrames;
        tracer.emit_event(VideoExportEvent::Error {
            message: err.to_string(),
        });
        return Err(err);
    }
    let frames_u = frames as u32;
    let codec = options.codec;

    // Set up captions before anything is captured, so a bad font or an
    // impossible embed request fails immediately instead of after encoding.
    let mut burner = match CaptionBurner::prepare(options, width, height) {
        Ok(b) => b,
        Err(e) => {
            tracer.emit_event(VideoExportEvent::Error {
                message: e.to_string(),
            });
            return Err(e);
        }
    };
    // Every path below sees frames that already have the captions painted in.
    let mut source = frame;
    let mut frame = |i: usize| {
        let mut buf = source(i);
        if let Some(b) = burner.as_mut() {
            b.apply(&mut buf, i);
        }
        buf
    };

    let result = (|| {
        let sound = options.audio.as_ref().is_some_and(|a| a.frames() > 0);
        let embeds = options
            .captions
            .as_ref()
            .is_some_and(|c| c.mode.embeds() && !c.track.is_empty());
        match options.codec {
            VideoCodec::Gif | VideoCodec::Apng => {
                if sound {
                    return Err(VideoError::Audio(format!(
                        "{} has no sound — export MP4 (H264 or Hevc) for it",
                        options.codec.label().to_ascii_uppercase()
                    )));
                }
                export_native_animation(width, height, frames, options, &mut frame, tracer)?;
            }
            VideoCodec::H264 if sound => {
                let video = Mp4Video::H264 {
                    qp: quantizer(options),
                    keyframe_interval: options.keyframe_interval.unwrap_or(options.fps.max(1) * 2),
                };
                export_mp4(width, height, frames, options, video, &mut frame, tracer)?;
            }
            VideoCodec::H264 => {
                export_native_h264(width, height, frames, options, &mut frame, tracer)?;
            }
            VideoCodec::Hevc | VideoCodec::HevcVideoToolbox if sound || embeds => {
                let video = Mp4Video::Hevc {
                    qp: quantizer(options),
                };
                export_mp4(width, height, frames, options, video, &mut frame, tracer)?;
            }
            VideoCodec::Hevc | VideoCodec::HevcVideoToolbox => {
                export_hevc(width, height, frames, options, &mut frame, tracer)?;
            }
            VideoCodec::Vp9 => {
                export_webm(width, height, frames, options, &mut frame, tracer)?;
            }
        }
        write_sidecar(options)?;
        tracer.emit_event(VideoExportEvent::Complete {
            output: options.output.clone(),
            frames: frames_u,
            codec,
        });
        Ok(())
    })();

    if let Err(e) = &result {
        tracer.emit_event(VideoExportEvent::Error {
            message: e.to_string(),
        });
    }
    result
}

/// The quantizer an MP4 written with [`write_mp4_with_audio`] is coded at:
/// the CRF as given (H.264 and HEVC quantizers sit on its scale), else 26.
/// A bitrate target has no rate control on that path, so it takes 26 too.
fn quantizer(options: &VideoOptions) -> i32 {
    match &options.quality {
        VideoQuality::Crf(crf) => (*crf as i32).clamp(0, 51),
        VideoQuality::Default | VideoQuality::Bitrate(_) => 26,
    }
}

use threers_codec::mix::{write_mp4_with_audio, Mp4Video};

/// An MP4 of H.264 or HEVC pictures with the options' sound (AAC) and
/// embedded captions, encoded as the frames come.
#[allow(clippy::too_many_arguments)]
fn export_mp4<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    video: Mp4Video,
    frame: &mut F,
    tracer: &mut VideoExportTracer,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "MP4 export requires even width and height (4:2:0)",
        )));
    }
    if options.transparent {
        return Err(VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "MP4 export has no alpha channel — use VideoCodec::Vp9 for transparency",
        )));
    }
    let expected = (width as usize) * (height as usize) * 4;
    let frames_u = frames as u32;
    let codec = options.codec;
    let captions = options
        .captions
        .as_ref()
        .filter(|c| c.mode.embeds() && !c.track.is_empty())
        .map(|c| &c.track);
    for phase in [VideoExportPhase::Capture, VideoExportPhase::Encode] {
        tracer.emit_event(VideoExportEvent::Start {
            phase,
            frames: frames_u,
            codec,
        });
    }
    let file = std::fs::File::create(&options.output).map_err(VideoError::Io)?;
    let mut size_error = None;
    let source = (0..frames).map_while(|i| {
        let buf = frame(i);
        if buf.len() != expected {
            size_error = Some(VideoError::FrameSize {
                frame: i,
                expected,
                got: buf.len(),
            });
            return None;
        }
        let done = (i + 1) as u32;
        tracer.emit_progress(make_progress(
            VideoExportPhase::Capture,
            done,
            frames_u,
            done as f32 / (frames_u as f32 + 1.0),
            codec,
        ));
        Some(buf)
    });
    let wrote = write_mp4_with_audio(
        std::io::BufWriter::new(file),
        width,
        height,
        options.fps,
        video,
        source,
        options.audio.as_ref(),
        options.audio_bitrate,
        captions,
    );
    if let Some(e) = size_error {
        let _ = std::fs::remove_file(&options.output);
        return Err(e);
    }
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(&options.output);
        return Err(
            if e.kind() == std::io::ErrorKind::InvalidInput && options.audio.is_some() {
                VideoError::Audio(e.to_string())
            } else {
                VideoError::Io(e)
            },
        );
    }
    tracer.emit_progress(make_progress(
        VideoExportPhase::Done,
        frames_u,
        frames_u,
        1.0,
        codec,
    ));
    Ok(())
}

/// HEVC in MP4 from [`threers_codec::hw::Mp4Encoder`]: the hardware encoder
/// for [`VideoCodec::HevcVideoToolbox`] (the native one where there is
/// none), the native one, frame-parallel, for [`VideoCodec::Hevc`].
fn export_hevc<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    frame: &mut F,
    tracer: &mut VideoExportTracer,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    use threers_codec::hw::{EncodeBackend, EncodeOptions, Mp4Encoder};

    if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "HEVC export requires even width and height (4:2:0)",
        )));
    }
    if options.transparent {
        return Err(VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "MP4 export has no alpha channel — use VideoCodec::Vp9 for transparency",
        )));
    }
    let expected = (width as usize) * (height as usize) * 4;
    let frames_u = frames as u32;
    let codec = options.codec;
    // Quality on the encoders' 0..1 scale, which the native one maps onto
    // quantizers 40 to 18: a CRF lands on its own quantizer.
    let qp = quantizer(options) as f32;
    let encode = EncodeOptions {
        fps: options.fps.max(1),
        quality: ((40.0 - qp) / 22.0).clamp(0.0, 1.0),
        bitrate: match &options.quality {
            VideoQuality::Bitrate(b) => parse_bitrate(b).map(|v| v.min(u32::MAX as u64) as u32),
            _ => None,
        },
        realtime: false,
    };
    let encoder = match codec {
        VideoCodec::HevcVideoToolbox => Mp4Encoder::new(width, height, encode),
        _ => Mp4Encoder::with_backend(width, height, encode, EncodeBackend::Native),
    };
    let mut encoder = encoder.map_err(|e| VideoError::Io(std::io::Error::other(e)))?;
    for phase in [VideoExportPhase::Capture, VideoExportPhase::Encode] {
        tracer.emit_event(VideoExportEvent::Start {
            phase,
            frames: frames_u,
            codec,
        });
    }
    for i in 0..frames {
        let buf = frame(i);
        if buf.len() != expected {
            return Err(VideoError::FrameSize {
                frame: i,
                expected,
                got: buf.len(),
            });
        }
        encoder
            .push_rgba(&buf)
            .map_err(|e| VideoError::Io(std::io::Error::other(e)))?;
        let done = (i + 1) as u32;
        tracer.emit_progress(make_progress(
            VideoExportPhase::Capture,
            done,
            frames_u,
            done as f32 / (frames_u as f32 + 1.0),
            codec,
        ));
    }
    let bytes = encoder
        .finish()
        .map_err(|e| VideoError::Io(std::io::Error::other(e)))?;
    std::fs::write(&options.output, bytes).map_err(VideoError::Io)?;
    tracer.emit_progress(make_progress(
        VideoExportPhase::Done,
        frames_u,
        frames_u,
        1.0,
        codec,
    ));
    Ok(())
}

/// VP9 in WebM, every picture on its own, with an alpha channel when the
/// options ask for one and WebVTT captions when they embed them. Pictures
/// are kept only as their coded bytes.
fn export_webm<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    frame: &mut F,
    tracer: &mut VideoExportTracer,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    use threers_codec::hevc::Yuv420Frame;
    use threers_codec::webm::{
        mux_webm, mux_webm_av, mux_webm_with_captions, WebmCodec, WebmFrame, WebmParams,
    };

    if !width.is_multiple_of(8) || !height.is_multiple_of(8) {
        return Err(VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "VP9 export requires width and height that are multiples of 8",
        )));
    }
    let expected = (width as usize) * (height as usize) * 4;
    let frames_u = frames as u32;
    let codec = options.codec;
    let fps = options.fps.max(1) as u64;
    for phase in [VideoExportPhase::Capture, VideoExportPhase::Encode] {
        tracer.emit_event(VideoExportEvent::Start {
            phase,
            frames: frames_u,
            codec,
        });
    }
    let mut coded: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::with_capacity(frames);
    for i in 0..frames {
        let buf = frame(i);
        if buf.len() != expected {
            return Err(VideoError::FrameSize {
                frame: i,
                expected,
                got: buf.len(),
            });
        }
        let mut picture = Yuv420Frame::from_rgba(width, height, &buf);
        if !options.transparent {
            picture.alpha = None;
        }
        let color = threers_codec::vp9::encode_intra_frame(&picture).0;
        // The alpha plane, coded as a picture of its own (WebM's way).
        let alpha = picture.alpha.as_ref().map(|a| {
            let mut plane = Yuv420Frame::new(width, height);
            plane.y.copy_from_slice(a);
            plane.u.fill(128);
            plane.v.fill(128);
            threers_codec::vp9::encode_intra_frame(&plane).0
        });
        coded.push((color, alpha));
        let done = (i + 1) as u32;
        tracer.emit_progress(make_progress(
            VideoExportPhase::Capture,
            done,
            frames_u,
            done as f32 / (frames_u as f32 + 1.0),
            codec,
        ));
    }
    // Timecodes in milliseconds, from each frame's own time (a fixed step
    // of 1000 / fps would drift: 33 ms frames run 1% fast at 30 fps).
    let webm_frames: Vec<WebmFrame> = coded
        .iter()
        .enumerate()
        .map(|(i, (data, alpha))| WebmFrame {
            data,
            alpha: alpha.as_deref(),
            timecode: i as u64 * 1000 / fps,
            keyframe: true,
        })
        .collect();
    let params = WebmParams {
        width,
        height,
        codec: WebmCodec::Vp9,
        timecode_scale_ns: 1_000_000,
        frames: &webm_frames,
    };
    let captions = options
        .captions
        .as_ref()
        .filter(|c| c.mode.embeds() && !c.track.is_empty())
        .map(|c| &c.track);
    // The sound as Opus, cut to the pictures' length.
    let sound = match options.audio.as_ref().filter(|a| a.frames() > 0) {
        Some(pcm) => {
            let keep = (frames as u64 * pcm.sample_rate as u64 / fps) as usize;
            let cut = threers_codec::pcm::Pcm {
                sample_rate: pcm.sample_rate,
                channels: pcm
                    .channels
                    .iter()
                    .map(|c| c[..keep.min(c.len())].to_vec())
                    .collect(),
            };
            Some(
                threers_codec::opus::encoder::encode(&cut, options.audio_bitrate)
                    .map_err(VideoError::Audio)?,
            )
        }
        None => None,
    };
    let bytes = match &sound {
        Some(enc) => {
            let audio = threers_codec::webm::WebmAudio {
                head: &enc.head,
                channels: enc.channels,
                pre_skip: enc.pre_skip,
                packets: &enc.packets,
                padding: enc.padding,
            };
            mux_webm_av(&params, Some(&audio), captions)
        }
        None => match captions {
            Some(track) => mux_webm_with_captions(&params, track),
            None => mux_webm(&params),
        },
    };
    std::fs::write(&options.output, bytes).map_err(VideoError::Io)?;
    tracer.emit_progress(make_progress(
        VideoExportPhase::Done,
        frames_u,
        frames_u,
        1.0,
        codec,
    ));
    Ok(())
}

/// Read a bitrate like `"5M"`, `"800k"` or `"2500000"` into bits per second.
///
/// The same spellings ffmpeg takes, because that is what a caller who has used
/// `-b:v` will reach for. `M` and `k` are decimal here, as they are there.
fn parse_bitrate(s: &str) -> Option<u64> {
    let t = s.trim();
    let (digits, scale) = match t.chars().last()? {
        'k' | 'K' => (&t[..t.len() - 1], 1_000f64),
        'm' | 'M' => (&t[..t.len() - 1], 1_000_000f64),
        'g' | 'G' => (&t[..t.len() - 1], 1_000_000_000f64),
        _ => (t, 1.0),
    };
    let v: f64 = digits.trim().parse().ok()?;
    (v > 0.0).then_some((v * scale) as u64)
}

// The only caller is behind this same flag; without it the `threers_codec`
// imports below refer to a module that was configured out, and `--features
// video` alone stops compiling.
fn export_native_h264<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    frame: &mut F,
    tracer: &mut VideoExportTracer,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    use threers_codec::h264::write_compressed_mp4_quality;
    use threers_codec::hevc::Yuv420Frame;
    use threers_codec::rate::Quality;

    if !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "native H.264 export requires even width and height (4:2:0)",
        )));
    }
    if options.transparent {
        return Err(VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "native H.264 export does not support transparency yet",
        )));
    }

    // Quantization for the in-process encoder. H.264's QP and x264's CRF sit on
    // comparable scales, so a caller's CRF carries over directly; a bitrate
    // target has no meaning without rate control, so it falls back to the
    // default and says so.
    let quality = match &options.quality {
        VideoQuality::Crf(crf) => Quality::Qp((*crf as i32).clamp(0, 51)),
        VideoQuality::Default => Quality::Qp(26),
        VideoQuality::Bitrate(b) => match parse_bitrate(b) {
            Some(bps) => Quality::Bitrate(bps),
            None => {
                eprintln!(
                    "threers: could not read {b:?} as a bitrate — expected something like \
                     \"5M\", \"800k\" or a plain number of bits per second. Encoding at QP 26."
                );
                Quality::Qp(26)
            }
        },
    };

    let expected = (width as usize) * (height as usize) * 4;
    let frames_u = frames as u32;
    let codec = options.codec;
    let captions = options.captions.as_ref().and_then(|c| {
        if c.mode.embeds() && !c.track.is_empty() {
            Some(&c.track)
        } else {
            None
        }
    });

    // P-frames by default: a keyframe every `keyframe_interval` frames (two
    // seconds when unset) and pictures predicted from the one before between
    // them, so whatever did not move costs next to nothing. A rendered
    // animation is mostly that, and it comes out an order of magnitude
    // smaller than coding every picture on its own. The all-intra writer is
    // kept for what only it does: a bitrate target (it has the rate control),
    // embedded captions (its muxer writes the text track), and
    // `keyframe_interval(1)`, which asks for it.
    let interval = options.keyframe_interval.unwrap_or(options.fps.max(1) * 2);
    if interval > 1
        && captions.is_none()
        && let Quality::Qp(qp) = quality
    {
        return export_native_h264_inter(
            width, height, frames, options, qp, interval, frame, tracer,
        );
    }

    tracer.emit_event(VideoExportEvent::Start {
        phase: VideoExportPhase::Capture,
        frames: frames_u,
        codec,
    });

    tracer.emit_event(VideoExportEvent::Start {
        phase: VideoExportPhase::Encode,
        frames: frames_u,
        codec,
    });

    // Render, convert and encode one frame at a time. Collecting them first
    // would hold `width * height * 1.5` bytes each — 7.5 GB for ten seconds of
    // 4K60, and the encoder only ever looks at one.
    let mut size_error = None;
    let file = std::fs::File::create(&options.output).map_err(VideoError::Io)?;
    let mut sink = std::io::BufWriter::new(file);
    let source = (0..frames).map(|i| {
        let buf = frame(i);
        if buf.len() != expected && size_error.is_none() {
            size_error = Some(VideoError::FrameSize {
                frame: i,
                expected,
                got: buf.len(),
            });
            // Keep the shape valid so the encoder can finish; the error is
            // returned below and the output discarded.
            return Yuv420Frame::new(width, height);
        }
        let done = (i + 1) as u32;
        tracer.emit_progress(make_progress(
            VideoExportPhase::Capture,
            done,
            frames_u,
            done as f32 / (frames_u as f32 + 1.0),
            codec,
        ));
        Yuv420Frame::from_rgba(width, height, &buf)
    });
    // Written as it is assembled, so the finished file is never held in memory
    // alongside the samples it was built from.
    let wrote = write_compressed_mp4_quality(
        &mut sink,
        width,
        height,
        options.fps,
        quality,
        captions,
        source,
        Some(frames_u),
    )
    .and_then(|()| sink.flush());
    // A frame of the wrong size is only discovered mid-stream, by which point
    // part of the file exists. Do not leave that behind for the caller to
    // mistake for output.
    if let Some(e) = size_error {
        drop(sink);
        let _ = std::fs::remove_file(&options.output);
        return Err(e);
    }
    wrote.map_err(VideoError::Io)?;

    tracer.emit_progress(make_progress(
        VideoExportPhase::Done,
        frames_u,
        frames_u,
        1.0,
        codec,
    ));
    Ok(())
}

/// [`export_native_h264`] with P-frames: threers' `InterEncoder` (a keyframe
/// every `interval` pictures, and one wherever the picture cuts), streamed to
/// disk by `Mp4StreamWriter` with only the keyframes marked as sync samples,
/// so players seek to pictures they can decode.
#[allow(clippy::too_many_arguments)]
fn export_native_h264_inter<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    qp: i32,
    interval: u32,
    frame: &mut F,
    tracer: &mut VideoExportTracer,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    use std::io::Write;
    use threers_codec::h264::InterEncoder;
    use threers_codec::hevc::Yuv420Frame;
    use threers_codec::mp4_stream::{Mp4StreamWriter, VideoConfig};

    let expected = (width as usize) * (height as usize) * 4;
    let frames_u = frames as u32;
    let codec = options.codec;
    for phase in [VideoExportPhase::Capture, VideoExportPhase::Encode] {
        tracer.emit_event(VideoExportEvent::Start {
            phase,
            frames: frames_u,
            codec,
        });
    }

    let mut encoder = InterEncoder::new(width, height, qp.clamp(0, 51)).keyframe_interval(interval);
    let config = VideoConfig {
        width,
        height,
        timescale: options.fps.max(1),
        avcc: encoder.avcc(),
        hvcc: None,
    };
    let file = std::fs::File::create(&options.output).map_err(VideoError::Io)?;
    let mut writer = Mp4StreamWriter::new(std::io::BufWriter::new(file), config, None)
        .map_err(VideoError::Io)?;
    let mut failed = None;
    for i in 0..frames {
        let buf = frame(i);
        if buf.len() != expected {
            failed = Some(VideoError::FrameSize {
                frame: i,
                expected,
                got: buf.len(),
            });
            break;
        }
        let picture = encoder.encode(&Yuv420Frame::from_rgba(width, height, &buf));
        if let Err(e) = writer.write_video_sample(&picture.sample, 1, picture.keyframe) {
            failed = Some(VideoError::Io(e));
            break;
        }
        let done = (i + 1) as u32;
        tracer.emit_progress(make_progress(
            VideoExportPhase::Capture,
            done,
            frames_u,
            done as f32 / (frames_u as f32 + 1.0),
            codec,
        ));
    }
    // A bad frame is only discovered mid-stream, by which point part of the
    // file exists. Do not leave that behind for the caller to mistake for
    // output.
    if let Some(e) = failed {
        drop(writer);
        let _ = std::fs::remove_file(&options.output);
        return Err(e);
    }
    let (_, mut sink) = writer.finish_with_sink().map_err(VideoError::Io)?;
    sink.flush().map_err(VideoError::Io)?;

    tracer.emit_progress(make_progress(
        VideoExportPhase::Done,
        frames_u,
        frames_u,
        1.0,
        codec,
    ));
    Ok(())
}

fn export_native_animation<F>(
    width: u32,
    height: u32,
    frames: usize,
    options: &VideoOptions,
    frame: &mut F,
    tracer: &mut VideoExportTracer,
) -> Result<(), VideoError>
where
    F: FnMut(usize) -> Vec<u8>,
{
    use threers_codec::animation::{
        encode_animation_rgba_with_progress, AnimationEncodeError, AnimationEncodeOptions,
        AnimationExportPhase, BrowserCodec,
    };

    let codec = match options.codec {
        VideoCodec::Gif => BrowserCodec::Gif,
        VideoCodec::Apng => BrowserCodec::Apng,
        _ => unreachable!("native animation export only handles GIF and APNG"),
    };
    let opts = AnimationEncodeOptions {
        width,
        height,
        fps: options.fps,
        codec,
        transparent: options.transparent,
        gif_colors: options.gif_colors,
    };
    let expected = (width as usize) * (height as usize) * 4;
    let frames_u = frames as u32;
    let vcodec = options.codec;

    tracer.emit_event(VideoExportEvent::Start {
        phase: VideoExportPhase::Capture,
        frames: frames_u,
        codec: vcodec,
    });

    let mut captured = Vec::with_capacity(frames);
    for i in 0..frames {
        let buf = frame(i);
        if buf.len() != expected {
            return Err(VideoError::FrameSize {
                frame: i,
                expected,
                got: buf.len(),
            });
        }
        captured.push(buf);
        let done = (i + 1) as u32;
        tracer.emit_progress(make_progress(
            VideoExportPhase::Capture,
            done,
            frames_u,
            done as f32 / (frames_u as f32 + 1.0),
            vcodec,
        ));
    }

    tracer.emit_event(VideoExportEvent::Start {
        phase: VideoExportPhase::Encode,
        frames: frames_u,
        codec: vcodec,
    });

    let bytes = encode_animation_rgba_with_progress(&opts, captured, |p| {
        let phase = match p.phase {
            AnimationExportPhase::Encode => VideoExportPhase::Encode,
            AnimationExportPhase::Done => VideoExportPhase::Done,
            AnimationExportPhase::Capture => VideoExportPhase::Capture,
        };
        tracer.emit_progress(make_progress(phase, p.frame, p.frames, p.ratio, vcodec));
    })
    .map_err(|error| match error {
        AnimationEncodeError::Empty => VideoError::NoFrames,
        AnimationEncodeError::FrameSize {
            frame,
            expected,
            got,
        } => VideoError::FrameSize {
            frame,
            expected,
            got,
        },
        AnimationEncodeError::Dimension => VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid native animation dimensions or options",
        )),
        AnimationEncodeError::Io(message) => VideoError::Io(std::io::Error::other(message)),
        e @ AnimationEncodeError::FeatureDisabled(_) => VideoError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            e.to_string(),
        )),
    })?;
    std::fs::write(&options.output, bytes).map_err(VideoError::Io)?;
    tracer.emit_progress(make_progress(
        VideoExportPhase::Done,
        frames_u,
        frames_u,
        1.0,
        vcodec,
    ));
    Ok(())
}

/// Paints the active cues into each captured frame.
struct CaptionBurner<'a> {
    painter: CaptionPainter,
    track: &'a CaptionTrack,
    fps: u32,
    width: u32,
    height: u32,
}

impl<'a> CaptionBurner<'a> {
    /// Build a burner if `options` asks for burned-in captions.
    fn prepare(
        options: &'a VideoOptions,
        width: u32,
        height: u32,
    ) -> Result<Option<Self>, VideoError> {
        let Some(captions) = options.captions.as_ref() else {
            return Ok(None);
        };
        if captions.mode.embeds() && options.codec.subtitle_encoder().is_none() {
            return Err(VideoError::Captions(format!(
                "{} has no subtitle track — use CaptionMode::Burn or ::Sidecar",
                options.codec.label().to_ascii_uppercase()
            )));
        }
        if !captions.mode.burns() || captions.track.is_empty() {
            return Ok(None);
        }

        let font = match &captions.font {
            Some(bytes) => CaptionFont::from_ttf_bytes(bytes).map_err(|e| {
                VideoError::Captions(format!("caption font could not be parsed: {e:?}"))
            })?,
            None => CaptionFont::builtin(),
        };
        // An unset style tracks the export height so captions stay
        // proportionate whether you render 480p or 4K.
        let style = captions
            .style
            .clone()
            .unwrap_or_else(|| CaptionStyle::default().for_height(height));

        Ok(Some(Self {
            painter: CaptionPainter::with_font(font).style(style),
            track: &captions.track,
            fps: options.fps.max(1),
            width,
            height,
        }))
    }

    /// Paint frame `index`, whose display time is `index / fps`.
    fn apply(&mut self, frame: &mut [u8], index: usize) {
        let time = index as f64 / self.fps as f64;
        self.painter
            .burn_in(frame, self.width, self.height, self.track, time);
    }
}

/// Write the sidecar subtitle file when the mode asks for one.
fn write_sidecar(options: &VideoOptions) -> Result<(), VideoError> {
    let Some(captions) = options.captions.as_ref() else {
        return Ok(());
    };
    if !captions.mode.writes_sidecar() || captions.track.is_empty() {
        return Ok(());
    }
    let path = captions.sidecar_for(&options.output);
    std::fs::write(path, captions.track.to_format(captions.format)).map_err(VideoError::Io)
}

#[cfg(test)]
mod caption_tests {
    use super::*;

    #[test]
    fn sidecar_paths_swap_the_extension() {
        assert_eq!(replace_extension("out.mp4", "srt"), "out.srt");
        assert_eq!(replace_extension("a/b/clip.webm", "vtt"), "a/b/clip.vtt");
        // No extension → gain one rather than clobbering the name.
        assert_eq!(replace_extension("out/movie", "srt"), "out/movie.srt");
        // A dot in a directory name is not an extension.
        assert_eq!(replace_extension("v1.2/clip", "srt"), "v1.2/clip.srt");
        // A dotfile keeps its leading dot.
        assert_eq!(replace_extension(".hidden", "srt"), ".hidden.srt");
        assert_eq!(
            replace_extension("C:\\vids\\a.mov", "vtt"),
            "C:\\vids\\a.vtt"
        );
    }

    #[test]
    fn sidecar_for_honors_format_and_explicit_path() {
        let mut export = CaptionExport::new(CaptionTrack::new());
        assert_eq!(export.sidecar_for("out.mp4"), "out.srt");
        export.format = CaptionFormat::Vtt;
        assert_eq!(export.sidecar_for("out.mp4"), "out.vtt");
        export.sidecar_path = Some("elsewhere/subs.vtt".into());
        assert_eq!(export.sidecar_for("out.mp4"), "elsewhere/subs.vtt");
    }

    #[test]
    fn caption_modes_describe_what_they_do() {
        assert!(CaptionMode::Burn.burns());
        assert!(!CaptionMode::Burn.writes_sidecar());
        assert!(!CaptionMode::Burn.embeds());
        assert!(CaptionMode::Sidecar.writes_sidecar());
        assert!(!CaptionMode::Sidecar.burns());
        assert!(CaptionMode::Embed.embeds());
        assert!(CaptionMode::BurnAndSidecar.burns());
        assert!(CaptionMode::BurnAndSidecar.writes_sidecar());
        // Burn is the default: captions are visible without player support.
        assert_eq!(CaptionMode::default(), CaptionMode::Burn);
    }

    #[test]
    fn caption_builders_are_no_ops_without_a_track() {
        // Setting caption options before `captions()` must not panic.
        let opts = VideoOptions::new("out.mp4")
            .caption_mode(CaptionMode::Embed)
            .caption_format(CaptionFormat::Vtt);
        assert!(opts.captions.is_none());
    }

    #[test]
    fn unset_caption_style_scales_itself_to_the_export_height() {
        let opts = VideoOptions::new("out.mp4").captions(CaptionTrack::new().cue(0.0, 1.0, "x"));
        let burner = CaptionBurner::prepare(&opts, 1280, 540).unwrap().unwrap();
        // Default style is authored for 1080p; 540 is half that.
        assert!((burner.painter.style.font_size - 17.0).abs() < 1e-4);

        // An explicit style is used verbatim.
        let opts = opts.caption_style(CaptionStyle::default().font_size(40.0));
        let burner = CaptionBurner::prepare(&opts, 1280, 540).unwrap().unwrap();
        assert_eq!(burner.painter.style.font_size, 40.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        for px in out.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[r, g, b, 255]);
        }
        out
    }

    #[test]
    fn video_exporter_emits_progress_events() {
        let dir = std::env::temp_dir().join("threers-video-events");
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("cube.gif");
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let ev2 = events.clone();
        let prog = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let p2 = prog.clone();

        VideoExporter::new(out.to_string_lossy().into_owned())
            .size(8, 8)
            .frames(4)
            .fps(10)
            .codec(VideoCodec::Gif)
            .gif_colors(32)
            .on_progress(move |p| p2.lock().unwrap().push(p.message.clone()))
            .on_event(move |e| {
                let label = match e {
                    VideoExportEvent::Start { phase, .. } => format!("start:{}", phase.as_str()),
                    VideoExportEvent::Progress(p) => format!("progress:{}", p.phase.as_str()),
                    VideoExportEvent::Capture(_) => "capture".into(),
                    VideoExportEvent::Encode(_) => "encode".into(),
                    VideoExportEvent::Complete { .. } => "complete".into(),
                    VideoExportEvent::Error { message } => format!("error:{message}"),
                };
                ev2.lock().unwrap().push(label);
            })
            .export(|i| {
                let c = ((i * 40) % 255) as u8;
                solid(8, 8, c, 80, 200)
            })
            .expect("export");

        let events = events.lock().unwrap().clone();
        assert!(events.iter().any(|e| e.starts_with("start:")), "{events:?}");
        assert!(events.iter().any(|e| e == "capture"), "{events:?}");
        assert!(events.iter().any(|e| e == "encode"), "{events:?}");
        assert!(events.iter().any(|e| e == "complete"), "{events:?}");
        let prog = prog.lock().unwrap().clone();
        assert!(!prog.is_empty(), "expected progress messages");
        assert!(out.is_file());
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[..3], b"GIF");
    }

    /// A second of a tone, for the sound.
    fn tone() -> threers_codec::pcm::Pcm {
        threers_codec::pcm::Pcm {
            sample_rate: 48_000,
            channels: vec![(0..48_000)
                .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.3)
                .collect()],
        }
    }

    fn out(name: &str) -> String {
        let dir = std::env::temp_dir().join("threers-video-native");
        let _ = std::fs::create_dir_all(&dir);
        dir.join(name).to_string_lossy().into_owned()
    }

    /// The pictures of a file, decoded by threers.
    fn pictures(path: &str) -> usize {
        let bytes = std::fs::read(path).unwrap();
        let mut n = 0;
        threers_codec::decode::decode_video(&bytes, |_, _| {
            n += 1;
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{path}: {e}"));
        n
    }

    #[test]
    fn mp4_exports_carry_sound_and_captions_without_leaving_the_process() {
        let track = CaptionTrack::new().cue(0.1, 0.6, "native captions");
        for codec in [
            VideoCodec::H264,
            VideoCodec::Hevc,
            VideoCodec::HevcVideoToolbox,
        ] {
            let path = out(&format!("sound-{}.mp4", codec.label()));
            let opts = VideoOptions::new(path.clone())
                .fps(10)
                .codec(codec)
                .audio(tone())
                .captions(track.clone())
                .caption_mode(CaptionMode::Embed);
            export_video(64, 48, 10, &opts, |i| {
                solid(64, 48, (i * 20) as u8, 90, 160)
            })
            .unwrap_or_else(|e| panic!("{codec:?}: {e}"));
            assert_eq!(pictures(&path), 10, "{codec:?}");
            let bytes = std::fs::read(&path).unwrap();
            let sound = threers_codec::audio_file::read(&bytes).expect("its sound");
            assert!(
                (sound.duration() - 1.0).abs() < 0.03,
                "{codec:?}: {}s",
                sound.duration()
            );
            assert!(
                bytes.windows(15).any(|w| w == b"native captions"),
                "{codec:?}"
            );
        }
        // Without sound, each still writes its pictures.
        for codec in [VideoCodec::Hevc, VideoCodec::HevcVideoToolbox] {
            let path = out(&format!("plain-{}.mp4", codec.label()));
            export_video(
                64,
                48,
                6,
                &VideoOptions::new(path.clone()).fps(10).codec(codec),
                |i| solid(64, 48, 30, (i * 30) as u8, 200),
            )
            .unwrap_or_else(|e| panic!("{codec:?}: {e}"));
            assert_eq!(pictures(&path), 6, "{codec:?}");
        }
    }

    #[test]
    fn webm_exports_carry_opus_sound() {
        let path = out("sound.webm");
        let opts = VideoOptions::new(path.clone())
            .fps(10)
            .codec(VideoCodec::Vp9)
            .audio(tone());
        export_video(64, 48, 10, &opts, |i| {
            solid(64, 48, (i * 20) as u8, 60, 120)
        })
        .unwrap();
        assert_eq!(pictures(&path), 10);
        let bytes = std::fs::read(&path).unwrap();
        let sound = threers_codec::opus::decode_webm(&bytes).expect("its sound");
        assert_eq!(
            sound.planes[0].len(),
            48_000,
            "a second, as long as the pictures"
        );
        let rms = (sound.planes[0][10_000..40_000]
            .iter()
            .map(|s| s * s)
            .sum::<f32>()
            / 30_000.0)
            .sqrt();
        assert!(
            (rms - 0.3 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.03,
            "rms {rms}"
        );
    }

    #[test]
    fn webm_exports_keep_alpha_and_captions() {
        let path = out("alpha.webm");
        let opts = VideoOptions::new(path.clone())
            .fps(30)
            .codec(VideoCodec::Vp9)
            .transparent(true)
            .captions(CaptionTrack::new().cue(0.0, 0.2, "webvtt cue"))
            .caption_mode(CaptionMode::Embed);
        export_video(64, 48, 30, &opts, |i| {
            let mut px = solid(64, 48, 200, 40, (i * 8) as u8);
            for p in px.chunks_mut(4).take(64 * 24) {
                p[3] = 0;
            }
            px
        })
        .unwrap();
        assert_eq!(pictures(&path), 30);
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.windows(10).any(|w| w == b"webvtt cue"));
        assert!(
            bytes.windows(2).any(|w| w == [0x53, 0xC0]),
            "an AlphaMode element"
        );
    }

    #[test]
    fn codecs_without_sound_say_so() {
        for (codec, name) in [(VideoCodec::Gif, "x.gif"), (VideoCodec::Apng, "x.png")] {
            let opts = VideoOptions::new(out(name)).codec(codec).audio(tone());
            let e = export_video(64, 48, 2, &opts, |_| solid(64, 48, 0, 0, 0)).unwrap_err();
            assert!(matches!(e, VideoError::Audio(_)), "{codec:?}: {e}");
        }
    }
}
