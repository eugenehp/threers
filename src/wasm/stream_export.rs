//! Bindings split out of `wasm.rs` by area (see the `mod` list there):
//! streaming animation writers (feature native-codec).
//!
//! `encodeGifRgba` and `encodeMp4Rgba` take every frame at once, so a page
//! holds the whole clip as RGBA twice — once in JS and once copied into wasm
//! memory — before a byte is encoded: 1.1 GB each for 27 s of 960×448 at
//! 24 fps. These take a frame at a time and keep only the output.

use super::*;

/// An animated GIF written a frame at a time, each with its own palette.
#[cfg(feature = "gif")]
#[wasm_bindgen]
pub struct WebGifWriter {
    inner: Option<crate::codec::gif::GifWriter<Vec<u8>>>,
    fps: u16,
}

#[cfg(feature = "gif")]
#[wasm_bindgen]
impl WebGifWriter {
    /// `colors` is the palette size (2–256), clamped.
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32, fps: u32, colors: u16) -> Result<WebGifWriter, JsValue> {
        use crate::codec::gif::{GifOptions, GifWriter, PaletteMode};
        let opts = GifOptions::default()
            .colors(colors.clamp(2, 256))
            .dither(true)
            .diff_rects(true)
            .transparency(false)
            .palette_mode(PaletteMode::Local);
        let writer = GifWriter::new(Vec::new(), width, height, 0, opts)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            inner: Some(writer),
            fps: fps.clamp(1, u16::MAX as u32) as u16,
        })
    }

    /// Adds one tightly packed RGBA8 frame.
    pub fn push(&mut self, rgba: &[u8]) -> Result<(), JsValue> {
        let writer = self
            .inner
            .as_mut()
            .ok_or_else(|| JsValue::from_str("WebGifWriter: already finished"))?;
        writer
            .write_frame(rgba, 1, self.fps)
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The finished file. The writer is spent afterwards.
    pub fn finish(&mut self) -> Result<js_sys::Uint8Array, JsValue> {
        let writer = self
            .inner
            .take()
            .ok_or_else(|| JsValue::from_str("WebGifWriter: already finished"))?;
        let bytes = writer
            .finish()
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(js_sys::Uint8Array::from(bytes.as_slice()))
    }
}

/// An H.264 MP4 muxed a sample at a time, for frames a browser's own encoder
/// (WebCodecs `VideoEncoder`, `avc: { format: 'avc' }`) has already coded.
#[wasm_bindgen]
pub struct WebMp4Writer {
    inner: Option<crate::codec::mp4_stream::Mp4StreamWriter<std::io::Cursor<Vec<u8>>>>,
}

#[wasm_bindgen]
impl WebMp4Writer {
    /// `avcc` is the encoder's `decoderConfig.description`; `timescale` the
    /// ticks per second sample durations are given in (WebCodecs uses µs).
    #[wasm_bindgen(constructor)]
    pub fn new(
        width: u32,
        height: u32,
        timescale: u32,
        avcc: &[u8],
    ) -> Result<WebMp4Writer, JsValue> {
        use crate::codec::mp4_stream::{Mp4StreamWriter, VideoConfig};
        let video = VideoConfig {
            width,
            height,
            timescale: timescale.max(1),
            avcc: avcc.to_vec(),
        };
        let writer = Mp4StreamWriter::new(std::io::Cursor::new(Vec::new()), video, None)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            inner: Some(writer),
        })
    }

    /// Adds one coded frame: length-prefixed NAL units, its duration in the
    /// timescale, and whether it is a keyframe.
    #[wasm_bindgen(js_name = pushSample)]
    pub fn push_sample(
        &mut self,
        sample: &[u8],
        duration: u32,
        keyframe: bool,
    ) -> Result<(), JsValue> {
        let writer = self
            .inner
            .as_mut()
            .ok_or_else(|| JsValue::from_str("WebMp4Writer: already finished"))?;
        writer
            .write_video_sample(sample, duration, keyframe)
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// The finished file. The writer is spent afterwards.
    pub fn finish(&mut self) -> Result<js_sys::Uint8Array, JsValue> {
        let writer = self
            .inner
            .take()
            .ok_or_else(|| JsValue::from_str("WebMp4Writer: already finished"))?;
        let (_, sink) = writer
            .finish_with_sink()
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(js_sys::Uint8Array::from(sink.get_ref().as_slice()))
    }
}
