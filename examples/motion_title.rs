//! A motion-graphics title card, laid out as a UI and rendered to video: a
//! glow fading up, a kicker, a title rising letter by letter, a rule
//! drawing itself out, and a subtitle arriving a word at a time.
//!
//! ```sh
//! cargo run --release --example motion_title --features ui,native-codec
//! cargo run --release --example motion_title --features ui,native-codec -- --font Inter.ttf
//! cargo run --release --example motion_title --features ui,native-codec -- --cpu --no-blur
//! ```
//!
//! Writes `out/motion_title.mp4` (4 s of 1080p at 30 fps, H.264 encoded in
//! process, with sound: `--audio` names a file, or a quiet chord plays) and
//! a PNG of a few of its frames. The face is the system's UI
//! face unless `--font` names a TrueType or OpenType file; a variable one
//! gives every weight. Frames are painted on the GPU (the UI pass), or on
//! the CPU with `--cpu` or where there is no GPU, and encoded as they are
//! drawn, so only one is in memory at a time. Each frame is the average of
//! eight moments over half a frame (a 180° shutter): motion blur, which
//! `--no-blur` leaves out.
//!
//! Every element is a box styled in CSS terms. The motion is data: lines
//! such as `fade-up 70px 20f out-expo stagger 1f` on a [`Timeline`], which
//! sets every value for any frame asked for, plus keyframes for the title's
//! slow growth and the rule drawing itself out (a stretch along one axis,
//! `Transform3d::scale_x`). The letters and words are
//! pieces of one line ([`Ui::add_split_text`]), each placed where the whole
//! line's shaping puts it, so kerning and tracking survive the split.

use std::path::PathBuf;
use threers::captions::CaptionFont;
use threers::codec::mix::{write_mp4_with_audio, Mix, Mp4Video};
use threers::codec::pcm::Pcm;
use threers::easing::Easing;
use threers::encode_png;
use threers::overlay::Overlay;
use threers::ui::animation::Property;
use threers::ui::depth::Transform3d;
use threers::ui::keyframes::Keyframes;
use threers::ui::shutter::{Accumulator, Shutter};
use threers::ui::split_text::SplitBy;
use threers::ui::timeline::{Motion, Timeline};
use threers::ui::{css, style, NodeId, OverlayPainter, Style, Ui};

/// A soft A minor chord, `seconds` long, each note swelling slowly.
fn chord(seconds: f32) -> Pcm {
    let rate = 48_000;
    let n = (seconds * rate as f32) as usize;
    let notes = [220.0f32, 261.63, 329.63, 440.0];
    let at = |i: usize| {
        let t = i as f32 / rate as f32;
        notes
            .iter()
            .enumerate()
            .map(|(k, f)| {
                let swell = 0.6 + 0.4 * (t * 0.8 + k as f32).sin();
                (t * f * std::f32::consts::TAU).sin() * swell
            })
            .sum::<f32>()
            * 0.06
    };
    Pcm {
        sample_rate: rate,
        channels: vec![(0..n).map(at).collect()],
    }
}

const W: u32 = 1920;
const H: u32 = 1080;
const FPS: u32 = 30;
const FRAMES: u32 = 4 * FPS;

/// A style from CSS declarations, as a stylesheet would give it.
fn css_style(declarations: &[(&str, &str)]) -> Style {
    let mut s = Style::default();
    for (name, value) in declarations {
        assert!(css::try_apply(&mut s, name, value), "{name}: {value}");
    }
    s
}

/// A box `w` by `h` centred on `(cx, cy)`, filled with `background`.
fn centred_box(ui: &mut Ui, cx: f32, cy: f32, w: f32, h: f32, background: &str) -> NodeId {
    let root = ui.root();
    let (left, top, width, height) = (
        format!("{}px", cx - w / 2.0),
        format!("{}px", cy - h / 2.0),
        format!("{w}px"),
        format!("{h}px"),
    );
    ui.add_box(
        root,
        css_style(&[
            ("position", "absolute"),
            ("left", &left),
            ("top", &top),
            ("width", &width),
            ("height", &height),
            ("background", background),
        ]),
    )
}

/// A line of text split by `by`, centred across the frame on `cy`.
fn centred_line(
    ui: &mut Ui,
    measure: &mut OverlayPainter,
    text: &str,
    cy: f32,
    style: Style,
    by: SplitBy,
) -> (NodeId, Vec<NodeId>) {
    let root = ui.root();
    let line = ui.add_split_text(root, style, text, by, measure);
    let (left, top) = ((W as f32 - line.width) / 2.0, cy - line.height / 2.0);
    ui.update_style(line.node, |s| {
        s.position = threers::ui::Position::Absolute;
        s.left = threers::ui::Length::Px(left);
        s.top = threers::ui::Length::Px(top);
    });
    (
        line.node,
        line.pieces.into_iter().map(|(id, _)| id).collect(),
    )
}

