//! Sound for a rendered video: clips placed on a timeline, mixed, and
//! written as AAC beside the pictures in one MP4.
//!
//! A [`Mix`] holds clips (decoded [`Pcm`], from
//! [`audio_file::read`](crate::audio_file::read) or made in code), each at
//! a time, with a gain, fades and a stretch of it to play. [`Mix::render`]
//! resamples and sums them into one stereo track; [`Mix::levels`] says how
//! loud it is at each video frame, for pictures that move with the sound.
//! [`write_mp4_with_audio`] encodes frames as they are drawn (H.264 or HEVC,
//! one in memory at a time) with the mix as AAC, in step, and captions as a
//! soft-subtitle track.
//!
//! ```
//! use threers_codec::mix::Mix;
//! use threers_codec::pcm::Pcm;
//!
//! // A second of a 440 Hz tone, fading out, from half a second in.
//! let tone = Pcm {
//!     sample_rate: 44_100,
//!     channels: vec![(0..44_100).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin() * 0.5).collect()],
//! };
//! let mut mix = Mix::new();
//! mix.add(&tone, 0.5).fade_out(0.25);
//! let track = mix.render(2.0);
//! assert_eq!((track.sample_rate, track.channels.len(), track.frames()), (48_000, 2, 96_000));
//! assert_eq!(track.channels[0][10_000], 0.0, "silent before it starts");
//! ```

use crate::pcm::Pcm;

/// Samples a second of a mix.
pub const RATE: u32 = 48_000;

/// A clip on a [`Mix`]'s timeline. Times in seconds.
#[derive(Debug, Clone)]
pub struct Clip {
    /// Stereo at [`RATE`].
    left: Vec<f32>,
    right: Vec<f32>,
    /// When it starts on the timeline.
    at: f32,
    gain: f32,
    fade_in: f32,
    fade_out: f32,
    /// Where in the clip it starts playing, and for how long.
    from: f32,
    length: Option<f32>,
    /// Volume keys: `(seconds from the clip's start, gain)`, straight
    /// between them, held past the ends.
    volume: Vec<(f32, f32)>,
}

impl Clip {
    /// Louder or quieter: 1 as it is, 0.5 about 6 dB down.
    pub fn gain(&mut self, gain: f32) -> &mut Self {
        self.gain = gain.max(0.0);
        self
    }

    /// Rises from silence over its first `seconds`.
    pub fn fade_in(&mut self, seconds: f32) -> &mut Self {
        self.fade_in = seconds.max(0.0);
        self
    }

    /// Falls to silence over its last `seconds`.
    pub fn fade_out(&mut self, seconds: f32) -> &mut Self {
        self.fade_out = seconds.max(0.0);
        self
    }

    /// Plays from `seconds` into the clip.
    pub fn from(&mut self, seconds: f32) -> &mut Self {
        self.from = seconds.max(0.0);
        self
    }

    /// Plays for `seconds` at most.
    /// Its volume over time: gains at times from where it starts playing
    /// (a duck under a voice, a swell), on top of [`gain`](Self::gain).
    pub fn volume(&mut self, keys: &[(f32, f32)]) -> &mut Self {
        let mut k = keys.to_vec();
        k.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.volume = k;
        self
    }

    fn volume_at(&self, seconds: f32) -> f32 {
        let k = &self.volume;
        match k.iter().position(|v| v.0 > seconds) {
            None => k.last().map_or(1.0, |v| v.1),
            Some(0) => k[0].1,
            Some(i) => {
                let (a, b) = (k[i - 1], k[i]);
                a.1 + (b.1 - a.1) * (seconds - a.0) / (b.0 - a.0).max(1e-9)
            }
        }
    }

    pub fn length(&mut self, seconds: f32) -> &mut Self {
        self.length = Some(seconds.max(0.0));
        self
    }

