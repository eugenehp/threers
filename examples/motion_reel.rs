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

use std::f32::consts::{PI, TAU};
use threers::captions::CaptionFont;
use threers::codec::mix::{write_mp4_with_audio, Mix, Mp4Video};
use threers::codec::pcm::Pcm;
use threers::easing::Easing;
use threers::encode_png;
use threers::renderer::UiPass;
use threers::ui::animation::Property;
use threers::ui::depth::Transform3d;
use threers::ui::effects;
use threers::ui::keyframes::Keyframes;
use threers::ui::layers3d::{camera_setting, Camera, Ride};
use threers::ui::media::{VideoClip, VideoLayer};
use threers::ui::path_ops::{self, PathOp, Repeater};
use threers::ui::shutter::{Accumulator, Shutter};
use threers::ui::split_text::SplitBy;
use threers::ui::text_animator::{Param, Range, Shape, TextAnimator};
use threers::ui::timeline::{Motion, Timeline};
use threers::ui::trim::Trim;
use threers::ui::{css, NodeId, Style, Ui};

const W: u32 = 1280;
const H: u32 = 720;
const FPS: u32 = 30;
const SECONDS: f32 = 6.0;
const FRAMES: u32 = (SECONDS as u32) * FPS;
/// The ring's middle and radius, window pixels.
const RING: (f32, f32, f32) = (640.0, 360.0, 230.0);

/// A style from CSS declarations.
fn css_style(declarations: &[(&str, &str)]) -> Style {
    let mut s = Style::default();
    for (name, value) in declarations {
        assert!(css::try_apply(&mut s, name, value), "{name}: {value}");
    }
    s
}

/// An absolutely placed box.
fn placed(
    ui: &mut Ui,
    parent: NodeId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    extra: &[(&str, &str)],
) -> NodeId {
    let (l, t, wd, ht) = (
        format!("{x}px"),
        format!("{y}px"),
        format!("{w}px"),
        format!("{h}px"),
    );
    let mut d: Vec<(&str, &str)> = vec![
        ("position", "absolute"),
        ("left", &l),
        ("top", &t),
        ("width", &wd),
        ("height", &ht),
    ];
    d.extend_from_slice(extra);
    ui.add_box(parent, css_style(&d))
}

fn keys(property: Property, k: &[(f32, f32, Easing)]) -> Keyframes {
    Keyframes::new().track_eased(property, k)
}

/// The soundtrack: a soft chord swelling in, a kick on every half second
/// and a tick between, fading out at the end.
fn soundtrack() -> Mix {
    let rate = 48_000;
    let n = (SECONDS * rate as f32) as usize;
    let at = |i: usize| i as f32 / rate as f32;
    let chord: Vec<f32> = (0..n)
        .map(|i| {
            let t = at(i);
            [146.83f32, 220.0, 293.66, 369.99]
                .iter()
                .enumerate()
                .map(|(k, f)| (t * f * TAU).sin() * (0.7 + 0.3 * (t * 0.9 + k as f32).sin()))
                .sum::<f32>()
                * 0.05
        })
        .collect();
    let beat: Vec<f32> = (0..n)
        .map(|i| {
            let t = at(i);
            let since = t % 0.5;
            let kick = (since * 2.0 * PI * (50.0 + 90.0 * (-since * 30.0).exp())).sin()
                * (-since * 9.0).exp()
                * 0.6;
            let tick_t = (t + 0.25) % 0.5;
            let noise = ((i as u32).wrapping_mul(2_654_435_761) >> 16) as f32 / 32768.0 - 1.0;
            kick + noise * (-tick_t * 60.0).exp() * 0.08
        })
        .collect();
    let mono = |v: Vec<f32>| Pcm {
        sample_rate: rate,
        channels: vec![v],
    };
    let mut mix = Mix::new();
    mix.add(&mono(chord), 0.0).fade_in(1.0).fade_out(1.2);
    // The beat comes in after the title, and ducks for the outro.
    mix.add(&mono(beat), 0.0)
        .volume(&[(0.0, 0.0), (1.0, 0.0), (1.5, 1.0), (5.0, 1.0), (5.8, 0.0)]);
    mix
}

