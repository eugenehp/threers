# threers-video

Video for [threers](https://threers.dev):

- **Export** rendered frames to MP4 (H.264, HEVC), WebM (VP9, with alpha), GIF
  and APNG, with sound (AAC in MP4, Opus in WebM) and soft or burned-in captions — all
  in-process, through threers' own encoders or the platform's hardware HEVC
  encoder. Nothing to install, no ffmpeg.
- **Sequences**: render stills, a video, or both from one pass.
- **`VideoPlayer`**: video on a mesh, with its sound, decoded in pure Rust on
  every core, in hardware (VideoToolbox, NVDEC, VAAPI), or by WebCodecs in a
  browser.
- **`ScadVideo`** (`openscad` feature): `export_video` on an OpenSCAD animation.

It sits on top of `threers`, which does not depend on it.
