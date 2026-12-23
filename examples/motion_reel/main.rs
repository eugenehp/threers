//! A six-second motion-graphics reel, rendered and encoded in-process, made
//! of the timeline and its layers:
//!
//! - a drifting fractal-noise sky, a light leak in `screen` blend mode, a
//!   vignette, and iris wipes in and out (the effects library);
//! - three cards in 3D seen through an orbiting camera, one playing a video
//!   clip (encoded and decoded in-process), one with a light sweep;
//! - a ring drawing itself on (a trim), a glowing dot riding it, and an arm
//!   reaching for the dot (two-bone IK);
//! - a star with rounded, wiggling edges in fading copies (shape tools),
//!   pulsing with the music's level;
//! - a title rising letter by letter with a wave travelling through it,
//!   and a subtitle unscrambling (text animators);
//! - audio bars from the soundtrack's spectrum, and the soundtrack itself:
//!   a synthesised chord and beat, mixed with volume keys.
//!
//! ```sh
//! cargo run --release --example motion_reel --features ui,native-decode
//! cargo run --release --example motion_reel --features ui,native-decode -- --no-blur --no-webm
//! ```
//!
//! Writes `out/motion_reel.mp4` (H.264 and AAC), `out/motion_reel.webm`
//! (VP9 and Opus) and `out/motion_reel.png` (four stills). Needs a GPU: the
//! effects are shaders.
//!
//! The scene is `reel.rs`, which `crates/threers-motion-reel` also builds for
//! the browser, where `web/examples/motion-reel.html` plays it live.

mod reel;

use reel::{Reel, FPS, FRAMES, H, SECONDS, W};
use threers::captions::CaptionFont;
use threers::codec::mix::{write_mp4_with_audio, Mp4Video};
use threers::encode_png;
use threers::renderer::UiPass;
use threers::ui::shutter::{Accumulator, Shutter};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let blur = !args.iter().any(|a| a == "--no-blur");
    let webm = !args.iter().any(|a| a == "--no-webm");
    let gpu =
        threers::gpu::GpuContext::headless_blocking().expect("a GPU: the effects are shaders");
    let mut pass = UiPass::new(&gpu.device);
    pass.set_font(CaptionFont::ui());

    let mix = reel::soundtrack();
    let mut reel = Reel::new(&mut pass, &mix);
    reel.ui
        .layout(W as f32, H as f32, &mut pass.text_measure(1.0));
    let shutter = if blur {
        Shutter {
            samples: 4,
            ..Shutter::default()
        }
    } else {
        Shutter {
            samples: 1,
            ..Shutter::default()
        }
    };

    let started = std::time::Instant::now();
    let mut stills = Vec::new();
    let mut vp9: Vec<Vec<u8>> = Vec::new();
    let frames = (0..FRAMES).map(|f| {
        let mut exposure = Accumulator::new(W, H);
        for t in shutter.times(f as f32 / FPS as f32, FPS as f32) {
            reel.pose(t.max(0.0));
            reel.ui
                .layout(W as f32, H as f32, &mut pass.text_measure(1.0));
            exposure.add(&pass.render_to_rgba(
                &gpu.device,
                &gpu.queue,
                &reel.ui.scene(),
                1.0,
                (W, H),
                [0.0; 4],
            ));
        }
        let rgba = exposure.finish();
        if [24, 75, 120, 165].contains(&f) {
            stills.push(rgba.clone());
        }
        if webm {
            let mut picture = threers::codec::hevc::Yuv420Frame::from_rgba(W, H, &rgba);
            picture.alpha = None;
            vp9.push(threers::codec::vp9::encode_intra_frame(&picture).0);
        }
        rgba
    });

    std::fs::create_dir_all("out").expect("out/");
    let sound = mix.render(SECONDS);
    let file = std::fs::File::create("out/motion_reel.mp4").expect("output");
    let video = Mp4Video::H264 {
        qp: 23,
        keyframe_interval: 2 * FPS,
    };
    write_mp4_with_audio(
        std::io::BufWriter::new(file),
        W,
        H,
        FPS,
        video,
        frames,
        Some(&sound),
        160_000,
        None,
    )
    .expect("write the MP4");
    println!(
        "out/motion_reel.mp4: {FRAMES} frames, H.264 + AAC, in {:.1?}",
        started.elapsed()
    );

    if webm {
        use threers::codec::webm::{mux_webm_av, WebmAudio, WebmCodec, WebmFrame, WebmParams};
        let opus = threers::codec::opus::encoder::encode(&sound, 128_000).expect("Opus");
        let pictures: Vec<WebmFrame> = vp9
            .iter()
            .enumerate()
            .map(|(i, data)| WebmFrame {
                data,
                alpha: None,
                timecode: i as u64 * 1000 / FPS as u64,
                keyframe: true,
            })
            .collect();
        let params = WebmParams {
            width: W,
            height: H,
            codec: WebmCodec::Vp9,
            timecode_scale_ns: 1_000_000,
            frames: &pictures,
        };
        let audio = WebmAudio {
            head: &opus.head,
            channels: opus.channels,
            pre_skip: opus.pre_skip,
            packets: &opus.packets,
            padding: opus.padding,
        };
        std::fs::write(
            "out/motion_reel.webm",
            mux_webm_av(&params, Some(&audio), None),
        )
        .expect("write the WebM");
        println!("out/motion_reel.webm: VP9 + Opus");
    }

    // The stills, two by two at half size.
    let (sw, sh) = (W / 2, H / 2);
    let mut sheet = vec![0u8; (sw * 2 * sh * 2 * 4) as usize];
    for (k, still) in stills.iter().enumerate() {
        let (ox, oy) = ((k as u32 % 2) * sw, (k as u32 / 2) * sh);
        for y in 0..sh {
            for x in 0..sw {
                let from = (((y * 2) * W + x * 2) * 4) as usize;
                let to = (((oy + y) * sw * 2 + ox + x) * 4) as usize;
                sheet[to..to + 4].copy_from_slice(&still[from..from + 4]);
            }
        }
    }
    std::fs::write("out/motion_reel.png", encode_png(sw * 2, sh * 2, &sheet))
        .expect("write the stills");
    println!("out/motion_reel.png: four stills");
}