/// A two-second clip made here and decoded back: colour bands sliding
/// past, for the video card.
fn clip() -> VideoClip {
    let (w, h) = (320u32, 192u32);
    let frames = (0..60).map(|f| {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let u = (x as f32 + f as f32 * 6.0) / 40.0;
                let i = ((y * w + x) * 4) as usize;
                let band = (u.floor() as i32).rem_euclid(3);
                let shade = 0.55 + 0.45 * (y as f32 / h as f32);
                let c = [
                    [255.0, 90.0, 120.0],
                    [80.0, 200.0, 255.0],
                    [255.0, 210.0, 90.0],
                ][band as usize];
                px[i] = (c[0] * shade) as u8;
                px[i + 1] = (c[1] * shade) as u8;
                px[i + 2] = (c[2] * shade) as u8;
                px[i + 3] = 255;
            }
        }
        px
    });
    let mut mp4 = std::io::Cursor::new(Vec::new());
    let video = Mp4Video::H264 {
        qp: 22,
        keyframe_interval: 30,
    };
    write_mp4_with_audio(&mut mp4, w, h, 30, video, frames, None, 0, None)
        .expect("encode the clip");
    VideoClip::decode(&mp4.into_inner(), None).expect("decode the clip")
}

struct Reel {
    ui: Ui,
    timeline: Timeline,
    video: VideoLayer,
    bars: NodeId,
    spectrum: Vec<Vec<f32>>,
    arm: (NodeId, NodeId),
    dot: NodeId,
}