struct Card {
    ui: Ui,
    timeline: Timeline,
}

impl Card {
    fn new(measure: &mut OverlayPainter) -> Self {
        let mut ui = Ui::new();
        let root = ui.root();
        ui.set_style(
            root,
            style! { width: 1920px; height: 1080px; background: #09090b; },
        );
        // A wide soft glow behind the title: a radial fade to transparent,
        // squashed into an ellipse.
        let glow = centred_box(
            &mut ui,
            960.0,
            700.0,
            2000.0,
            2000.0,
            "radial-gradient(#16294a, transparent 71%)",
        );
        let kicker = centred_line(
            &mut ui,
            measure,
            "THREERS",
            370.0,
            css_style(&[
                ("font-size", "34px"),
                ("font-weight", "600"),
                ("letter-spacing", "20px"),
                ("color", "#a9cdf2"),
            ]),
            SplitBy::Words,
        )
        .0;
        let (title, letters) = centred_line(
            &mut ui,
            measure,
            "Launch Week",
            580.0,
            css_style(&[
                ("font-size", "184px"),
                ("font-weight", "700"),
                ("letter-spacing", "-3.7px"),
                ("color", "#f1f5ff"),
            ]),
            SplitBy::Letters,
        );
        // A hairline rule, brightest in the middle, over a faint flat glow.
        let rule_glow = centred_box(
            &mut ui,
            960.0,
            690.0,
            900.0,
            900.0,
            "radial-gradient(rgba(127,178,232,0.3), transparent 71%)",
        );
        let rule = centred_box(
            &mut ui,
            960.0,
            690.0,
            1200.0,
            3.0,
            "linear-gradient(90deg, rgba(207,230,255,0), #eaf5ff, rgba(207,230,255,0))",
        );
        let (_, words) = centred_line(
            &mut ui,
            measure,
            "Five days. Five releases.",
            790.0,
            css_style(&[("font-size", "44px"), ("color", "#aeb7c8")]),
            SplitBy::Words,
        );
        // What does not move: the glows' squash.
        let squashed = |y| Transform3d {
            scale_y: y,
            ..Transform3d::default()
        };
        ui.set_transform3d(glow, squashed(0.62));
        ui.set_transform3d(rule_glow, squashed(0.09));

        // What does, as data.
        let fps = FPS as f32;
        let motion = |line: &str| Motion::parse(line, fps).expect(line);
        let frames = |n: f32| n / fps;
        let mut timeline = Timeline::new();
        timeline
            .motion(&[glow], &motion("fade 40f out-cubic"))
            .motion(&[kicker], &motion("fade 20f out-cubic @10f"))
            .motion(&letters, &motion("fade-up 70px 20f out-expo stagger 1f"))
            .motion(&[rule, rule_glow], &motion("fade 30f out-cubic @10f"))
            .motion(&words, &motion("fade-up 24px 16f out-expo stagger 3f @38f"));
        // The title grows by 2% over the whole card; the rule draws itself
        // out from 60% to its full width.
        let grow = Keyframes::new().track_eased(
            Property::Scale,
            &[
                (0.0, 1.0, Easing::Linear),
                (frames(FRAMES as f32), 1.02, Easing::Linear),
            ],
        );
        timeline.add(title, 0.0, grow);
        let draw_out = Keyframes::new().track_eased(
            Property::ScaleX,
            &[
                (0.0, 0.6, Easing::Linear),
                (frames(60.0), 1.0, Easing::SineInOut),
            ],
        );
        timeline.add(rule, frames(10.0), draw_out.clone());
        timeline.add(rule_glow, frames(10.0), draw_out);
        Self { ui, timeline }
    }

    /// Every animated value `seconds` in.
    fn pose(&mut self, seconds: f32) {
        self.timeline.seek(&mut self.ui, seconds);
    }
}

/// Where the frames are painted: on the GPU by the UI pass, or on the CPU
/// into an overlay.
enum Painter {
    Gpu(threers::gpu::GpuContext, Box<threers::renderer::UiPass>),
    Cpu(Box<Overlay>),
}

impl Painter {
    fn new(cpu: bool, font: CaptionFont) -> Self {
        if !cpu {
            match threers::gpu::GpuContext::headless_blocking() {
                Ok(gpu) => {
                    let mut pass = Box::new(threers::renderer::UiPass::new(&gpu.device));
                    pass.set_font(font);
                    return Painter::Gpu(gpu, pass);
                }
                Err(e) => eprintln!("no GPU ({e}): painting on the CPU"),
            }
        }
        let mut overlay = Overlay::new(W, H);
        overlay.set_font(font);
        Painter::Cpu(Box::new(overlay))
    }

