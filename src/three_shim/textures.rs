//! Textures: three.js's defaults for each texture class, `needsUpdate` /
//! `version` bookkeeping, colours to RGBA bytes before upload, and which
//! path a `VideoTexture` takes for each frame.
//!
//! The pixels themselves stay in the browser (canvases, video elements); what
//! is decided about them is here.

/// three.js `NearestFilter`.
pub const NEAREST_FILTER: u32 = 1003;
/// three.js `LinearFilter`.
pub const LINEAR_FILTER: u32 = 1006;
/// three.js `LinearMipmapLinearFilter`.
pub const LINEAR_MIPMAP_LINEAR_FILTER: u32 = 1008;
/// three.js `ClampToEdgeWrapping`.
pub const CLAMP_TO_EDGE_WRAPPING: u32 = 1001;
/// three.js `RGBAFormat`.
pub const RGBA_FORMAT: u32 = 1023;
/// three.js `RedFormat`.
pub const RED_FORMAT: u32 = 1028;
/// three.js `UnsignedByteType`.
pub const UNSIGNED_BYTE_TYPE: u32 = 1009;
/// three.js `FloatType`.
pub const FLOAT_TYPE: u32 = 1015;
/// three.js `CubeReflectionMapping`, a `CubeTexture`'s default.
pub const CUBE_REFLECTION_MAPPING: u32 = 301;
/// three.js `CubeRefractionMapping`.
pub const CUBE_REFRACTION_MAPPING: u32 = 302;

/// The 1×1 white texel a texture without an image samples.
pub const WHITE_PIXEL: [u8; 4] = [255, 255, 255, 255];

/// A texture's sampling and storage settings as three.js constructs them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureDefaults {
    pub mag_filter: u32,
    pub min_filter: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
    /// `Data3DTexture` only.
    pub wrap_r: Option<u32>,
    pub format: u32,
    pub type_: u32,
    pub generate_mipmaps: bool,
    pub flip_y: bool,
    pub unpack_alignment: u32,
}

/// `Texture`, `CanvasTexture` (and the 2-D classes built on them):
/// linear magnification, trilinear minification, clamped, RGBA bytes.
/// (three.js's own `Texture` default wrap is `ClampToEdgeWrapping` too.)
pub fn texture_defaults() -> TextureDefaults {
    TextureDefaults {
        mag_filter: LINEAR_FILTER,
        min_filter: LINEAR_MIPMAP_LINEAR_FILTER,
        wrap_s: CLAMP_TO_EDGE_WRAPPING,
        wrap_t: CLAMP_TO_EDGE_WRAPPING,
        wrap_r: None,
        format: RGBA_FORMAT,
        type_: UNSIGNED_BYTE_TYPE,
        generate_mipmaps: true,
        flip_y: true,
        unpack_alignment: 4,
    }
}

/// `Data3DTexture`: one red channel, nearest filtering, clamped in all three
/// axes, no mipmaps, no flip, rows packed tight; `FloatType` when the voxels
/// are a `Float32Array`, bytes otherwise.
pub fn data3d_defaults(float_voxels: bool) -> TextureDefaults {
    TextureDefaults {
        mag_filter: NEAREST_FILTER,
        min_filter: NEAREST_FILTER,
        wrap_s: CLAMP_TO_EDGE_WRAPPING,
        wrap_t: CLAMP_TO_EDGE_WRAPPING,
        wrap_r: Some(CLAMP_TO_EDGE_WRAPPING),
        format: RED_FORMAT,
        type_: if float_voxels {
            FLOAT_TYPE
        } else {
            UNSIGNED_BYTE_TYPE
        },
        generate_mipmaps: false,
        flip_y: false,
        unpack_alignment: 1,
    }
}

/// `needsUpdate = true` on a texture or a `Source`: the next `version`,
/// counting from 0 when there is none yet (`(version ?? 0) + 1`).
pub fn next_version(version: Option<f64>) -> f64 {
    version.unwrap_or(0.0) + 1.0
}

/// A `CubeTexture` `mapping` refracts (`CubeRefractionMapping`).
pub fn is_refraction(mapping: f64) -> bool {
    mapping == f64::from(CUBE_REFRACTION_MAPPING)
}

/// `[r, g, b, a]` from a 24-bit `0xRRGGBB`.
pub fn rgba8_from_hex(hex: u32, alpha: u8) -> [u8; 4] {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, alpha]
}