    /// Its samples on the timeline: where they start, left and right, with
    /// its gain and fades.
    fn placed(&self) -> (i64, Vec<f32>, Vec<f32>) {
        let rate = RATE as f32;
        let skip = ((self.from * rate) as usize).min(self.left.len());
        let mut n = self.left.len() - skip;
        if let Some(l) = self.length {
            n = n.min((l * rate) as usize);
        }
        let (fi, fo) = (self.fade_in * rate, self.fade_out * rate);
        let shape = |i: usize| {
            let mut g = self.gain;
            if !self.volume.is_empty() {
                g *= self.volume_at(i as f32 / rate);
            }
            if fi > 0.0 {
                g *= (i as f32 / fi).min(1.0);
            }
            if fo > 0.0 {
                g *= ((n - i) as f32 / fo).min(1.0);
            }
            g
        };
        let left = (0..n).map(|i| self.left[skip + i] * shape(i)).collect();
        let right = (0..n).map(|i| self.right[skip + i] * shape(i)).collect();
        ((self.at * rate).round() as i64, left, right)
    }
}

/// Clips on a timeline, mixed into stereo at [`RATE`]. See the
/// [module docs](self).
#[derive(Debug, Clone, Default)]
pub struct Mix {
    clips: Vec<Clip>,
}

impl Mix {
    pub fn new() -> Self {
        Self::default()
    }

    /// Plays `pcm` from `at` seconds: one channel to both sides, two as
    /// they are, more by their first two. Returns it, to set its gain,
    /// fades and stretch.
    pub fn add(&mut self, pcm: &Pcm, at: f32) -> &mut Clip {
        let stereo = stereo(pcm);
        let (left, right) = if pcm.sample_rate == RATE {
            stereo
        } else {
            let mut both = resample(&[stereo.0, stereo.1], pcm.sample_rate, RATE);
            let right = both.pop().unwrap_or_default();
            (both.pop().unwrap_or_default(), right)
        };
        self.clips.push(Clip {
            left,
            right,
            at,
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            from: 0.0,
            length: None,
            volume: Vec::new(),
        });
        self.clips.last_mut().expect("just added")
    }

    /// The first `seconds` of the mix: stereo at [`RATE`], each sample the
    /// sum of the clips playing then, kept within -1 to 1.
    pub fn render(&self, seconds: f32) -> Pcm {
        let n = (seconds.max(0.0) * RATE as f32).round() as usize;
        let (mut left, mut right) = (vec![0.0f32; n], vec![0.0f32; n]);
        for clip in &self.clips {
            let (start, l, r) = clip.placed();
            for (i, (a, b)) in l.iter().zip(&r).enumerate() {
                let at = start + i as i64;
                if at < 0 {
                    continue;
                }
                if at as usize >= n {
                    break;
                }
                left[at as usize] += a;
                right[at as usize] += b;
            }
        }
        for s in left.iter_mut().chain(right.iter_mut()) {
            *s = s.clamp(-1.0, 1.0);
        }
        Pcm {
            sample_rate: RATE,
            channels: vec![left, right],
        }
    }