    /// Text measured as this painter draws it.
    fn measure(&mut self) -> OverlayPainter<'_> {
        match self {
            Painter::Gpu(_, pass) => pass.text_measure(1.0),
            Painter::Cpu(overlay) => OverlayPainter::new(overlay),
        }
    }

    /// `ui` laid out and painted: RGBA8, sRGB.
    fn frame(&mut self, ui: &mut Ui) -> Vec<u8> {
        ui.layout(W as f32, H as f32, &mut self.measure());
        match self {
            Painter::Gpu(gpu, pass) => {
                pass.render_to_rgba(&gpu.device, &gpu.queue, &ui.scene(), 1.0, (W, H), [0.0; 4])
            }
            Painter::Cpu(overlay) => {
                overlay.clear();
                ui.paint(&mut OverlayPainter::new(overlay));
                overlay.pixels().to_vec()
            }
        }
    }
}

fn main() {
    let mut font_path = None;
    let mut out = PathBuf::from("out/motion_title.mp4");
    let mut cpu = false;
    let mut shutter = Shutter::default();
    let mut audio_path = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--font" => font_path = Some(args.next().expect("--font needs a path")),
            "--out" => out = PathBuf::from(args.next().expect("--out needs a path")),
            "--cpu" => cpu = true,
            "--no-blur" => shutter.samples = 1,
            "--audio" => audio_path = Some(args.next().expect("--audio needs a path")),
            other => panic!("unknown argument {other}"),
        }
    }
    let font = match &font_path {
        Some(path) => {
            let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
            CaptionFont::from_ttf_bytes(&bytes).unwrap_or_else(|e| panic!("{path}: {e:?}"))
        }
        None => CaptionFont::ui(),
    };
    let mut painter = Painter::new(cpu, font);
    let mut card = Card::new(&mut painter.measure());

    // Frames are drawn as the encoder asks for them and dropped once
    // encoded: one frame in memory at a time, not the whole clip.
    let started = std::time::Instant::now();
    let mut painting = std::time::Duration::ZERO;
    let mut stills = Vec::new();
    let frames = (0..FRAMES).map(|frame| {
        let t = std::time::Instant::now();
        // The moments the shutter is open, averaged: what moves smears.
        let mut exposure = Accumulator::new(W, H);
        for t in shutter.times(frame as f32 / FPS as f32, FPS as f32) {
            card.pose(t.max(0.0));
            exposure.add(&painter.frame(&mut card.ui));
        }
        let rgba = exposure.finish();
        painting += t.elapsed();
        if [6, 24, 60, FRAMES - 1].contains(&frame) {
            stills.push(rgba.clone());
        }
        rgba
    });
    // The sound: the file given, or a quiet chord, laid under the card and
    // fading out with it.
    let seconds = FRAMES as f32 / FPS as f32;
    let mut mix = Mix::new();
    match &audio_path {
        Some(path) => {
            let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
            let pcm =
                threers::codec::audio_file::read(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
            mix.add(&pcm, 0.0).fade_out(1.0);
        }
        None => {
            mix.add(&chord(seconds), 0.0).fade_in(0.3).fade_out(1.5);
        }
    }
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).expect("output directory");
    }
    let file = std::fs::File::create(&out).expect("output file");
    write_mp4_with_audio(
        std::io::BufWriter::new(file),
        W,
        H,
        FPS,
        // P-frames: a keyframe every two seconds.
        Mp4Video::H264 {
            qp: 26,
            keyframe_interval: 2 * FPS,
        },
        frames,
        Some(&mix.render(seconds)),
        160_000,
        None,
    )
    .expect("write video");
    let total = started.elapsed();
    let size = std::fs::metadata(&out).map_or(0, |m| m.len());

    // The stills side by side at half size, for a look without a player.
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
    let sheet_path = out.with_extension("png");
    std::fs::write(&sheet_path, encode_png(sw * 2, sh * 2, &sheet)).expect("write stills");
    println!(
        "{}: {} frames painted on the {} in {:.1?}, encoded with them in {:.1?} ({} KB); stills in {}",
        out.display(),
        FRAMES,
        if matches!(painter, Painter::Gpu(..)) { "GPU" } else { "CPU" },
        painting,
        total,
        size / 1024,
        sheet_path.display()
    );
}
