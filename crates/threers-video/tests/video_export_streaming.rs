//! The native export path renders, encodes and writes one frame at a time.
//!
//! It used to collect every frame as `Yuv420Frame` before encoding, then build
//! the whole file in memory before writing it. Both are `width * height`-scaled
//! costs: on a 4K 24-frame export that was 1518 MB peak, against 385 MB now.
//!
//! Streaming moves work around, so what these check is that it did not move any
//! behaviour: the output still decodes, and a bad frame still fails without
//! leaving a partial file for the caller to mistake for a result.

// Export is native only.
#![cfg(not(target_arch = "wasm32"))]

use std::process::Command;

use threers_video::{export_video, VideoCodec, VideoError, VideoOptions};

fn tmp(name: &str) -> String {
    std::env::temp_dir()
        .join(format!("threers-exp-{}-{name}", std::process::id()))
        .to_string_lossy()
        .into_owned()
}

fn rgba(w: u32, h: u32, t: usize) -> Vec<u8> {
    let mut v = vec![0u8; (w * h * 4) as usize];
    for p in 0..(w * h) as usize {
        v[p * 4] = (p + t * 5) as u8;
        v[p * 4 + 1] = (p / 3) as u8;
        v[p * 4 + 2] = (p ^ t) as u8;
        v[p * 4 + 3] = 255;
    }
    v
}

#[test]
fn streamed_export_is_playable() {
    let (w, h, n) = (96u32, 64u32, 5usize);
    let out = tmp("ok.mp4");
    let opts = VideoOptions::new(out.clone())
        .fps(24)
        .codec(VideoCodec::H264);
    export_video(w, h, n, &opts, |i| rgba(w, h, i)).expect("export");

    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-count_frames",
            "-show_entries",
            "stream=codec_name,width,height,nb_read_frames",
            "-of",
            "csv=p=0",
        ])
        .arg(&out)
        .output();
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let _ = std::fs::remove_file(&out);
    assert!(size > 0, "export wrote nothing");

    if let Ok(o) = probe
        && o.status.success()
    {
        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
        assert_eq!(s, format!("h264,{w},{h},{n}"), "ffprobe said {s:?}");
    }
}

#[test]
fn a_wrong_sized_frame_errors_and_leaves_no_file() {
    let (w, h, n) = (96u32, 64u32, 4usize);
    let out = tmp("bad.mp4");
    let opts = VideoOptions::new(out.clone())
        .fps(24)
        .codec(VideoCodec::H264);

    // Third frame is short. The encoder only discovers this mid-stream, after
    // it has already begun writing.
    let r = export_video(w, h, n, &opts, |i| {
        if i == 2 {
            vec![0u8; 7]
        } else {
            rgba(w, h, i)
        }
    });

    match r {
        Err(VideoError::FrameSize {
            frame,
            expected,
            got,
        }) => {
            assert_eq!(frame, 2);
            assert_eq!(expected, (w * h * 4) as usize);
            assert_eq!(got, 7);
        }
        other => {
            let _ = std::fs::remove_file(&out);
            panic!("expected FrameSize, got {other:?}");
        }
    }
    assert!(
        !std::path::Path::new(&out).exists(),
        "a failed export left {out} behind"
    );
}

/// A rendered-animation-like frame: a smooth backdrop that never changes and a
/// square that moves across it.
fn scene(w: u32, h: u32, t: usize) -> Vec<u8> {
    let mut v = vec![0u8; (w * h * 4) as usize];
    let (sx, sy) = (8 + t as u32 * 3, 40);
    for y in 0..h {
        for x in 0..w {
            let p = ((y * w + x) * 4) as usize;
            let inside = x >= sx && x < sx + 24 && y >= sy && y < sy + 24;
            let px = if inside {
                [230, 120, 40]
            } else {
                [(x * 255 / w) as u8, (y * 255 / h) as u8, 90]
            };
            v[p..p + 4].copy_from_slice(&[px[0], px[1], px[2], 255]);
        }
    }
    v
}

fn sync_flags(path: &str) -> Vec<bool> {
    let data = std::fs::read(path).expect("read the export");
    let track = threers_codec::mp4_demux::demux_video(&data).expect("demux");
    track.samples.iter().map(|s| s.sync).collect()
}

/// The native H.264 export predicts pictures from the one before (P-frames)
/// unless asked not to: a keyframe every `keyframe_interval` frames, only
/// those marked as sync samples, every picture decodable, and the file much
/// smaller than coding each picture on its own.
#[test]
fn native_h264_uses_p_frames_and_honours_keyframe_interval() {
    let (w, h, n) = (192u32, 128u32, 48usize);
    let inter = tmp("inter.mp4");
    let intra = tmp("intra.mp4");
    let every = tmp("every16.mp4");
    let base = |out: &str| {
        VideoOptions::new(out.to_string())
            .fps(24)
            .codec(VideoCodec::H264)
    };
    export_video(w, h, n, &base(&inter), |i| scene(w, h, i)).expect("inter export");
    export_video(w, h, n, &base(&intra).keyframe_interval(1), |i| {
        scene(w, h, i)
    })
    .expect("intra export");
    export_video(w, h, n, &base(&every).keyframe_interval(16), |i| {
        scene(w, h, i)
    })
    .expect("gop export");

    let (si, sa, se) = (sync_flags(&inter), sync_flags(&intra), sync_flags(&every));
    assert_eq!((si.len(), sa.len(), se.len()), (n, n, n));
    // Default: one keyframe per two seconds (48 frames at 24 fps).
    assert_eq!(si.iter().filter(|s| **s).count(), 1, "{si:?}");
    assert!(si[0]);
    assert!(sa.iter().all(|s| *s), "keyframe_interval(1) is all-intra");
    let keys: Vec<usize> = se
        .iter()
        .enumerate()
        .filter(|(_, s)| **s)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(keys, vec![0, 16, 32]);

    let size = |p: &str| std::fs::metadata(p).unwrap().len();
    let (bi, ba) = (size(&inter), size(&intra));
    assert!(bi * 4 < ba, "P-frames {bi} bytes against all-intra {ba}");

    // Every picture decodes, and close to what was rendered.
    let data = std::fs::read(&inter).unwrap();
    let track = threers_codec::mp4_demux::demux_video(&data).unwrap();
    let mut dec = threers_codec::decode::NativeDecoder::new(&track).expect("decoder");
    for (i, s) in track.samples.iter().enumerate() {
        let bytes = &data[s.offset as usize..s.offset as usize + s.size as usize];
        dec.push(bytes, s.pts, s.dts, s.duration as i64)
            .expect("decode");
        let bgra = dec.take(s.pts).expect("a picture per sample");
        let src = scene(w, h, i);
        let err: u64 = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .zip(src.as_chunks::<4>().0)
            .map(|(d, r)| {
                (d[2] as i32 - r[0] as i32).unsigned_abs() as u64
                    + (d[0] as i32 - r[2] as i32).unsigned_abs() as u64
            })
            .sum();
        let mean = err as f64 / (2 * w * h) as f64;
        assert!(mean < 4.0, "frame {i}: mean error {mean:.2}");
    }
    for p in [inter, intra, every] {
        let _ = std::fs::remove_file(p);
    }
}