/// `[r, g, b, a]` from CSS hex, `#rgb`, `#rrggbb` or `#rrggbbaa` (the `#`
/// optional), the way the shim's `parseInt(…, 16)` read it: the longest
/// leading run of hex digits counts, and none at all is 0. An alpha pair
/// that is not hex is 0 (`NaN` as a byte).
pub fn rgba8_from_css(css: &str, alpha: u8) -> [u8; 4] {
    let h = css.strip_prefix('#').unwrap_or(css);
    let h: String = if h.chars().count() == 3 {
        h.chars().flat_map(|c| [c, c]).collect()
    } else {
        h.to_owned()
    };
    let chars: Vec<char> = h.chars().collect();
    let rgb: String = chars.iter().take(6).collect();
    let n = parse_int_hex(&rgb).unwrap_or(0) as u32;
    let a = if chars.len() >= 8 {
        let pair: String = chars[6..8].iter().collect();
        parse_int_hex(&pair).map_or(0, |a| a as u8)
    } else {
        alpha
    };
    rgba8_from_hex(n, a)
}

/// JavaScript's `parseInt(s, 16)` on at most a few digits: the leading hex
/// digits after any whitespace, `None` (`NaN`) when there are none.
fn parse_int_hex(s: &str) -> Option<u64> {
    let digits: String = s
        .trim_start()
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect();
    u64::from_str_radix(&digits, 16).ok()
}

/// What a `VideoTexture` does with this frame on the GPU path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VideoPlan {
    /// The GPU path can't take it (no streamed textures in this build, no
    /// frame yet, zero size): fall back to drawing through a canvas.
    Fallback = 0,
    /// Make a new streamed texture of this size, then copy the frame in.
    Recreate = 1,
    /// The texture fits: copy the frame into it.
    Reuse = 2,
}

/// `HTMLMediaElement.HAVE_CURRENT_DATA`: the element has a frame to draw.
pub const HAVE_CURRENT_DATA: f64 = 2.0;

/// The element has a frame to draw (`readyState >= HAVE_CURRENT_DATA`).
pub fn video_has_frame(ready_state: f64) -> bool {
    ready_state >= HAVE_CURRENT_DATA
}

/// `VideoTexture._gpuVideo`'s decision: `streamed` is whether this build
/// has GPU-streamed textures, `gpu_texture` whether the texture it holds
/// is one, `last` the size it was made at.
pub fn video_gpu_plan(
    streamed: bool,
    width: f64,
    height: f64,
    ready_state: f64,
    gpu_texture: bool,
    last: [f64; 2],
) -> VideoPlan {
    if !streamed
        || width == 0.0
        || height == 0.0
        || width.is_nan()
        || height.is_nan()
        || !video_has_frame(ready_state)
    {
        VideoPlan::Fallback
    } else if !gpu_texture || last != [width, height] {
        VideoPlan::Recreate
    } else {
        VideoPlan::Reuse
    }
}

/// Copy this frame: always without `requestVideoFrameCallback`; with it,
/// only when the callback has said a new frame arrived.
pub fn video_should_copy(frame_callbacks: bool, fresh: bool) -> bool {
    !frame_callbacks || fresh
}

/// The canvas size the fallback path draws a frame at: the video's own,
/// 1280 × 720 before it knows it (`videoWidth || 1280`).
pub fn video_canvas_size(width: f64, height: f64) -> [f64; 2] {
    let or = |v: f64, d: f64| if v == 0.0 || v.is_nan() { d } else { v };
    [or(width, 1280.0), or(height, 720.0)]
}

/// `CubeTexture._upload` runs on six images, every one there.
pub fn cube_faces_ready(present: &[u8]) -> bool {
    present.len() == 6 && present.iter().all(|&p| p != 0)
}

/// A cube's face size: the first image's `width`, else its `naturalWidth`
/// (an `<img>` not yet laid out), else 1 (`width || naturalWidth || 1`).
pub fn cube_face_size(width: f64, natural_width: f64) -> f64 {
    let some = |v: f64| v != 0.0 && !v.is_nan();
    if some(width) {
        width
    } else if some(natural_width) {
        natural_width
    } else {
        1.0
    }
}

/// Whether face `i` is taken as it is: raw RGBA `data` already at the
/// cube's size. The rest are drawn through a 2D canvas at that size.
fn cube_face_raw(has_data: &[u8], widths: &[f64], size: f64, i: usize) -> bool {
    has_data.get(i).is_some_and(|&d| d != 0) && widths.get(i) == Some(&size)
}

/// The faces taken raw (see [`cube_face_raw`]).
pub fn cube_face_raw_slots(has_data: &[u8], widths: &[f64], size: f64) -> Vec<u32> {
    (0..has_data.len())
        .filter(|&i| cube_face_raw(has_data, widths, size, i))
        .map(|i| i as u32)
        .collect()
}