impl Reel {
    fn new(pass: &mut UiPass, mix: &Mix) -> Self {
        let mut ui = Ui::new();
        let root = ui.root();
        ui.set_style(
            root,
            css_style(&[
                ("width", "1280px"),
                ("height", "720px"),
                ("background", "#05060c"),
            ]),
        );
        let mut timeline = Timeline::new();

        // Framing, outermost first: the iris wipe, then the vignette.
        let outro = placed(&mut ui, root, 0.0, 0.0, 1280.0, 720.0, &[]);
        let iris = effects::iris_wipe(0.0, [0.5, 0.5], 60.0);
        let progress = effects::arg(&iris, "progress").unwrap();
        ui.set_effect(outro, Some(iris));
        timeline.add(
            outro,
            0.0,
            keys(
                progress,
                &[
                    (0.0, 0.0, Easing::Linear),
                    (0.7, 1.0, Easing::CubicOut),
                    (5.3, 1.0, Easing::Linear),
                    (6.0, 0.0, Easing::CubicIn),
                ],
            ),
        );
        let frame = placed(
            &mut ui,
            outro,
            0.0,
            0.0,
            1280.0,
            720.0,
            &[("background", "#05060c")],
        );
        ui.set_effect(frame, Some(effects::vignette(0.7, 0.45, 0.6)));

        // The sky, and a warm light leak drifting across in screen mode.
        let sky = placed(&mut ui, frame, 0.0, 0.0, 1280.0, 720.0, &[]);
        ui.set_effect(
            sky,
            Some(effects::fractal_noise(
                220.0,
                0.08,
                [0.02, 0.03, 0.08, 1.0],
                [0.12, 0.16, 0.38, 1.0],
                0.0,
            )),
        );
        let leak = placed(
            &mut ui,
            frame,
            -200.0,
            -120.0,
            700.0,
            700.0,
            &[
                (
                    "background",
                    "radial-gradient(rgba(255,140,60,0.55), transparent 70%)",
                ),
                ("mix-blend-mode", "screen"),
            ],
        );
        timeline.add(
            leak,
            0.0,
            keys(
                Property::TranslateX,
                &[(0.0, 0.0, Easing::Linear), (6.0, 700.0, Easing::SineInOut)],
            ),
        );

        // The 3D stage: three cards at different depths, an orbiting camera.
        let stage = placed(&mut ui, frame, 0.0, 0.0, 1280.0, 720.0, &[]);
        ui.set_camera(stage, Some(Camera::default()));
        timeline.add(
            stage,
            0.0,
            keys(
                Property::Camera(camera_setting::YAW),
                &[(0.0, -0.35, Easing::Linear), (6.0, 0.35, Easing::SineInOut)],
            ),
        );
        timeline.add(
            stage,
            0.0,
            keys(
                Property::Camera(camera_setting::DOLLY),
                &[
                    (0.0, -250.0, Easing::Linear),
                    (6.0, 120.0, Easing::CubicOut),
                ],
            ),
        );
        let card = |ui: &mut Ui, x: f32, y: f32, depth: f32, background: &str| {
            let c = placed(
                ui,
                stage,
                x,
                y,
                320.0,
                192.0,
                &[
                    ("background", background),
                    ("border-radius", "18px"),
                    ("overflow", "hidden"),
                ],
            );
            ui.set_transform3d(
                c,
                Transform3d {
                    depth,
                    rotate_y: 0.25,
                    ..Transform3d::default()
                },
            );
            c
        };
        let left = card(&mut ui, 90.0, 110.0, -260.0, "#111");
        let right = card(
            &mut ui,
            870.0,
            120.0,
            -520.0,
            "linear-gradient(135deg, #3b2c85, #0f7a8a)",
        );
        let low = card(
            &mut ui,
            820.0,
            470.0,
            -180.0,
            "linear-gradient(135deg, #8a1f4f, #e0763a)",
        );
        let mut video = VideoLayer::new(
            &mut ui,
            left,
            css_style(&[("width", "320px"), ("height", "192px")]),
            clip(),
        );
        video.looped = true;
        ui.set_effect(
            right,
            Some(effects::light_sweep(0.0, 60.0, 0.5, [1.0, 1.0, 1.0, 0.5])),
        );
        let sweep = effects::arg(ui.effect(right).unwrap(), "position").unwrap();
        timeline.add(
            right,
            1.0,
            keys(
                sweep,
                &[(0.0, 0.0, Easing::Linear), (1.5, 1.0, Easing::CubicInOut)],
            ),
        );
        ui.set_effect(low, Some(effects::grain(0.12, 1.5)));
        // The cards come in after the ring.
        for (k, &c) in [left, right, low].iter().enumerate() {
            timeline.add(
                c,
                0.6 + 0.2 * k as f32,
                keys(
                    Property::Opacity,
                    &[(0.0, 0.0, Easing::Linear), (0.6, 1.0, Easing::CubicOut)],
                ),
            );
        }

        // A ring drawing itself on, a dot riding it, an arm reaching for it.
        let ring = ui.add_path(
            frame,
            css_style(&[
                ("position", "absolute"),
                ("left", "0px"),
                ("top", "0px"),
                ("width", "1280px"),
                ("height", "720px"),
                ("color", "#9cd2ff"),
            ]),
            vec![path_ops::polygon(96, RING.2, RING.0, RING.1, 0.0)],
            [0.0, 0.0, 1280.0, 720.0],
            Some(2.5),
            false,
        );
        ui.set_path_trim(
            ring,
            Trim {
                end: 0.0,
                ..Trim::default()
            },
        );
        timeline.add(
            ring,
            0.2,
            keys(
                Property::TrimEnd,
                &[(0.0, 0.0, Easing::Linear), (1.2, 1.0, Easing::CubicInOut)],
            ),
        );
        let dot = placed(
            &mut ui,
            frame,
            0.0,
            0.0,
            18.0,
            18.0,
            &[("background", "#ffffff"), ("border-radius", "9px")],
        );
        ui.set_effect(
            dot,
            Some(effects::outer_glow([0.6, 0.85, 1.0, 1.0], 14.0, 2.0)),
        );
        ui.set_ride(
            dot,
            Some(Ride {
                path: ring,
                at: 0.0,
                orient: false,
            }),
        );
        timeline.add(
            dot,
            0.0,
            keys(
                Property::RideAt,
                &[(0.0, 0.0, Easing::Linear), (6.0, 1.5, Easing::SineInOut)],
            ),
        );
        timeline.span(dot, 1.2, SECONDS);
        let bone = "linear-gradient(90deg, #c8d8ff, #7a9cff)";
        let upper = placed(
            &mut ui,
            frame,
            RING.0,
            RING.1 - 5.0,
            130.0,
            10.0,
            &[("background", bone), ("border-radius", "5px")],
        );
        let lower = placed(
            &mut ui,
            frame,
            RING.0 + 130.0,
            RING.1 - 4.0,
            120.0,
            8.0,
            &[("background", bone), ("border-radius", "4px")],
        );
        timeline.span(upper, 1.2, SECONDS);
        timeline.span(lower, 1.2, SECONDS);

        // A star: rounded, wiggling, in fading copies, pulsing with the beat.
        let star = ui.add_path(
            frame,
            css_style(&[
                ("position", "absolute"),
                ("left", "70px"),
                ("top", "470px"),
                ("width", "200px"),
                ("height", "200px"),
                ("color", "#ffd166"),
            ]),
            vec![path_ops::star(6, 80.0, 38.0, 100.0, 100.0, 0.0)],
            [0.0, 0.0, 200.0, 200.0],
            None,
            true,
        );
        ui.set_path_ops(
            star,
            vec![
                PathOp::round_corners(6.0),
                PathOp::wiggle(4.0, 0.05, 0.0, 3.0),
            ],
        );
        ui.set_repeater(
            star,
            Some(Repeater {
                copies: 5.0,
                step: [10.0, -8.0],
                rotate: 0.12,
                scale: 0.82,
                end_opacity: 0.15,
            }),
        );
        timeline.add(
            star,
            0.0,
            keys(
                Property::PathOp(1, 2),
                &[(0.0, 0.0, Easing::Linear), (6.0, 9.0, Easing::Linear)],
            ),
        );
        timeline.add(
            star,
            0.0,
            keys(
                Property::RotateZ,
                &[(0.0, 0.0, Easing::Linear), (6.0, 1.2, Easing::Linear)],
            ),
        );
        let level = mix.levels(SECONDS, FPS as f32);
        let peak = level.iter().copied().fold(1e-6f32, f32::max);
        let pulse: Vec<f32> = level.iter().map(|v| v / peak).collect();
        timeline.add(
            star,
            0.0,
            Keyframes::new().from_samples(Property::Scale, FPS as f32, &pulse, 0.9, 1.15),
        );

        // The title: letters rising in turn, then a wave of light through them.
        let mut measure = pass.text_measure(1.0);
        let title_style = css_style(&[
            ("font-size", "88px"),
            ("font-weight", "800"),
            ("color", "#f4f6ff"),
            ("letter-spacing", "2px"),
        ]);
        let title = ui.add_split_text(
            frame,
            title_style,
            "MOTION REEL",
            SplitBy::Letters,
            &mut measure,
        );
        let (tw, th) = (title.width, title.height);
        ui.update_style(title.node, |s| {
            s.position = threers::ui::Position::Absolute;
            s.left = threers::ui::Length::Px((W as f32 - tw) / 2.0);
            s.top = threers::ui::Length::Px(300.0 - th / 2.0);
        });
        ui.set_effect(title.node, Some(effects::glow(10.0, 0.9, 0.7, [0.0; 4])));
        let letters: Vec<NodeId> = title.pieces.iter().map(|p| p.0).collect();
        let fps = FPS as f32;
        timeline.motion(
            &letters,
            &Motion::parse("fade-up 60px 18f out-expo stagger 2f center @12f", fps).unwrap(),
        );
        timeline.text(
            &ui,
            &letters,
            TextAnimator::new()
                .select(
                    Range::new(0.0, 0.3)
                        .offset(Param::keys(&[
                            (2.2, -0.3, Easing::Linear),
                            (3.6, 1.0, Easing::SineInOut),
                            (4.3, -0.3, Easing::Linear),
                            (5.5, 1.0, Easing::SineInOut),
                        ]))
                        .shape(Shape::Smooth),
                )
                .position(0.0, -22.0)
                .scale(1.12)
                .fill([1.0, 0.82, 0.4, 1.0]),
        );

        // The subtitle: words unscrambling while their spacing closes.
        let sub_style = css_style(&[
            ("font-size", "26px"),
            ("color", "#aab6d6"),
            ("letter-spacing", "1px"),
        ]);
        let sub = ui.add_split_text(
            frame,
            sub_style,
            "effects shapes cameras text sound",
            SplitBy::Letters,
            &mut measure,
        );
        let (sw, sh) = (sub.width, sub.height);
        ui.update_style(sub.node, |s| {
            s.position = threers::ui::Position::Absolute;
            s.left = threers::ui::Length::Px((W as f32 - sw) / 2.0);
            s.top = threers::ui::Length::Px(372.0 - sh / 2.0);
        });
        let chars: Vec<NodeId> = sub.pieces.iter().map(|p| p.0).collect();
        timeline.motion(
            &chars,
            &Motion::parse("fade 10f out-cubic stagger 1f @1.1s", fps).unwrap(),
        );
        timeline.text(
            &ui,
            &chars,
            TextAnimator::new()
                .select(
                    Range::new(0.0, 1.0)
                        .random(4)
                        .shape(Shape::RampDown)
                        .amount(Param::keys(&[
                            (1.1, 1.0, Easing::Linear),
                            (2.6, 0.0, Easing::CubicOut),
                        ])),
                )
                .char_offset(9.0)
                .tracking(6.0),
        );

        // Audio bars along the bottom, from the soundtrack's spectrum.
        let bars = placed(&mut ui, frame, 340.0, 600.0, 600.0, 80.0, &[]);
        ui.set_effect(
            bars,
            Some(effects::audio_bars(&[0.0; 24], [0.55, 0.8, 1.0, 0.85], 6.0)),
        );
        timeline.span(bars, 1.0, SECONDS);
        let spectrum = mix.spectrum(SECONDS, fps, 24);

        drop(measure);
        Self {
            ui,
            timeline,
            video,
            bars,
            spectrum,
            arm: (upper, lower),
            dot,
        }
    }