    /// How loud the first `seconds` are at each of `fps` frames a second:
    /// the RMS of both sides over that frame's samples, 0 silent and about
    /// 0.7 for a full-scale tone. For pictures that move with the sound.
    /// The first `seconds` as a spectrum at each of `fps` frames a second:
    /// `bands` levels from 0 to 1 (60 dB below full scale to full scale),
    /// low frequencies first, the bands spaced evenly in pitch from 40 Hz
    /// to 16 kHz. For bars and shapes that move with the music.
    pub fn spectrum(&self, seconds: f32, fps: f32, bands: usize) -> Vec<Vec<f32>> {
        const N: usize = 2048;
        let track = self.render(seconds);
        let mono: Vec<f32> = (0..track.frames())
            .map(|i| 0.5 * (track.channels[0][i] + track.channels[1][i]))
            .collect();
        let frames = (seconds * fps).ceil().max(0.0) as usize;
        let window: Vec<f32> = (0..N)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())
            .collect();
        let edges: Vec<f32> = (0..=bands)
            .map(|b| 40.0 * (16_000.0f32 / 40.0).powf(b as f32 / bands.max(1) as f32))
            .collect();
        (0..frames)
            .map(|f| {
                let centre = (f as f32 / fps * RATE as f32) as isize;
                let mut re: Vec<f32> = (0..N)
                    .map(|i| {
                        let at = centre - N as isize / 2 + i as isize;
                        let s = if at >= 0 {
                            mono.get(at as usize).copied().unwrap_or(0.0)
                        } else {
                            0.0
                        };
                        s * window[i]
                    })
                    .collect();
                let mut im = vec![0f32; N];
                fft(&mut re, &mut im);
                let bin_hz = RATE as f32 / N as f32;
                (0..bands)
                    .map(|b| {
                        // Each bin to one band; a band narrower than a
                        // bin still reads the one it falls in.
                        let lo = (edges[b] / bin_hz).round() as usize;
                        let hi = ((edges[b + 1] / bin_hz).round() as usize).max(lo + 1);
                        let peak = (lo..hi.min(N / 2))
                            .map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt())
                            .fold(0.0f32, f32::max);
                        // A full-scale sine peaks at N/4 through the Hann window.
                        let db = 20.0 * (peak / (N as f32 / 4.0)).max(1e-9).log10();
                        ((db + 60.0) / 60.0).clamp(0.0, 1.0)
                    })
                    .collect()
            })
            .collect()
    }

    pub fn levels(&self, seconds: f32, fps: f32) -> Vec<f32> {
        let track = self.render(seconds);
        let per = (RATE as f32 / fps.max(1e-3)).max(1.0);
        let frames = (seconds * fps).ceil().max(0.0) as usize;
        (0..frames)
            .map(|f| {
                let (a, b) = ((f as f32 * per) as usize, ((f + 1) as f32 * per) as usize);
                let b = b.min(track.frames());
                if a >= b {
                    return 0.0;
                }
                let sum: f32 = track
                    .channels
                    .iter()
                    .flat_map(|c| &c[a..b])
                    .map(|s| s * s)
                    .sum();
                (sum / (2 * (b - a)) as f32).sqrt()
            })
            .collect()
    }
}

/// An in-place radix-2 FFT (`re.len()` a power of two).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let a = -std::f32::consts::TAU / len as f32;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (a * k as f32).sin_cos();
                let (u, v) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[v] * c - im[v] * s, re[v] * s + im[v] * c);
                re[v] = re[u] - tr;
                im[v] = im[u] - ti;
                re[u] += tr;
                im[u] += ti;
            }
        }
        len <<= 1;
    }
}

/// `pcm` as two channels.
fn stereo(pcm: &Pcm) -> (Vec<f32>, Vec<f32>) {
    match pcm.channels.as_slice() {
        [] => (vec![], vec![]),
        [mono] => (mono.clone(), mono.clone()),
        [l, r, ..] => (l.clone(), r.clone()),
    }
}

/// Planar `channels` from `from` to `to` samples a second (libswresample's
/// filter, as [`SwrStream`](crate::swr::SwrStream) runs it).
pub(crate) fn resample(channels: &[Vec<f32>], from: u32, to: u32) -> Vec<Vec<f32>> {
    let want =
        (channels.first().map_or(0, Vec::len) as u64 * to as u64 / from.max(1) as u64) as usize;
    let Ok(mut swr) = crate::swr::SwrStream::new(from, to, channels.len(), 32) else {
        return channels.to_vec();
    };
    let input: Vec<&[f32]> = channels.iter().map(Vec::as_slice).collect();
    let mut out = vec![Vec::with_capacity(want); channels.len()];
    swr.convert(&mut out, usize::MAX, &input);
    swr.flush(&mut out, usize::MAX);
    for c in &mut out {
        c.resize(want, 0.0);
    }
    out
}

/// How [`write_mp4_with_audio`] codes the pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mp4Video {
    /// H.264 at quantizer `qp` (26 is a fair middle; lower is better and
    /// bigger), a keyframe every `keyframe_interval` pictures and P-frames
    /// between (`1`: every picture on its own).
    H264 { qp: i32, keyframe_interval: u32 },
    /// HEVC at quantizer `qp`, every picture on its own: smaller than H.264
    /// at the same quality, played by fewer browsers.
    Hevc { qp: i32 },
}