/// The faces drawn through a canvas at the cube's size.
pub fn cube_face_drawn_slots(has_data: &[u8], widths: &[f64], size: f64) -> Vec<u32> {
    (0..has_data.len())
        .filter(|&i| !cube_face_raw(has_data, widths, size, i))
        .map(|i| i as u32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_colours_to_bytes() {
        assert_eq!(rgba8_from_css("#fff", 255), [255, 255, 255, 255]);
        assert_eq!(rgba8_from_css("#123456", 7), [0x12, 0x34, 0x56, 7]);
        assert_eq!(rgba8_from_css("#11223380", 255), [0x11, 0x22, 0x33, 0x80]);
        // parseInt's prefix rule: "12zz56" reads as 0x12.
        assert_eq!(rgba8_from_css("#12zz56", 255), [0, 0, 0x12, 255]);
        // Five digits are a smaller number, not a shifted one.
        assert_eq!(rgba8_from_css("#12345", 255), [0x01, 0x23, 0x45, 255]);
        assert_eq!(rgba8_from_css("#zzz", 255), [0, 0, 0, 255]);
        assert_eq!(rgba8_from_css("#112233zz", 255), [0x11, 0x22, 0x33, 0]);
        assert_eq!(rgba8_from_hex(0xff8000, 9), [255, 128, 0, 9]);
    }

    #[test]
    fn versions_count_from_zero() {
        assert_eq!(next_version(None), 1.0);
        assert_eq!(next_version(Some(4.0)), 5.0);
    }

    #[test]
    fn defaults_are_three_js() {
        let t = texture_defaults();
        assert_eq!(
            (t.mag_filter, t.min_filter, t.format, t.type_),
            (1006, 1008, 1023, 1009)
        );
        assert_eq!((t.wrap_s, t.wrap_t, t.wrap_r), (1001, 1001, None));
        let v = data3d_defaults(true);
        assert_eq!(
            (v.mag_filter, v.min_filter, v.format, v.type_),
            (1003, 1003, 1028, 1015)
        );
        assert_eq!(
            (v.wrap_r, v.generate_mipmaps, v.flip_y, v.unpack_alignment),
            (Some(1001), false, false, 1)
        );
        assert_eq!(data3d_defaults(false).type_, 1009);
        assert!(is_refraction(302.0) && !is_refraction(301.0));
    }

    #[test]
    fn video_frame_decisions() {
        use VideoPlan::*;
        assert_eq!(
            video_gpu_plan(false, 640.0, 480.0, 4.0, true, [640.0, 480.0]),
            Fallback
        );
        assert_eq!(
            video_gpu_plan(true, 0.0, 480.0, 4.0, true, [640.0, 480.0]),
            Fallback
        );
        assert_eq!(
            video_gpu_plan(true, 640.0, 480.0, 1.0, true, [640.0, 480.0]),
            Fallback
        );
        assert_eq!(
            video_gpu_plan(true, 640.0, 480.0, 2.0, false, [640.0, 480.0]),
            Recreate
        );
        assert_eq!(
            video_gpu_plan(true, 640.0, 480.0, 2.0, true, [320.0, 240.0]),
            Recreate
        );
        assert_eq!(
            video_gpu_plan(true, 640.0, 480.0, 2.0, true, [640.0, 480.0]),
            Reuse
        );
        assert!(video_should_copy(false, false));
        assert!(!video_should_copy(true, false));
        assert!(video_should_copy(true, true));
        assert_eq!(video_canvas_size(0.0, f64::NAN), [1280.0, 720.0]);
        assert_eq!(video_canvas_size(320.0, 240.0), [320.0, 240.0]);
    }

    #[test]
    fn cube_face_decisions() {
        assert!(cube_faces_ready(&[1; 6]));
        assert!(!cube_faces_ready(&[1, 1, 1, 0, 1, 1]));
        assert!(!cube_faces_ready(&[1; 5]));
        assert_eq!(cube_face_size(64.0, 32.0), 64.0);
        assert_eq!(cube_face_size(0.0, 32.0), 32.0);
        assert_eq!(cube_face_size(f64::NAN, f64::NAN), 1.0);
        // Raw data at the size, raw data at another size, an image, no width.
        let has_data = [1, 1, 0, 1];
        let widths = [64.0, 32.0, 64.0, f64::NAN];
        assert_eq!(cube_face_raw_slots(&has_data, &widths, 64.0), [0]);
        assert_eq!(cube_face_drawn_slots(&has_data, &widths, 64.0), [1, 2, 3]);
    }
}