    /// Every value at `t` seconds.
    fn pose(&mut self, t: f32) {
        let t = t.clamp(0.0, SECONDS - 1e-3);
        self.timeline.seek(&mut self.ui, t);
        self.video.seek(&mut self.ui, t);
        // The arm reaches for where the dot rides (the ring is a polygon from
        // straight up, clockwise).
        let a = self.ui.ride(self.dot).map_or(0.0, |r| r.at) * TAU;
        let at = (RING.0 + RING.2 * a.sin(), RING.1 - RING.2 * a.cos());
        let (upper, lower) = self.arm;
        self.ui.reach(upper, lower, at, (t * 0.5).sin() > 0.0);
        let frame = ((t * FPS as f32) as usize).min(self.spectrum.len() - 1);
        if let Some(mut e) = self.ui.effect(self.bars).cloned() {
            effects::set_audio_bars(&mut e, &self.spectrum[frame]);
            self.ui.set_effect(self.bars, Some(e));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let blur = !args.iter().any(|a| a == "--no-blur");
    let webm = !args.iter().any(|a| a == "--no-webm");
    let gpu =
        threers::gpu::GpuContext::headless_blocking().expect("a GPU: the effects are shaders");
    let mut pass = UiPass::new(&gpu.device);
    pass.set_font(CaptionFont::ui());

    let mix = soundtrack();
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