/// The pictures' encoder, whichever codec.
enum Pictures {
    Inter(Box<crate::h264::InterEncoder>),
    Intra(crate::h264::CompressedEncoder),
    Hevc(crate::hevc::CompressedEncoder, i32),
}

impl Pictures {
    /// The next picture as an MP4 sample, and whether it is a keyframe.
    fn encode(&mut self, frame: &crate::hevc::Yuv420Frame) -> (Vec<u8>, bool) {
        match self {
            Pictures::Inter(e) => {
                let p = e.encode(frame);
                (p.sample, p.keyframe)
            }
            Pictures::Intra(e) => (e.encode_sample(frame), true),
            Pictures::Hevc(e, qp) => (e.encode_sample_at(frame, *qp), true),
        }
    }
}

/// Writes an MP4 of `frames` (RGBA8, `width` × `height`, `fps` a second;
/// even sizes) coded as `video`, with `audio` as AAC at `bitrate` bits a
/// second and `captions` as a soft-subtitle track, to `out`. Frames are
/// encoded as they come, one in memory at a time; the sound is laid between
/// them in step, and cut to the pictures' length. Nothing leaves the
/// process: the encoders and the muxer are threers' own.
#[allow(clippy::too_many_arguments)]
pub fn write_mp4_with_audio<W, I>(
    out: W,
    width: u32,
    height: u32,
    fps: u32,
    video: Mp4Video,
    frames: I,
    audio: Option<&Pcm>,
    bitrate: u32,
    captions: Option<&crate::captions::CaptionTrack>,
) -> std::io::Result<crate::mp4_stream::Mp4StreamStats>
where
    W: std::io::Write + std::io::Seek,
    I: IntoIterator<Item = Vec<u8>>,
{
    use crate::aac::encoder::{AacEncoder, EncoderConfig, DELAY, FRAME};
    use crate::hevc::Yuv420Frame;
    use crate::mp4_stream::{AudioConfig, Mp4StreamWriter, VideoConfig};
    use std::io::{Error, ErrorKind};

    if !width.is_multiple_of(2) || !height.is_multiple_of(2) || width == 0 || height == 0 {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "width and height must be even",
        ));
    }
    let fps = fps.max(1);
    let mut pictures = match video {
        Mp4Video::H264 {
            qp,
            keyframe_interval,
        } if keyframe_interval > 1 => Pictures::Inter(Box::new(
            crate::h264::InterEncoder::new(width, height, qp.clamp(0, 51))
                .keyframe_interval(keyframe_interval),
        )),
        Mp4Video::H264 { qp, .. } => Pictures::Intra(crate::h264::CompressedEncoder::new(
            width,
            height,
            qp.clamp(0, 51),
        )),
        Mp4Video::Hevc { qp } => Pictures::Hevc(
            crate::hevc::CompressedEncoder::new(width, height, qp.clamp(0, 51)),
            qp.clamp(0, 51),
        ),
    };
    let config = match &pictures {
        Pictures::Inter(e) => VideoConfig {
            width,
            height,
            timescale: fps,
            avcc: e.avcc(),
            hvcc: None,
        },
        Pictures::Intra(e) => VideoConfig {
            width,
            height,
            timescale: fps,
            avcc: e.avcc(),
            hvcc: None,
        },
        Pictures::Hevc(e, _) => VideoConfig {
            width,
            height,
            timescale: fps,
            avcc: vec![],
            hvcc: Some(e.hvcc()),
        },
    };
    // The sound, all encoded up front (small beside the pictures), at its
    // own rate and in two channels at most.
    let mut packets: Vec<Vec<u8>> = vec![];
    let mut audio_config = None;
    let mut rate = RATE;
    if let Some(pcm) = audio.filter(|p| p.frames() > 0) {
        rate = pcm.sample_rate;
        let channels: Vec<&[f32]> = pcm.channels.iter().take(2).map(Vec::as_slice).collect();
        let mut enc = AacEncoder::new(EncoderConfig::new(rate, channels.len(), bitrate))
            .map_err(|e| Error::new(ErrorKind::InvalidInput, format!("{e:?}")))?;
        packets = enc
            .push(&channels)
            .map_err(|e| Error::new(ErrorKind::InvalidInput, format!("{e:?}")))?;
        packets.extend(enc.finish());
        audio_config = Some(AudioConfig::aac(
            rate,
            channels.len() as u16,
            enc.audio_specific_config().to_vec(),
            DELAY as u32,
        ));
    }
    let mut writer = Mp4StreamWriter::new(out, config, audio_config)?;
    if let Some(track) = captions {
        writer = writer.with_captions(track.clone());
    }
    let mut next_packet = 0usize;
    let mut count = 0u64;
    for rgba in frames {
        if rgba.len() != (width * height * 4) as usize {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "a frame of the wrong size",
            ));
        }
        let (sample, key) = pictures.encode(&Yuv420Frame::from_rgba(width, height, &rgba));
        writer.write_video_sample(&sample, 1, key)?;
        count += 1;
        // The sound up to the end of this picture (packets start the
        // encoder's delay early).
        let until = count * rate as u64 / fps as u64 + DELAY as u64;
        while next_packet < packets.len() && (next_packet * FRAME) as u64 <= until {
            writer.write_audio_packet(&packets[next_packet], FRAME as u32)?;
            next_packet += 1;
        }
    }
    // What is left of the sound, up to the pictures' end and the delay.
    let until = count * rate as u64 / fps as u64 + DELAY as u64;
    while next_packet < packets.len() && ((next_packet * FRAME) as u64) < until {
        writer.write_audio_packet(&packets[next_packet], FRAME as u32)?;
        next_packet += 1;
    }
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, seconds: f32, hz: f32, amp: f32) -> Pcm {
        let n = (rate as f32 * seconds) as usize;
        Pcm {
            sample_rate: rate,
            channels: vec![(0..n)
                .map(|i| (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin() * amp)
                .collect()],
        }
    }

    #[test]
    fn clips_land_where_they_are_placed_and_sum() {
        let mut mix = Mix::new();
        mix.add(&tone(RATE, 1.0, 100.0, 0.25), 0.0);
        mix.add(&tone(RATE, 1.0, 100.0, 0.25), 0.0).gain(2.0);
        let t = mix.render(1.0);
        // A quarter period in: the peak, 0.25 + 0.5.
        assert!(
            (t.channels[0][120] - 0.75).abs() < 1e-3,
            "{}",
            t.channels[0][120]
        );
        assert_eq!(t.channels[0], t.channels[1], "mono to both sides");
        // Placed later and trimmed: silent outside its stretch.
        let mut later = Mix::new();
        later
            .add(&tone(RATE, 2.0, 100.0, 0.5), 0.5)
            .from(1.0)
            .length(0.25);
        let t = later.render(1.0);
        assert!(t.channels[0][..24_000 - 1].iter().all(|&s| s == 0.0));
        assert!(t.channels[0][24_000..36_000].iter().any(|&s| s.abs() > 0.4));
        assert!(t.channels[0][36_001..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn fades_and_levels_follow_the_sound() {
        let mut mix = Mix::new();
        mix.add(&tone(44_100, 1.0, 440.0, 1.0), 0.0).fade_in(0.5);
        let levels = mix.levels(1.0, 10.0);
        assert_eq!(levels.len(), 10);
        assert!(levels[0] < 0.1, "starting from silence: {levels:?}");
        assert!(
            levels.windows(2).take(4).all(|w| w[1] > w[0]),
            "rising: {levels:?}"
        );
        assert!(
            (levels[8] - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.03,
            "full: {levels:?}"
        );
        // Resampled from 44.1 kHz, as long as it was.
        assert_eq!(mix.render(1.0).frames(), RATE as usize);
    }

    #[test]
    fn a_video_with_sound_reads_back() {
        let (w, h, fps) = (64u32, 48u32, 10u32);
        let frames = (0..10).map(|i| {
            let v = (i * 25) as u8;
            (0..w * h)
                .flat_map(|_| [v, 255 - v, 128, 255])
                .collect::<Vec<u8>>()
        });
        let mut mix = Mix::new();
        mix.add(&tone(RATE, 1.0, 440.0, 0.5), 0.0);
        let track = mix.render(1.0);
        let mut file = std::io::Cursor::new(Vec::new());
        let video = Mp4Video::H264 {
            qp: 26,
            keyframe_interval: 5,
        };
        write_mp4_with_audio(
            &mut file,
            w,
            h,
            fps,
            video,
            frames,
            Some(&track),
            128_000,
            None,
        )
        .unwrap();
        let bytes = file.into_inner();
        // The sound decodes back, as long as the pictures, and still a tone.
        let back = crate::audio_file::read(&bytes).expect("its sound reads");
        assert_eq!((back.sample_rate, back.channels.len()), (RATE, 2));
        assert!((back.duration() - 1.0).abs() < 0.03, "{}s", back.duration());
        let mid = &back.channels[0][20_000..28_000];
        let rms = (mid.iter().map(|s| s * s).sum::<f32>() / mid.len() as f32).sqrt();
        assert!(
            (rms - 0.5 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.05,
            "rms {rms}"
        );
    }

    #[cfg(feature = "decode")]
    #[test]
    fn hevc_with_sound_and_captions_reads_back_with_our_own_decoders() {
        let (w, h, fps) = (64u32, 48u32, 10u32);
        let frames = (0..10).map(|i| {
            let v = (i * 25) as u8;
            (0..w * h)
                .flat_map(|_| [v, 128, 255 - v, 255])
                .collect::<Vec<u8>>()
        });
        let mut mix = Mix::new();
        mix.add(&tone(44_100, 1.0, 330.0, 0.4), 0.0);
        let captions = crate::captions::CaptionTrack::parse_srt(
            "1\n00:00:00,200 --> 00:00:00,800\nOne threers caption\n",
        )
        .unwrap();
        let mut file = std::io::Cursor::new(Vec::new());
        let stats = write_mp4_with_audio(
            &mut file,
            w,
            h,
            fps,
            Mp4Video::Hevc { qp: 26 },
            frames,
            Some(&mix.render(1.0)),
            96_000,
            Some(&captions),
        )
        .unwrap();
        assert_eq!(stats.video_samples, 10);
        let bytes = file.into_inner();
        assert!(bytes.windows(4).any(|b| b == b"hvcC"), "an HEVC track");
        assert!(bytes.windows(4).any(|b| b == b"tx3g"), "a caption track");
        assert!(
            bytes.windows(19).any(|b| b == b"One threers caption"),
            "with its text"
        );
        let mut pictures = 0;
        crate::decode::decode_video(&bytes, |_, f| {
            assert_eq!((f.width, f.height), (w, h));
            pictures += 1;
            Ok(())
        })
        .expect("its pictures decode");
        assert_eq!(pictures, 10);
        let back = crate::audio_file::read(&bytes).expect("its sound reads");
        assert!((back.duration() - 1.0).abs() < 0.03, "{}s", back.duration());
    }

    #[test]
    fn volume_keys_shape_a_clip() {
        let mut mix = Mix::new();
        mix.add(&tone(RATE, 1.0, 100.0, 0.5), 0.0)
            .volume(&[(0.0, 0.0), (0.5, 1.0)]);
        let levels = mix.levels(1.0, 10.0);
        assert!(levels[0] < 0.05 && levels[2] < levels[4], "{levels:?}");
        assert!(
            (levels[8] - 0.5 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.02,
            "{levels:?}"
        );
    }

    #[test]
    fn a_tone_lights_its_own_band() {
        let mut mix = Mix::new();
        mix.add(&tone(RATE, 1.0, 1000.0, 0.8), 0.0);
        let s = mix.spectrum(1.0, 10.0, 24);
        assert_eq!((s.len(), s[5].len()), (10, 24));
        // 1 kHz: band k spans 40 * 400^(k/24) Hz up; that is band 12.
        let frame = &s[5];
        let top = frame.iter().copied().fold(0.0f32, f32::max);
        assert_eq!(frame[12], top, "{frame:?}");
        assert!(frame[12] > 0.9 && frame[2] < 0.3, "{frame:?}");
    }
}
