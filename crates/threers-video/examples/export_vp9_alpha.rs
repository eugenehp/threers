//! Headless cube → VP9 WebM with alpha (threers' own encoder, alpha as a second VP9 stream).
//!
//! ```text
//! cargo run --release --example export_vp9_alpha --features video
//! ```

include!("video_common.inc");

fn main() {
    run_export(VideoCodec::Vp9, "./out/cube.vp9_alpha.webm", true, None);
}
