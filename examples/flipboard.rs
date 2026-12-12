//! Split-flap board: every character is a drum of flaps that steps through
//! the alphabet until it reaches the letter it was sent. Each step drops the
//! top half of the old flap forward on its hinge and lands the bottom half of
//! the next one; the cells start a little apart, so a new page ripples across
//! the board.
//!
//! ```text
//! cargo run --release --example flipboard
//! cargo run --release --example flipboard -- --page "Hello world" --page "Second page|[r]two lines" --align center --valign middle
//! cargo run --release --example flipboard -- --file messages.txt --rows 4 --cols 16
//! cargo run --release --example flipboard -- --page "Hello" --still out/flipboard.png
//! cargo run --release --example flipboard --features gif -- --video out/flipboard.gif
//! cargo run --release --example flipboard --features native-codec -- --video out/flipboard.mp4
//! cargo run --release --example flipboard --features usd -- --usdz out/flipboard.usdz
//! cargo run --release --example flipboard --features font -- --font "/System/Library/Fonts/Supplemental/Arial Narrow Bold.ttf" --style amber
//! ```
//!
//! Text: each `--page` is one page, and each blank-line-separated paragraph
//! of `--file` another. `|` or a newline breaks a line (so a trailing `|`
//! leaves a blank row without ending the page); longer lines wrap at
//! word boundaries, and a page with more lines than the board has rows
//! continues on the next. A line that fits is kept as typed, spaces and all,
//! so columns can be lined up by hand; `--align` and `--valign` place the
//! lines instead, and a line starting `[l]`, `[c]` or `[r]` picks its own
//! alignment. Lowercase is shown as capitals, and characters the drums don't
//! carry as blanks.
//!
//! Drawing: every glyph half is a tile in one atlas texture, so the board is
//! one material and two meshes — the fixed halves and the moving flaps —
//! whose quads are rewritten only where a drum changed: three draws with the
//! housing, however many drums. The glyphs are the built-in dot font or a
//! TrueType font (`--font`, the `font` feature), rasterised a share per core.
//!
//! Export: `--still <png> [seconds]` renders one frame (by default the first
//! page once every drum has stopped); `--video <gif|mp4|webm|apng>` records
//! one pass through the pages, or `--seconds`, encoding on another thread
//! while the GPU renders; `--usdz` writes the animation for Quick Look and
//! RealityKit. Both send each page once and hold the last for `--pause`
//! more seconds before the clip ends; `--seamless` starts them on the last
//! page, so a player that loops them flips straight on to the first. In the window, `S` saves the frame on screen to `out/`.
//!
//! A browser version of the same board, with the same exports, is
//! `web/examples/flipboard.html`.

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Arc;
use std::time::Instant;

use threers::cameras::Camera;
#[cfg(feature = "usd")]
use threers::loaders::usd::{Specifier, UsdPrim, UsdProperty, UsdValue};
use threers::prelude::*;
use threers::renderer::WindowRenderer;

use winit::event::{ElementState, Event, WindowEvent};
use winit::keyboard::Key;

const CELL_W: f32 = 0.6;
const CELL_H: f32 = 0.9;
const PITCH_X: f32 = 0.66;
const PITCH_Y: f32 = 1.0;
/// The housing's margin around the drums.
const MARGIN: f32 = 0.25;
/// The slit between the two halves of a flap.
const SPLIT: f32 = 0.012;
/// One flap's fall, in seconds.
const STEP: f32 = 0.085;
/// When the first page is sent.
const FIRST_PAGE_AT: f32 = 0.4;

/// The order of the flaps on every drum.
const CHARSET: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.:-/'>,!?&+()#%=*\"<@$";

const DEFAULT_PAGES: [&str; 3] = [
    "DEPARTURES       12:40\n\
     \n\
     12:45 LISBON      A12\n\
     12:55 OSLO        B04\n\
     13:05 NAIROBI     C21\n\
     13:20 MONTREAL    A07",
    "DEPARTURES       12:41\n\
     \n\
     13:35 KYOTO       D02\n\
     13:50 VALPARAISO  B18\n\
     14:10 REYKJAVIK   C09\n\
     14:25 ZANZIBAR    A15",
    "\n[c]MIND THE GAP\n\n[c]ALL FLIGHTS ON TIME\n\n[c]HAVE A GOOD TRIP >>",
];

const USAGE: &str = "\
flipboard [options]

text
  --page <text>        a page; repeat for more. '|' breaks a line
  --file <path>        pages from a file, separated by blank lines
  --rows <n>           board rows (default 6)
  --cols <n>           board columns (default 22)
  --align <how>        left, center or right (default left: as typed);
                       a line starting [l], [c] or [r] picks its own
  --valign <how>       top, middle or bottom (default top)
  --center             the same as --align center --valign middle
  --hold <seconds>     how long each page stays up (default 9)

look
  --style <name>       classic, black, white, inverse, silver, amber, navy,
                       red or green: flaps, letters and frame (default
                       classic)
  --speed <x>          how fast the flaps fall (default 1)
  --motion <how>       the whole board: still, float (drifts and rocks),
                       breathe (swells and settles) or sway (default still);
                       exports fit it to the clip so loops close
  --amount <x>         how much it moves (default 1)
  --font <path[#i]>    a TrueType font instead of the dot font; #i picks a
                       face in a .ttc; sf, sf-rounded, sf-mono and
                       sf-compact name macOS's SF faces, at their regular
                       weight (--features font)

export
  --still <png> [s]    one frame at s seconds (default: first page settled)
  --video <path>       .gif (--features gif), .mp4 / .webm / .apng
                       (--features native-codec)
  --seconds <s>        video length (default: one pass through the pages)
  --fps <n>            video frame rate (default 30, GIF 15)
  --size <WxH>         output size (default from the board's shape)
  --usdz <path>        the animation as a .usdz for Quick Look and
                       RealityKit, one pass or --seconds (--features usd)
  --pause <s>          videos and .usdz hold the last page this much longer
                       before they end and a player loops (default 3)
  --seamless           videos and .usdz start on the last page, so a loop
                       flips straight on to the first

In the window, S saves the frame on screen to out/.";

struct Options {
    pages: Vec<String>,
    rows: usize,
    cols: usize,
    align: Align,
    valign: VAlign,
    hold: f32,
    pause: f32,
    seamless: bool,
    motion: Motion,
    amount: f32,
    still: Option<(String, Option<f32>)>,
    video: Option<String>,
    seconds: Option<f32>,
    fps: Option<u32>,
    size: Option<(u32, u32)>,
    theme: String,
    speed: f32,
    font: Option<String>,
    usdz: Option<String>,
}

fn parse_args() -> Result<Options, String> {
    let mut o = Options {
        pages: Vec::new(),
        rows: 6,
        cols: 22,
        align: Align::Left,
        valign: VAlign::Top,
        hold: 9.0,
        pause: 3.0,
        seamless: false,
        motion: Motion::Still,
        amount: 1.0,
        still: None,
        video: None,
        seconds: None,
        fps: None,
        size: None,
        theme: STYLES[0].name.into(),
        speed: 1.0,
        font: None,
        usdz: None,
    };
    let mut args = std::env::args().skip(1).peekable();
    fn value<T: std::str::FromStr>(flag: &str, v: Option<String>) -> Result<T, String> {
        let v = v.ok_or(format!("{flag} needs a value"))?;
        v.parse().map_err(|_| format!("{flag}: can't read {v:?}"))
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--page" => o.pages.push(value("--page", args.next())?),
            "--file" => {
                let path: String = value("--file", args.next())?;
                let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
                o.pages.extend(paragraphs(&text));
            }
            "--rows" => o.rows = value("--rows", args.next())?,
            "--cols" => o.cols = value("--cols", args.next())?,
            "--align" => o.align = Align::parse(&value::<String>("--align", args.next())?)?,
            "--valign" => o.valign = VAlign::parse(&value::<String>("--valign", args.next())?)?,
            "--center" | "--centre" => (o.align, o.valign) = (Align::Center, VAlign::Middle),
            "--pause" => o.pause = value("--pause", args.next())?,
            "--seamless" => o.seamless = true,
            "--motion" => o.motion = Motion::parse(&value::<String>("--motion", args.next())?)?,
            "--amount" => o.amount = value("--amount", args.next())?,
            "--hold" => o.hold = value("--hold", args.next())?,
            "--still" => {
                let path = value("--still", args.next())?;
                // An optional time straight after the path.
                let at = match args.peek().map(|s| s.parse::<f32>()) {
                    Some(Ok(t)) => {
                        args.next();
                        Some(t)
                    }
                    _ => None,
                };
                o.still = Some((path, at));
            }
            "--video" => o.video = Some(value("--video", args.next())?),
            "--seconds" => o.seconds = Some(value("--seconds", args.next())?),
            "--fps" => o.fps = Some(value("--fps", args.next())?),
            "--size" => {
                let v: String = value("--size", args.next())?;
                let (w, h) = v.split_once(['x', 'X']).ok_or("--size wants WxH")?;
                let (w, h) = (w.parse(), h.parse());
                o.size = Some((
                    w.map_err(|_| "--size wants WxH")?,
                    h.map_err(|_| "--size wants WxH")?,
                ));
            }
            "--style" | "--theme" => o.theme = value("--style", args.next())?,
            "--speed" => o.speed = value("--speed", args.next())?,
            "--font" => o.font = Some(value("--font", args.next())?),
            "--usdz" => o.usdz = Some(value("--usdz", args.next())?),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other:?}\n\n{USAGE}")),
        }
    }
    if o.rows == 0 || o.cols == 0 {
        return Err("--rows and --cols must be at least 1".into());
    }
    if o.hold.is_nan() || o.hold <= 0.0 {
        return Err("--hold must be positive".into());
    }
    if o.amount.is_nan() || o.amount < 0.0 {
        return Err("--amount can't be negative".into());
    }
    if o.pause.is_nan() || o.pause < 0.0 {
        return Err("--pause can't be negative".into());
    }
    if o.speed.is_nan() || o.speed <= 0.0 {
        return Err("--speed must be positive".into());
    }
    if !STYLES.iter().any(|s| s.name == o.theme) {
        let names: Vec<_> = STYLES.iter().map(|s| s.name).collect();
        return Err(format!("--style: one of {}", names.join(", ")));
    }
    if o.pages.is_empty() {
        o.pages = DEFAULT_PAGES.iter().map(|s| s.to_string()).collect();
    }
    Ok(o)
}

/// Blank-line-separated paragraphs, each keeping its own line breaks.
fn paragraphs(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !page.is_empty() {
                pages.push(std::mem::take(&mut page).join("\n"));
            }
        } else {
            page.push(line.trim_end());
        }
    }
    if !page.is_empty() {
        pages.push(page.join("\n"));
    }
    pages
}

/// What a drum shows for `c`: capitals for lowercase, the plain forms of
/// typographic quotes and dashes, and a blank for anything it doesn't carry.
fn drum_char(c: char) -> char {
    let c = match c {
        '‘' | '’' | '`' => '\'',
        '“' | '”' => '"',
        '–' | '—' => '-',
        '…' => '.',
        c => c.to_ascii_uppercase(),
    };
    if CHARSET.contains(c) {
        c
    } else {
        ' '
    }
}

/// Where a line sits across the board.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Align {
    /// As typed, spaces and all.
    Left,
    Center,
    Right,
}

impl Align {
    fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "l" | "left" => Ok(Self::Left),
            "c" | "center" | "centre" => Ok(Self::Center),
            "r" | "right" => Ok(Self::Right),
            _ => Err(format!("--align: left, center or right, not {s:?}")),
        }
    }

    /// A line's own alignment from a leading `[l]`, `[c]` or `[r]` (or the
    /// word), and the line without it.
    fn marked(line: &str) -> Option<(Self, &str)> {
        let rest = line.strip_prefix('[')?;
        let (word, rest) = rest.split_once(']')?;
        Some((Self::parse(word).ok()?, rest))
    }
}

/// Where the lines sit on the board.
#[derive(Clone, Copy, PartialEq, Debug)]
enum VAlign {
    Top,
    Middle,
    Bottom,
}

impl VAlign {
    fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "top" => Ok(Self::Top),
            "middle" | "center" | "centre" => Ok(Self::Middle),
            "bottom" => Ok(Self::Bottom),
            _ => Err(format!("--valign: top, middle or bottom, not {s:?}")),
        }
    }
}

/// Lays text out on boards of `rows` × `cols`: one or more board pages per
/// text page, each exactly `rows` lines of at most `cols` characters, each
/// line placed across by `align` or its own mark and the lines placed on
/// the page by `valign`.
fn layout(
    pages: &[String],
    rows: usize,
    cols: usize,
    align: Align,
    valign: VAlign,
) -> Vec<Vec<String>> {
    let mut boards = Vec::new();
    for page in pages {
        let mut lines: Vec<(String, Align)> = Vec::new();
        for hard in page.split(['\n', '|']) {
            let (how, hard) = Align::marked(hard).unwrap_or((align, hard));
            let hard: String = hard.chars().map(drum_char).collect();
            let hard = hard.trim_end();
            if hard.chars().count() <= cols {
                lines.push((hard.to_string(), how));
                continue;
            }
            // Wrap at spaces; a word longer than the board is cut.
            let mut line = String::new();
            for word in hard.split_whitespace() {
                let mut word: Vec<char> = word.chars().collect();
                loop {
                    let used = line.chars().count();
                    let gap = usize::from(used > 0);
                    if used + gap + word.len() <= cols {
                        if gap == 1 {
                            line.push(' ');
                        }
                        line.extend(word.drain(..));
                        break;
                    }
                    if used > 0 {
                        lines.push((std::mem::take(&mut line), how));
                    } else {
                        lines.push((word.drain(..cols).collect(), how));
                    }
                }
            }
            if !line.is_empty() {
                lines.push((line, how));
            }
        }
        while lines.len() > 1 && lines.last().is_some_and(|l| l.0.is_empty()) {
            lines.pop();
        }
        for chunk in lines.chunks(rows) {
            let mut board: Vec<String> = chunk
                .iter()
                .map(|(line, how)| {
                    let t = line.trim();
                    let room = cols - t.chars().count();
                    match how {
                        Align::Left => line.clone(),
                        Align::Center => format!("{}{t}", " ".repeat(room / 2)),
                        Align::Right => format!("{}{t}", " ".repeat(room)),
                    }
                })
                .collect();
            let room = rows - board.len();
            let above = match valign {
                VAlign::Top => 0,
                VAlign::Middle => room / 2,
                VAlign::Bottom => room,
            };
            board.splice(0..0, std::iter::repeat_n(String::new(), above));
            board.resize(rows, String::new());
            boards.push(board);
        }
    }
    boards
}

/// 5×7 dot patterns, one byte a row with the leftmost dot in bit 4, in
/// [`CHARSET`] order.
#[rustfmt::skip]
const FONT: [[u8; 7]; 58] = [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], // space
    [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // A
    [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E], // B
    [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E], // C
    [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E], // D
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F], // E
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10], // F
    [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F], // G
    [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11], // H
    [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E], // I
    [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C], // J
    [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11], // K
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F], // L
    [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11], // M
    [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11], // N
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // O
    [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10], // P
    [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D], // Q
    [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11], // R
    [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E], // S
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04], // T
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E], // U
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04], // V
    [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A], // W
    [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11], // X
    [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04], // Y
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F], // Z
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], // 0
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], // 1
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F], // 2
    [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E], // 3
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], // 4
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E], // 5
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], // 6
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], // 7
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E], // 8
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], // 9
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C], // .
    [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00], // :
    [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00], // -
    [0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x00], // /
    [0x0C, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00], // '
    [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08], // >
    [0x00, 0x00, 0x00, 0x00, 0x0C, 0x04, 0x08], // ,
    [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04], // !
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04], // ?
    [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D], // &
    [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00], // +
    [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02], // (
    [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08], // )
    [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A], // #
    [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03], // %
    [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00], // =
    [0x00, 0x04, 0x15, 0x0E, 0x15, 0x04, 0x00], // *
    [0x0A, 0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00], // "
    [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02], // <
    [0x0E, 0x11, 0x01, 0x0D, 0x15, 0x15, 0x0E], // @
    [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04], // $
];

const TEX_W: usize = 96;
const TEX_H: usize = 144;
/// One half of a glyph: the atlas's tile, without its gutter.
const HALF_H: usize = TEX_H / 2;
/// Texels of repeated edge around each tile, so mipmaps don't bleed in the
/// neighbours.
const PAD: usize = 4;
const TILE_W: usize = TEX_W + 2 * PAD;
const TILE_H: usize = HALF_H + 2 * PAD;
const ATLAS_COLS: usize = 12;

/// A look for the board: the flaps' colour and the letters' (sRGB 0–255),
/// and the frame's colour, metalness and roughness.
struct Style {
    name: &'static str,
    flap: [f32; 3],
    ink: [f32; 3],
    frame: u32,
    metalness: f32,
    roughness: f32,
}

/// The styles, the first the default. Kept in step with the web page's.
#[rustfmt::skip]
const STYLES: [Style; 9] = [
    Style { name: "classic", flap: [30.0, 30.0, 33.0], ink: [240.0, 236.0, 224.0], frame: 0x0b0b0d, metalness: 0.0, roughness: 0.8 },
    Style { name: "black", flap: [16.0, 16.0, 18.0], ink: [250.0, 250.0, 248.0], frame: 0x060607, metalness: 0.1, roughness: 0.3 },
    Style { name: "white", flap: [234.0, 232.0, 226.0], ink: [22.0, 22.0, 26.0], frame: 0xcfccc5, metalness: 0.0, roughness: 0.5 },
    Style { name: "inverse", flap: [232.0, 229.0, 220.0], ink: [26.0, 26.0, 30.0], frame: 0x0b0b0d, metalness: 0.0, roughness: 0.8 },
    Style { name: "amber", flap: [24.0, 22.0, 20.0], ink: [255.0, 176.0, 40.0], frame: 0x0b0b0d, metalness: 0.0, roughness: 0.8 },
    Style { name: "navy", flap: [26.0, 34.0, 52.0], ink: [250.0, 212.0, 70.0], frame: 0x10182a, metalness: 0.0, roughness: 0.7 },
    Style { name: "silver", flap: [38.0, 40.0, 44.0], ink: [236.0, 236.0, 234.0], frame: 0xb4b8be, metalness: 1.0, roughness: 0.32 },
    Style { name: "red", flap: [168.0, 26.0, 30.0], ink: [250.0, 244.0, 236.0], frame: 0x1c0a0b, metalness: 0.0, roughness: 0.7 },
    Style { name: "green", flap: [14.0, 88.0, 58.0], ink: [246.0, 244.0, 236.0], frame: 0x0a1f16, metalness: 0.0, roughness: 0.7 },
];

impl Style {
    fn named(name: &str) -> &'static Style {
        STYLES.iter().find(|s| s.name == name).unwrap_or(&STYLES[0])
    }

    /// The frame's material.
    fn frame_material(&self) -> Material {
        StandardMaterial::new(Color::from_hex(self.frame))
            .with_roughness(self.roughness)
            .with_metalness(self.metalness)
            .into()
    }

    /// One texel of a flap half as a printed plastic card: grain, slightly
    /// worn ink, a curved card darkening towards its rims and sides, the
    /// shadow the other half casts at the slit, and rounded corners that
    /// show the frame's shadowed slot behind. `x`, `y` are in the glyph (y
    /// down), `seed` picks the tile's own grain; sRGB 0–255 out.
    fn flap_texel(&self, cover: f32, x: usize, y: usize, seed: u32) -> [u8; 3] {
        let half = usize::from(y >= HALF_H);
        let ly = (y - half * HALF_H) as f32 + 0.5;
        let (fx, hh, w) = (x as f32 + 0.5, HALF_H as f32, TEX_W as f32);
        let (xi, yi) = (x as u32, y as u32);
        let wear = 1.0 - 0.18 * hash(xi >> 1, yi >> 1, seed + 2000).powi(2);
        let c = cover * wear;
        let rim = 1.0 - 0.25 * (((y as f32 + 0.5) / TEX_H as f32 - 0.5).abs() * 2.0).powi(4);
        let side = 1.0 - 0.1 * ((fx / w - 0.5).abs() * 2.0).powi(8);
        let to_slit = if half == 0 { hh - ly } else { ly };
        let slit = 1.0 - if half == 0 { 0.18 } else { 0.4 } * (-to_slit / 3.0).exp();
        let grain =
            1.0 + 0.06 * (hash(xi, yi, seed) - 0.5) + 0.03 * (hash(0, yi, seed + 1000) - 0.5);
        let shade = rim * side * slit * grain;
        // Corners: round at the flap's outer edge, barely at the slit.
        let near_top = ly < hh / 2.0;
        let r = if near_top == (half == 0) { 7.0 } else { 3.0 };
        let (rx, ry) = (r - fx.min(w - fx), r - ly.min(hh - ly));
        let inside = if rx > 0.0 && ry > 0.0 {
            (r - rx.hypot(ry) + 0.5).clamp(0.0, 1.0)
        } else {
            1.0
        };
        std::array::from_fn(|k| {
            let frame = ((self.frame >> (16 - 8 * k)) & 255) as f32;
            let card = (self.flap[k] + (self.ink[k] - self.flap[k]) * c) * shade;
            (card * inside + frame * 0.45 * (1.0 - inside)).min(255.0) as u8
        })
    }
}

/// A deterministic hash of three integers to [0, 1); the same as the web
/// page's, so both paint the same grain.
fn hash(x: u32, y: u32, s: u32) -> f32 {
    let mut h =
        x.wrapping_mul(0x8da6b343) ^ y.wrapping_mul(0xd8163841) ^ s.wrapping_mul(0xcb1ab31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h as f32 / 4294967296.0
}

/// Where glyph shapes come from.
enum Glyphs {
    /// The built-in 5×7 dot font.
    Dots,
    /// A TrueType font file, each glyph scaled to the flap.
    #[cfg(feature = "font")]
    Font(threers::font::Face),
}

impl Glyphs {
    fn load(path: Option<&str>) -> Result<Glyphs, String> {
        let Some(path) = path else {
            return Ok(Glyphs::Dots);
        };
        #[cfg(feature = "font")]
        {
            // Apple's system faces by name, then `file.ttc#2` picks a face
            // from a collection.
            let path = match path.to_ascii_lowercase().as_str() {
                "sf" | "sf-pro" => "/System/Library/Fonts/SFNS.ttf",
                "sf-rounded" => "/System/Library/Fonts/SFNSRounded.ttf",
                "sf-mono" => "/System/Library/Fonts/SFNSMono.ttf",
                "sf-compact" => "/System/Library/Fonts/SFCompact.ttf",
                _ => path,
            };
            let (file, index) = match path.rsplit_once('#') {
                Some((f, i)) => (
                    f,
                    i.parse().map_err(|_| format!("--font: bad index {i:?}"))?,
                ),
                None => (path, 0),
            };
            let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let face =
                threers::font::Face::new(data, index).map_err(|e| format!("{file}: {e:?}"))?;
            Ok(Glyphs::Font(face))
        }
        #[cfg(not(feature = "font"))]
        Err(format!(
            "--font {path}: needs the `font` feature (--features font)"
        ))
    }

    /// Ink coverage, 0–1, for every flap in [`CHARSET`] order, top row first.
    /// The glyphs are independent, so each core takes a share.
    fn coverage(&self) -> Vec<Vec<f32>> {
        let chars: Vec<char> = CHARSET.chars().collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let chunk = chars.len().div_ceil(threads);
        std::thread::scope(|s| {
            let jobs: Vec<_> = chars
                .chunks(chunk)
                .enumerate()
                .map(|(k, part)| {
                    s.spawn(move || {
                        part.iter()
                            .enumerate()
                            .map(|(i, &c)| self.glyph(k * chunk + i, c))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        })
    }

    /// A character the font lacks is a blank flap.
    #[cfg_attr(not(feature = "font"), allow(unused_variables))]
    fn glyph(&self, index: usize, c: char) -> Vec<f32> {
        match self {
            Glyphs::Dots => dot_coverage(&FONT[index]),
            #[cfg(feature = "font")]
            Glyphs::Font(face) => font_coverage(face, c),
        }
        .unwrap_or_else(|| vec![0.0; TEX_W * TEX_H])
    }
}

/// A glyph as rounded strokes: every lit dot is a disc, joined to its lit
/// neighbours by capsules, diagonals only where no corner dot already turns
/// it.
fn dot_coverage(rows: &[u8; 7]) -> Option<Vec<f32>> {
    let lit = |c: i32, r: i32| {
        (0..5).contains(&c) && (0..7).contains(&r) && rows[r as usize] >> (4 - c) & 1 == 1
    };
    let spacing = 13.0;
    let (x0, y0) = (
        (TEX_W as f32 - 4.0 * spacing) / 2.0,
        (TEX_H as f32 - 6.0 * spacing) / 2.0,
    );
    let centre = |c: i32, r: i32| (x0 + c as f32 * spacing, y0 + r as f32 * spacing);
    let mut segments = Vec::new();
    for r in 0..7 {
        for c in 0..5 {
            if !lit(c, r) {
                continue;
            }
            segments.push((centre(c, r), centre(c, r)));
            for (dc, dr) in [(1, 0), (0, 1), (1, 1), (-1, 1)] {
                if !lit(c + dc, r + dr) {
                    continue;
                }
                let diagonal = dc != 0 && dr != 0;
                if diagonal && (lit(c + dc, r) || lit(c, r + dr)) {
                    continue;
                }
                segments.push((centre(c, r), centre(c + dc, r + dr)));
            }
        }
    }

    // Distance to the nearest stroke, visiting only the texels each stroke
    // can reach.
    let radius = 4.2;
    let reach = radius + 1.0;
    let mut dist = vec![f32::INFINITY; TEX_W * TEX_H];
    for ((ax, ay), (bx, by)) in segments {
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = dx * dx + dy * dy;
        let xs =
            (ax.min(bx) - reach).max(0.0) as usize..=((ax.max(bx) + reach) as usize).min(TEX_W - 1);
        for y in
            (ay.min(by) - reach).max(0.0) as usize..=((ay.max(by) + reach) as usize).min(TEX_H - 1)
        {
            for x in xs.clone() {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let t = if len2 > 0.0 {
                    (((fx - ax) * dx + (fy - ay) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let d = ((fx - ax - t * dx).powi(2) + (fy - ay - t * dy).powi(2)).sqrt();
                let i = y * TEX_W + x;
                dist[i] = dist[i].min(d);
            }
        }
    }
    Some(
        dist.iter()
            .map(|d| (radius + 0.5 - d).clamp(0.0, 1.0))
            .collect(),
    )
}

/// A font's glyph for `c`, its cap height 60% of the flap, centred, and
/// squeezed across if it is wider than the flap allows.
#[cfg(feature = "font")]
fn font_coverage(face: &threers::font::Face, c: char) -> Option<Vec<f32>> {
    use threers::font::{raster, Glyph, Size};
    let outline = |c: char, px: f32| {
        let gid = face.glyph_index(c as u32);
        if gid == 0 {
            return None;
        }
        let size = Size::char_size(face, 0, (px * 64.0) as i64, 72, 72);
        let glyph = Glyph::load(face, &size, gid).ok()?;
        Some(raster::contours(&glyph.outline, 1.0 / 64.0, 0.0))
    };
    let bounds = |contours: &[Vec<(f32, f32)>]| {
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in contours.iter().flatten() {
            b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
        }
        (b.0 < b.2).then_some(b)
    };
    // Measure the font's capitals on an `H` to size every glyph alike.
    let probe = 100.0;
    let (_, top, _, bottom) = bounds(&outline('H', probe)?)?;
    let px = probe * (TEX_H as f32 * 0.6) / (bottom - top);
    let mut contours = outline(c, px)?;
    let (x0, _, x1, _) = bounds(&contours)?;
    let squeeze = ((TEX_W as f32 * 0.86) / (x1 - x0)).min(1.0);
    // Baseline so the capitals sit in the middle of the flap.
    let cap = (bottom - top) * px / probe;
    let (ox, oy) = (
        TEX_W as f32 / 2.0 - (x0 + x1) / 2.0 * squeeze,
        TEX_H as f32 / 2.0 + cap / 2.0,
    );
    for p in contours.iter_mut().flatten() {
        *p = (p.0 * squeeze + ox, p.1 + oy);
    }
    let mut acc = Vec::new();
    raster::accumulate(&contours, 0.0, 0.0, TEX_W, TEX_H, &mut acc);
    let mut cover = vec![0.0; TEX_W * TEX_H];
    for (row, out) in cover.as_chunks_mut::<TEX_W>().0.iter_mut().enumerate() {
        let mut sum = 0.0f32;
        for (col, a) in out.iter_mut().enumerate() {
            sum += acc[row * (TEX_W + 2) + col];
            *a = sum.abs().min(1.0);
        }
    }
    Some(cover)
}

/// Every glyph half in one texture, so the whole board draws with one
/// material: tile `2 * glyph + half`, in rows of [`ATLAS_COLS`].
struct Atlas {
    width: usize,
    height: usize,
}

impl Atlas {
    fn new() -> Atlas {
        let tiles = CHARSET.chars().count() * 2;
        Atlas {
            width: ATLAS_COLS * TILE_W,
            height: tiles.div_ceil(ATLAS_COLS) * TILE_H,
        }
    }

    /// The texture, in a style's colours, each texel painted by
    /// [`Style::flap_texel`].
    fn texture(&self, coverage: &[Vec<f32>], style: &Style) -> Arc<Texture> {
        let mut px = vec![0u8; self.width * self.height * 4];
        for (g, cover) in coverage.iter().enumerate() {
            for half in 0..2 {
                let (tx, ty) = self.tile(2 * g + half);
                for y in 0..TILE_H {
                    // The gutter repeats the tile's edge.
                    let sy = (y as isize - PAD as isize).clamp(0, HALF_H as isize - 1) as usize
                        + half * HALF_H;
                    for x in 0..TILE_W {
                        let sx = (x as isize - PAD as isize).clamp(0, TEX_W as isize - 1) as usize;
                        let rgb =
                            style.flap_texel(cover[sy * TEX_W + sx], sx, sy, (2 * g + half) as u32);
                        let o = ((ty + y) * self.width + tx + x) * 4;
                        px[o..o + 3].copy_from_slice(&rgb);
                        px[o + 3] = 255;
                    }
                }
            }
        }
        // DataTexture rows run bottom-up, as in three.js.
        let mut data = Vec::with_capacity(px.len());
        for row in px.chunks(self.width * 4).rev() {
            data.extend_from_slice(row);
        }
        Arc::new(DataTexture::new(
            self.width as u32,
            self.height as u32,
            TextureFormat::Rgba8UnormSrgb,
            data,
        ))
    }

    /// A tile's top-left texel.
    fn tile(&self, k: usize) -> (usize, usize) {
        ((k % ATLAS_COLS) * TILE_W, (k / ATLAS_COLS) * TILE_H)
    }

    /// A glyph half's UVs: (u0, u1, v_top, v_bottom).
    fn uv(&self, glyph: usize, bottom: bool) -> [f32; 4] {
        let (tx, ty) = self.tile(2 * glyph + usize::from(bottom));
        let (w, h) = (self.width as f32, self.height as f32);
        let (x0, y0) = ((tx + PAD) as f32, (ty + PAD) as f32);
        [
            x0 / w,
            (x0 + TEX_W as f32) / w,
            1.0 - y0 / h,
            1.0 - (y0 + HALF_H as f32) / h,
        ]
    }
}

fn char_index(c: char) -> usize {
    CHARSET.find(c).unwrap_or(0)
}

/// One character drum's state.
#[derive(Clone, Copy)]
struct Cell {
    centre: Vector3,
    current: usize,
    target: usize,
    /// When the next step may start, or the step under way started.
    step_at: f32,
    stepping: bool,
}

/// What one quad of a drum shows and how it lies: the glyph half on it, and
/// the angle it has turned about the slit (`None`: not drawn).
#[derive(Clone, Copy, PartialEq)]
struct Leaf {
    glyph: usize,
    bottom: bool,
    angle: Option<f32>,
}

impl Cell {
    /// Its four quads: the fixed top and bottom halves, then the falling and
    /// the landing flap.
    fn faces(&self, step: f32, t: f32, n: usize) -> [Leaf; 4] {
        let next = (self.current + 1) % n;
        let hidden = |glyph, bottom| Leaf {
            glyph,
            bottom,
            angle: None,
        };
        if !self.stepping {
            return [
                Leaf {
                    glyph: self.current,
                    bottom: false,
                    angle: Some(0.0),
                },
                Leaf {
                    glyph: self.current,
                    bottom: true,
                    angle: Some(0.0),
                },
                hidden(self.current, false),
                hidden(next, true),
            ];
        }
        // Falls under gravity: the angle grows with the square of time,
        // half a turn over one step.
        let p = ((t - self.step_at) / step).clamp(0.0, 1.0);
        let angle = PI * p * p;
        let falling = angle < FRAC_PI_2;
        [
            Leaf {
                glyph: next,
                bottom: false,
                angle: Some(0.0),
            },
            Leaf {
                glyph: self.current,
                bottom: true,
                angle: Some(0.0),
            },
            Leaf {
                glyph: self.current,
                bottom: false,
                angle: falling.then_some(angle),
            },
            Leaf {
                glyph: next,
                bottom: true,
                angle: (!falling).then_some(angle - PI),
            },
        ]
    }
}

/// A flap half's four corners and normal, turned `angle` about the slit
/// through `centre`, lifted `lift` off the face: TL, TR, BL, BR.
fn quad(centre: Vector3, bottom: bool, angle: f32, lift: f32) -> ([Vector3; 4], Vector3) {
    let half_h = (CELL_H - SPLIT) / 2.0;
    let (near, far) = if bottom {
        (-SPLIT / 2.0, -SPLIT / 2.0 - half_h)
    } else {
        (SPLIT / 2.0 + half_h, SPLIT / 2.0)
    };
    let (s, c) = angle.sin_cos();
    let at = |x: f32, dy: f32| centre + Vector3::new(x, dy * c, lift + dy * s);
    let w = CELL_W / 2.0;
    (
        [at(-w, near), at(w, near), at(-w, far), at(w, far)],
        Vector3::new(0.0, -s, c),
    )
}

/// Quads in one geometry, written in place as they change.
struct Batch {
    id: ObjectId,
    faces: Vec<Leaf>,
}

impl Batch {
    fn new(scene: &mut Scene, parent: ObjectId, quads: usize, material: &Arc<Material>) -> Batch {
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(vec![0.0; quads * 12], 3));
        g.set_attribute("normal", BufferAttribute::new(vec![0.0; quads * 12], 3));
        g.set_attribute("uv", BufferAttribute::new(vec![0.0; quads * 8], 2));
        g.set_index(
            (0..quads as u32)
                .flat_map(|q| [0, 2, 3, 0, 3, 1].map(|i| q * 4 + i))
                .collect(),
        );
        let mut mesh = Mesh::new(g, StandardMaterial::default().into());
        mesh.material = material.clone();
        Batch {
            id: scene.add_to(parent, Object3D::mesh(mesh)),
            // Nothing written yet, so every quad is out of date.
            faces: vec![
                Leaf {
                    glyph: usize::MAX,
                    bottom: false,
                    angle: None
                };
                quads
            ],
        }
    }

    /// Writes the quads that changed; returns whether any did.
    fn write(&mut self, scene: &mut Scene, faces: &[(Vector3, Leaf, f32)], atlas: &Atlas) -> bool {
        let changed: Vec<usize> = (0..faces.len())
            .filter(|&i| faces[i].1 != self.faces[i])
            .collect();
        if changed.is_empty() {
            return false;
        }
        let Some(ObjectKind::Mesh(mesh)) = scene.get_mut(self.id).map(|o| &mut o.kind) else {
            return false;
        };
        let g = Arc::make_mut(&mut mesh.geometry);
        for i in changed {
            let (centre, face, lift) = faces[i];
            self.faces[i] = face;
            // A quad not drawn collapses to a point.
            let (corners, normal) = match face.angle {
                Some(a) => quad(centre, face.bottom, a, lift),
                None => ([centre; 4], Vector3::new(0.0, 0.0, 1.0)),
            };
            let [u0, u1, vt, vb] = atlas.uv(face.glyph, face.bottom);
            let set = |g: &mut BufferGeometry, name: &str, at: usize, v: &[f32]| {
                if let Some(a) = g.attributes.get_mut(name) {
                    a.array[at..at + v.len()].copy_from_slice(v);
                }
            };
            for (k, p) in corners.iter().enumerate() {
                set(g, "position", i * 12 + k * 3, &[p.x, p.y, p.z]);
                set(g, "normal", i * 12 + k * 3, &[normal.x, normal.y, normal.z]);
            }
            set(g, "uv", i * 8, &[u0, vt, u1, vt, u0, vb, u1, vb]);
        }
        g.bounding_box = None;
        g.bounding_sphere = None;
        g.bump_version();
        true
    }
}

struct Board {
    rows: usize,
    cols: usize,
    cells: Vec<Cell>,
    atlas: Atlas,
    /// The one material every flap shares; the USDZ export reuses it.
    #[cfg_attr(not(feature = "usd"), allow(dead_code))]
    material: Arc<Material>,
    /// The fixed halves, two a drum, and the moving flaps, two a drum.
    halves: Batch,
    flaps: Batch,
    pages: Vec<Vec<String>>,
    hold: f32,
    step: f32,
    page: usize,
    next_page_at: f32,
    /// How many pages to send before stopping: all of them, once, when
    /// exporting, so the last stays up to the clip's end.
    limit: usize,
    /// The group everything hangs off, which the board's motion moves.
    root: ObjectId,
    motion: Motion,
    amount: f32,
    /// An export's length, which the motion's periods are fitted to.
    fit: Option<f32>,
}

impl Board {
    fn build(scene: &mut Scene, options: &Options, glyphs: &Glyphs) -> Board {
        let (rows, cols) = (options.rows, options.cols);
        let atlas = Atlas::new();
        let coverage = glyphs.coverage();
        let mut material = StandardMaterial::new(Color::WHITE)
            .with_map(atlas.texture(&coverage, Style::named(&options.theme)))
            .with_roughness(0.55);
        material.side = 2;
        let material = Arc::new(Material::from(material));

        // The housing behind the drums.
        let mut housing = Object3D::mesh(Mesh::new(
            BoxGeometry::new(
                Self::extent(cols, PITCH_X),
                Self::extent(rows, PITCH_Y),
                0.3,
            ),
            Style::named(&options.theme).frame_material(),
        ));
        housing.position = Vector3::new(0.0, 0.0, -0.2);
        let root = scene.add(Object3D::group());
        scene.add_to(root, housing);

        let cells = (0..rows * cols)
            .map(|i| Cell {
                centre: Vector3::new(
                    ((i % cols) as f32 - (cols - 1) as f32 / 2.0) * PITCH_X,
                    ((rows - 1) as f32 / 2.0 - (i / cols) as f32) * PITCH_Y,
                    0.0,
                ),
                current: 0,
                target: 0,
                step_at: 0.0,
                stepping: false,
            })
            .collect();
        let mut board = Board {
            rows,
            cols,
            cells,
            halves: Batch::new(scene, root, rows * cols * 2, &material),
            flaps: Batch::new(scene, root, rows * cols * 2, &material),
            atlas,
            material,
            pages: layout(&options.pages, rows, cols, options.align, options.valign),
            hold: options.hold,
            step: STEP / options.speed,
            page: 0,
            next_page_at: FIRST_PAGE_AT,
            limit: usize::MAX,
            root,
            motion: options.motion,
            amount: options.amount,
            fit: None,
        };
        board.draw(scene, 0.0);
        board
    }

    /// Sets the board up to be exported: each page sent once, starting
    /// blank or (`seamless`) on the last page, so a player that loops the
    /// clip flips straight on to the first.
    #[cfg_attr(not(any(feature = "usd", feature = "native-codec")), allow(dead_code))]
    fn for_export(&mut self, seamless: bool) {
        self.limit = self.pages.len();
        if seamless {
            let last = self.pages.last().expect("at least one page");
            for (i, cell) in self.cells.iter_mut().enumerate() {
                let c = last[i / self.cols].chars().nth(i % self.cols);
                cell.current = char_index(c.unwrap_or(' '));
                cell.target = cell.current;
            }
        }
    }

    /// The housing's size along one axis.
    fn extent(n: usize, pitch: f32) -> f32 {
        n as f32 * pitch + 2.0 * MARGIN
    }

    fn size(&self) -> (f32, f32) {
        (
            Self::extent(self.cols, PITCH_X),
            Self::extent(self.rows, PITCH_Y),
        )
    }

    /// Sends a page: every cell gets its letter and a start time that
    /// sweeps from the top-left corner.
    fn send(&mut self, page: usize, at: f32) {
        let lines = &self.pages[page];
        for (i, cell) in self.cells.iter_mut().enumerate() {
            let (row, col) = (i / self.cols, i % self.cols);
            let c = lines[row].chars().nth(col).unwrap_or(' ');
            cell.target = char_index(c);
            if !cell.stepping {
                cell.step_at = at + col as f32 * 0.035 + row as f32 * 0.07;
            }
        }
    }

    fn settled(&self) -> bool {
        self.cells
            .iter()
            .all(|c| !c.stepping && c.current == c.target)
    }

    /// Advances every drum to `t`.
    fn advance(&mut self, t: f32) {
        while t >= self.next_page_at && self.page < self.limit {
            let at = self.next_page_at;
            self.send(self.page % self.pages.len(), at);
            self.page += 1;
            self.next_page_at += self.hold;
        }
        let n = CHARSET.chars().count();
        for cell in &mut self.cells {
            // Finish whole steps, chaining the next straight on from the
            // last one's end so the rhythm doesn't depend on the frame rate.
            loop {
                if cell.stepping {
                    if t < cell.step_at + self.step {
                        break;
                    }
                    cell.stepping = false;
                    cell.current = (cell.current + 1) % n;
                    cell.step_at += self.step;
                } else if cell.current != cell.target && t >= cell.step_at {
                    cell.stepping = true;
                } else {
                    break;
                }
            }
        }
    }

    /// Writes what changed since the last frame into the two batches.
    fn draw(&mut self, scene: &mut Scene, t: f32) {
        let n = CHARSET.chars().count();
        let mut halves = Vec::with_capacity(self.cells.len() * 2);
        let mut flaps = Vec::with_capacity(self.cells.len() * 2);
        for cell in &self.cells {
            let [top, bottom, falling, landing] = cell.faces(self.step, t, n);
            halves.extend([(cell.centre, top, 0.0), (cell.centre, bottom, 0.0)]);
            // Flaps sit just proud of the halves they pass over.
            flaps.extend([(cell.centre, falling, 0.004), (cell.centre, landing, 0.004)]);
        }
        self.halves.write(scene, &halves, &self.atlas);
        self.flaps.write(scene, &flaps, &self.atlas);
    }

    fn update(&mut self, scene: &mut Scene, t: f32) {
        self.advance(t);
        self.draw(scene, t);
        let (position, [x, y, z], scale) = self.motion.at(self.amount, t, self.fit);
        if let Some(root) = scene.get_mut(self.root) {
            root.position = position;
            root.quaternion = Quaternion::from_euler_xyz(x, y, z);
            root.scale = Vector3::new(scale, scale, scale);
        }
    }

    /// Plays from the start up to `t` at 60 frames a second, the frames the
    /// window would have shown.
    fn run_to(&mut self, scene: &mut Scene, t: f32) {
        let mut now = 0.0;
        while now < t {
            self.advance(now);
            now += 1.0 / 60.0;
        }
        self.update(scene, t);
    }

    /// Plays the first page until every drum has stopped; returns the time.
    fn settle_first_page(&mut self, scene: &mut Scene) -> f32 {
        let mut t = FIRST_PAGE_AT;
        self.advance(t);
        while !self.settled() && t < FIRST_PAGE_AT + self.hold {
            t += 1.0 / 60.0;
            self.advance(t);
        }
        self.draw(scene, t);
        t
    }
}

/// How the whole board moves.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Motion {
    Still,
    /// Drifts up and down, rocking a little.
    Float,
    /// Swells towards the viewer and back.
    Breathe,
    /// Turns from side to side.
    Sway,
}

impl Motion {
    fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "still" | "none" => Ok(Self::Still),
            "float" | "hover" => Ok(Self::Float),
            "breathe" => Ok(Self::Breathe),
            "sway" => Ok(Self::Sway),
            _ => Err(format!(
                "--motion: still, float, breathe or sway, not {s:?}"
            )),
        }
    }

    /// The board's offset, turn (XYZ, radians) and scale at `t` seconds,
    /// `amount` times the usual. With `fit` (a clip's length) each period is
    /// stretched so a whole number of them fill the clip, and a looping
    /// player never sees it jump. The same as the web page's `motion`.
    fn at(self, amount: f32, t: f32, fit: Option<f32>) -> (Vector3, [f32; 3], f32) {
        let wave = |period: f32, phase: f32| {
            let p = fit.map_or(period, |fit| fit / (fit / period).round().max(1.0));
            amount * (std::f32::consts::TAU * t / p + phase).sin()
        };
        match self {
            Self::Still => (Vector3::ZERO, [0.0; 3], 1.0),
            Self::Float => (
                Vector3::new(0.0, 0.12 * wave(4.0, 0.0), 0.0),
                [
                    0.012 * wave(5.0, 1.3),
                    0.018 * wave(7.0, 0.4),
                    0.006 * wave(6.0, 2.1),
                ],
                1.0,
            ),
            Self::Breathe => (
                Vector3::new(0.0, 0.0, 0.1 * wave(4.5, 0.0)),
                [0.0; 3],
                1.0 + 0.012 * wave(4.5, 0.0),
            ),
            Self::Sway => (
                Vector3::new(0.04 * wave(6.0, 0.0), 0.0, 0.0),
                [0.01 * wave(6.0, FRAC_PI_2), 0.07 * wave(6.0, 0.0), 0.0],
                1.0,
            ),
        }
    }
}

fn stage(scene: &mut Scene) {
    scene.background = Color::from_hex(0x16181d);
    // A studio room to reflect, without which metal looks black.
    scene.environment = Some(threers::extras::RoomEnvironment::pmrem(128));
    scene.environment_intensity = 0.35;
    scene.add_light(AmbientLight::new(Color::WHITE, 0.35));
    let mut key = Object3D::light(
        DirectionalLight::new(Color::WHITE, 2.2).with_direction(Vector3::new(0.2, -0.6, -1.0)),
    );
    key.position = Vector3::new(-2.0, 6.0, 10.0);
    scene.add(key);
}

const FOV: f32 = 45.0;

/// Backs the camera off until the whole board fits the frame, looking up
/// at it a little from the left.
fn place(camera: &mut PerspectiveCamera, board: &Board) {
    let (w, h) = board.size();
    let tan = (FOV.to_radians() / 2.0).tan();
    let fit = (h / 2.0 / tan).max(w / 2.0 / (tan * camera.aspect));
    let distance = fit * 1.25;
    camera.position = Vector3::new(-0.06 * w, -0.06 * h, distance);
    camera.look_at(Vector3::ZERO);
}

/// An output size of `width` with the board's shape, kept even for video.
fn size_for(board: &Board, width: u32) -> (u32, u32) {
    let (w, h) = board.size();
    let height = (width as f32 * (h + 1.0) / (w + 1.0)).round() as u32;
    (width & !1, height.max(2) & !1)
}

fn headless(w: u32, h: u32) -> HeadlessRenderer {
    HeadlessRenderer::builder()
        .size(w, h)
        .antialias(Antialias::High)
        .build()
        .expect("a GPU adapter")
}

fn camera_for(board: &Board, w: u32, h: u32) -> PerspectiveCamera {
    let mut camera = PerspectiveCamera::new(FOV, w as f32 / h as f32, 0.1, 200.0);
    place(&mut camera, board);
    camera
}

fn write_file(path: &str, bytes: &[u8]) {
    if let Some(dir) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
}

fn still(options: &Options, glyphs: &Glyphs, path: &str, at: Option<f32>) {
    let mut scene = Scene::new();
    stage(&mut scene);
    let mut board = Board::build(&mut scene, options, glyphs);
    let at = match at {
        Some(t) => {
            board.run_to(&mut scene, t);
            t
        }
        None => board.settle_first_page(&mut scene),
    };
    let (w, h) = options.size.unwrap_or_else(|| size_for(&board, 1600));
    let camera = camera_for(&board, w, h);
    let rgba = headless(w, h).render_antialiased(&mut scene, &camera);
    write_file(path, &encode_png(w, h, &rgba));
    println!("wrote {path} ({w}×{h}) at {at:.2} s");
}

/// One pass through every page, from the first, and the pause after the last.
#[cfg_attr(not(any(feature = "usd", feature = "native-codec")), allow(dead_code))]
fn cycle(options: &Options) -> f32 {
    let pages = layout(
        &options.pages,
        options.rows,
        options.cols,
        options.align,
        options.valign,
    )
    .len();
    FIRST_PAGE_AT + pages as f32 * options.hold + options.pause
}

#[cfg(feature = "native-codec")]
fn video(options: &Options, glyphs: &Glyphs, path: &str) {
    use threers::{encode_animation_rgba, AnimationEncodeOptions, BrowserCodec};

    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let codec = match ext.as_deref() {
        Some("gif") => BrowserCodec::Gif,
        Some("mp4") => BrowserCodec::Mp4,
        Some("webm") => BrowserCodec::Webm,
        Some("apng" | "png") => BrowserCodec::Apng,
        _ => {
            eprintln!("--video: use a .gif, .mp4, .webm or .apng path");
            std::process::exit(2);
        }
    };
    let gif = matches!(codec, BrowserCodec::Gif);
    let mut scene = Scene::new();
    stage(&mut scene);
    let mut board = Board::build(&mut scene, options, glyphs);
    board.for_export(options.seamless);
    // GIF and WebM hold every frame in memory until the end, so they start
    // smaller; MP4 is encoded as the frames arrive.
    let (mut w, mut h) = options
        .size
        .unwrap_or_else(|| size_for(&board, if gif { 640 } else { 1280 }));
    if matches!(codec, BrowserCodec::Webm) {
        (w, h) = (w / 8 * 8, h / 8 * 8);
    }
    let fps = options.fps.unwrap_or(if gif { 15 } else { 30 });
    let seconds = options.seconds.unwrap_or_else(|| cycle(options));
    board.fit = Some(seconds);
    let frames = (seconds * fps as f32).round().max(1.0) as usize;
    let camera = camera_for(&board, w, h);
    let mut hr = headless(w, h);
    println!("recording {frames} frames at {w}×{h}, {fps} fps…");
    let opts = AnimationEncodeOptions {
        width: w,
        height: h,
        fps,
        codec,
        transparent: false,
        gif_colors: 256,
    };
    // The GPU renders while another thread encodes: frames cross a short
    // queue, so the two overlap and at most a few frames wait in memory.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(3);
    let encoder = std::thread::spawn(move || encode_animation_rgba(&opts, rx));
    for i in 0..frames {
        board.update(&mut scene, i as f32 / fps as f32);
        if (i + 1) % fps as usize == 0 {
            eprint!("\r  {}/{frames}", i + 1);
        }
        if tx.send(hr.render_antialiased(&mut scene, &camera)).is_err() {
            break; // the encoder gave up; its error is below
        }
    }
    drop(tx);
    let bytes = encoder.join().unwrap().unwrap_or_else(|e| {
        eprintln!("\n--video: {e}");
        if gif {
            eprintln!("GIF needs the `gif` feature: --features gif");
        }
        std::process::exit(1);
    });
    eprintln!();
    write_file(path, &bytes);
    println!(
        "wrote {path} ({:.1} MB, {seconds:.1} s)",
        bytes.len() as f64 / 1e6
    );
}

#[cfg(not(feature = "native-codec"))]
fn video(_: &Options, _: &Glyphs, _: &str) {
    eprintln!(
        "--video needs the encoders: --features gif for .gif, --features native-codec for .mp4"
    );
    std::process::exit(2);
}

/// The animation as a `.usdz`.
///
/// USD can't swap a material over time, which is how the window changes a
/// letter, so a drum is built like a real one: a flap per glyph it shows,
/// that glyph's top half on the front and the next one's bottom half on the
/// back, so the animation is only turns (see [`DrumFlaps`]). The flaps are
/// joints of one skinned mesh per drum: RealityKit, and so Quick Look,
/// ignores animated visibility and takes minutes to load a mesh per glyph
/// half. All of them share one material and the atlas texture, so the
/// archive carries one image.
#[cfg(feature = "usd")]
fn usdz(options: &Options, glyphs: &Glyphs, path: &str) {
    use threers::loaders::usd::{
        animated_scene_to_layer_with_textures, UsdExport, UsdExportOptions,
    };

    // Every step each drum takes, when it starts and the glyph that falls,
    // read off a replay fine enough that no step goes unseen.
    const RATE: f64 = 60.0;
    const SCAN: f32 = 480.0;
    let mut scratch = Scene::new();
    let mut board = Board::build(&mut scratch, options, glyphs);
    board.for_export(options.seamless);
    let seconds = options.seconds.unwrap_or_else(|| cycle(options));
    let n = CHARSET.chars().count();
    let first: Vec<usize> = board.cells.iter().map(|c| c.current).collect();
    let mut steps: Vec<Vec<(f64, usize)>> = vec![Vec::new(); board.cells.len()];
    for i in 0..=(seconds * SCAN).ceil() as usize {
        board.advance(i as f32 / SCAN);
        for (cell, steps) in board.cells.iter().zip(&mut steps) {
            let at = cell.step_at as f64;
            if cell.stepping && steps.last().is_none_or(|s| s.0 != at) {
                steps.push((at, cell.current));
            }
        }
    }

    // The library writes the housing, a mesh of flaps per drum, the shared
    // material and the atlas; the skins are added after.
    let mut scene = Scene::new();
    let mut housing = Object3D::mesh(Mesh::new(
        BoxGeometry::new(board.size().0, board.size().1, 0.3),
        Style::named(&options.theme).frame_material(),
    ));
    housing.name = "Housing".into();
    housing.position = Vector3::new(0.0, 0.0, -0.2);
    let mut roots = vec![scene.add(housing)];
    let mut drums = std::collections::HashMap::new();
    let mut halves = 0;
    for (c, steps) in steps.iter().enumerate() {
        let flaps = DrumFlaps::new(steps, first[c], board.step as f64, n, seconds as f64);
        let (mut position, mut normal, mut uv, mut index) = (vec![], vec![], vec![], vec![]);
        for &f in &flaps.glyphs {
            let (front, n_front) = quad(Vector3::ZERO, false, 0.0, 0.0);
            // The back, at rest, is the next glyph's bottom half turned up
            // through the slit to face the other way, a flap's thickness
            // behind the front: renderers that draw both faces (SceneKit,
            // so Keynote) then still show the right one by depth alone.
            let (back, _) = quad(Vector3::ZERO, true, 0.0, 0.0);
            let back = back.map(|p| Vector3::new(p.x, -p.y, -p.z - FLAP_THICKNESS));
            for (corners, nm, [u0, u1, vt, vb]) in [
                (front, n_front, board.atlas.uv(f, false)),
                (
                    back,
                    Vector3::new(0.0, 0.0, -1.0),
                    board.atlas.uv((f + 1) % n, true),
                ),
            ] {
                let k = position.len() as u32 / 3;
                position.extend(corners.iter().flat_map(|p| [p.x, p.y, p.z]));
                normal.extend([nm.x, nm.y, nm.z].repeat(4));
                uv.extend([u0, vt, u1, vt, u0, vb, u1, vb]);
                index.extend([k, k + 2, k + 3, k, k + 3, k + 1]);
            }
        }
        // One point no face uses: SceneKit's importer (so Keynote) drops a
        // triangle from a mesh of exactly 128 points, which a drum of 16
        // flaps has; with the spare a drum is never 8 × flaps.
        position.extend([0.0; 3]);
        normal.extend([0.0, 0.0, 1.0]);
        uv.extend([0.0; 2]);
        let mut geometry = BufferGeometry::new();
        geometry.set_attribute("position", BufferAttribute::new(position, 3));
        geometry.set_attribute("normal", BufferAttribute::new(normal, 3));
        geometry.set_attribute("uv", BufferAttribute::new(uv, 2));
        geometry.set_index(index);
        let mut mesh = Mesh::new(geometry, StandardMaterial::default().into());
        mesh.material = board.material.clone();
        let mut mesh = Object3D::mesh(mesh);
        mesh.name = "Flaps".into();
        let name = format!("Drum_{}_{}", c / board.cols, c % board.cols);
        let mut drum = Object3D::group();
        drum.name = name.clone();
        drum.position = board.cells[c].centre;
        let drum = scene.add(drum);
        scene.add_to(drum, mesh);
        roots.push(drum);
        halves += 2 * flaps.glyphs.len();
        drums.insert(name, flaps);
    }

    let (mut layer, textures) = animated_scene_to_layer_with_textures(
        &scene.arena,
        &roots,
        &[],
        &UsdExportOptions::default(),
    );
    for (key, value) in [
        ("timeCodesPerSecond", RATE),
        ("startTimeCode", 0.0),
        ("endTimeCode", seconds as f64 * RATE),
    ] {
        layer.metadata.push((key.into(), UsdValue::Float(value)));
    }
    for root in &mut layer.prims {
        let path = format!("/{}", root.name);
        for drum in &mut root.children {
            if let Some(flaps) = drums.remove(&drum.name) {
                let path = format!("{path}/{}", drum.name);
                flaps.skin(drum, &path, RATE);
            }
        }
    }
    assert!(
        drums.is_empty(),
        "{} drums not found in the layer",
        drums.len()
    );
    // The board's motion as the root's own transform, 20 samples a second,
    // its periods fitted to the clip so the loop closes.
    if options.motion != Motion::Still {
        let steps = ((seconds * 20.0).round() as usize).max(2);
        let samples = |f: &dyn Fn(f32) -> UsdValue| {
            UsdValue::TimeSamples(
                (0..=steps)
                    .map(|i| {
                        let t = seconds * i as f32 / steps as f32;
                        (t as f64 * RATE, f(t))
                    })
                    .collect(),
            )
        };
        let at = |t: f32| options.motion.at(options.amount, t, Some(seconds));
        let tuple =
            |v: &[f32]| UsdValue::Tuple(v.iter().map(|&x| UsdValue::Float(x as f64)).collect());
        let root = &mut layer.prims[0];
        root.properties.extend([
            attribute(
                "double3",
                "xformOp:translate",
                samples(&|t| {
                    let p = at(t).0;
                    tuple(&[p.x, p.y, p.z])
                }),
            ),
            attribute(
                "quatf",
                "xformOp:orient",
                samples(&|t| {
                    let [x, y, z] = at(t).1;
                    let q = Quaternion::from_euler_xyz(x, y, z);
                    tuple(&[q.w, q.x, q.y, q.z])
                }),
            ),
            attribute(
                "float3",
                "xformOp:scale",
                samples(&|t| tuple(&[at(t).2; 3])),
            ),
            UsdProperty {
                uniform: true,
                ..attribute(
                    "token[]",
                    "xformOpOrder",
                    UsdValue::Array(
                        ["xformOp:translate", "xformOp:orient", "xformOp:scale"]
                            .map(|o| UsdValue::Token(o.into()))
                            .to_vec(),
                    ),
                )
            },
        ]);
    }
    let bytes = UsdExport { layer, textures }.usdz();
    write_file(path, &bytes);
    println!(
        "wrote {path} ({:.1} MB, {halves} flap halves, {seconds:.1} s)",
        bytes.len() as f64 / 1e6,
    );
}

/// How far an idle flap leans back from the one in front of it, in radians.
#[cfg(feature = "usd")]
const TUCK: f64 = 0.05;

/// A flap's thickness in the `.usdz`, between its front and its back.
#[cfg(feature = "usd")]
const FLAP_THICKNESS: f32 = 0.004;

/// One drum's flaps for the `.usdz`, from the steps it takes.
///
/// The shown top flap stands at 0 with the waiting ones leaning back behind
/// it; the one under the slit lies at π, and once covered it tucks behind
/// and swings back round to wait. Only turns, so nothing has to be hidden.
/// A skeleton's animation keys every joint at every time any one of them
/// moves, so a fall is two straight pieces rather than a key a frame.
/// Angles are unwrapped (a lap adds 2π), so neighbouring keys always turn
/// the short way.
#[cfg(feature = "usd")]
struct DrumFlaps {
    /// The glyph whose top half is on each flap's front.
    glyphs: Vec<usize>,
    /// Every time any flap has a key, in seconds.
    times: Vec<f64>,
    /// Per flap, its angle at each of those times.
    angles: Vec<Vec<f64>>,
}

#[cfg(feature = "usd")]
impl DrumFlaps {
    /// `steps`: when each starts and the glyph that falls.
    /// Every drum keys `end`, the clip's length: SceneKit (so Keynote) takes
    /// an animation's length from its last key, and drums looping on lengths
    /// of their own drift apart.
    fn new(steps: &[(f64, usize)], first: usize, step: f64, n: usize, end: f64) -> Self {
        use std::collections::BTreeMap;
        // Per flap: the angle a lap starts from, and its keys. A flap first
        // met waits, leaning back.
        type Track = (f64, Vec<(f64, f64)>);
        let mut tracks: BTreeMap<usize, Track> = BTreeMap::new();
        fn get(tracks: &mut BTreeMap<usize, Track>, f: usize) -> &mut Track {
            tracks.entry(f).or_insert_with(|| (0.0, vec![(0.0, -TUCK)]))
        }
        get(&mut tracks, first).1[0].1 = 0.0;
        get(&mut tracks, (first + n - 1) % n).1[0].1 = PI as f64;
        let pi = PI as f64;
        // To 10 µs, so a step's end and the next one's start — the same
        // moment by different sums — are one key, not two.
        let at = |t: f64| (t * 1e5).round() / 1e5;
        for &(s, g) in steps {
            let (half, end, past) = (at(s + step / 2.0), at(s + step), at(s + 1.5 * step));
            let s = at(s);
            let top = get(&mut tracks, (g + 1) % n);
            top.1.push((s, top.0));
            let fall = get(&mut tracks, g);
            let b = fall.0;
            // Gravity's π·p², as two straight pieces: too quick to tell apart.
            fall.1.extend([(s, b), (half, b + pi / 4.0), (end, b + pi)]);
            let under = get(&mut tracks, (g + n - 1) % n);
            let u = under.0;
            under.1.extend([
                (half, u + pi),
                (end, u + pi + TUCK),
                (past, u + 2.0 * pi - TUCK),
            ]);
            under.0 = u + 2.0 * pi;
        }
        let mut times: Vec<f64> = tracks
            .values()
            .flat_map(|(_, keys)| keys.iter().map(|k| k.0))
            .chain([0.0, end])
            // Nothing after the end: the pose there is interpolated, and a
            // key past it would stretch the drum's loop again.
            .filter(|&t| t <= end)
            .collect();
        times.sort_by(f64::total_cmp);
        times.dedup();
        let angles = tracks
            .values_mut()
            .map(|(_, keys)| {
                keys.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut i = 0;
                times
                    .iter()
                    .map(|&t| {
                        while i + 1 < keys.len() && keys[i + 1].0 <= t {
                            i += 1;
                        }
                        let (t0, a0) = keys[i];
                        match keys.get(i + 1) {
                            Some(&(t1, a1)) if t > t0 => a0 + (a1 - a0) * (t - t0) / (t1 - t0),
                            _ => a0,
                        }
                    })
                    .collect()
            })
            .collect();
        Self {
            glyphs: tracks.into_keys().collect(),
            times,
            angles,
        }
    }

    /// Makes `drum` (at `path`) a `SkelRoot`, its `Flaps` mesh skinned two
    /// quads a joint, with a `Skel` beside it; `rate` is time codes a second.
    fn skin(self, drum: &mut UsdPrim, path: &str, rate: f64) {
        drum.type_name = "SkelRoot".into();
        let n = self.glyphs.len();
        // Joint names unique across the file: SceneKit (and so Keynote)
        // matches animations to skeletons by joint name, so drums sharing
        // `Flap_0`… each played every drum's turns.
        let drum_name = drum.name.clone();
        let mesh = drum
            .children
            .iter_mut()
            .find(|p| p.name == "Flaps")
            .expect("the drum's mesh");
        let per_vertex = |mut p: UsdProperty| {
            p.metadata.push(("elementSize".into(), UsdValue::Int(1)));
            p.metadata
                .push(("interpolation".into(), UsdValue::Token("vertex".into())));
            p
        };
        mesh.properties.push(per_vertex(attribute(
            "int[]",
            "primvars:skel:jointIndices",
            // The spare point rides on the first joint.
            UsdValue::Array(
                (0..8 * n + 1)
                    .map(|v| UsdValue::Int((v / 8 % n) as i128))
                    .collect(),
            ),
        )));
        mesh.properties.push(per_vertex(attribute(
            "float[]",
            "primvars:skel:jointWeights",
            UsdValue::Array(vec![UsdValue::Float(1.0); 8 * n + 1]),
        )));
        let skeleton = format!("{path}/Skel");
        mesh.properties
            .push(relationship("skel:skeleton", &skeleton));
        match mesh
            .metadata
            .iter_mut()
            .find(|(k, _)| k == "prepend apiSchemas")
        {
            Some((_, UsdValue::Array(schemas))) => {
                schemas.insert(0, UsdValue::Token("SkelBindingAPI".into()))
            }
            _ => mesh.metadata.push((
                "prepend apiSchemas".into(),
                UsdValue::Array(vec![UsdValue::Token("SkelBindingAPI".into())]),
            )),
        }

        let tuple = |v: &[f64]| UsdValue::Tuple(v.iter().map(|&x| UsdValue::Float(x)).collect());
        let joints = || {
            UsdValue::Array(
                self.glyphs
                    .iter()
                    .map(|g| UsdValue::Token(format!("{drum_name}_Flap_{g}")))
                    .collect(),
            )
        };
        let identity = UsdValue::Tuple(
            (0..4)
                .map(|r| tuple(&std::array::from_fn::<f64, 4, _>(|c| (r == c) as u8 as f64)))
                .collect(),
        );
        let identities = || UsdValue::Array(vec![identity.clone(); n]);
        // The turn is about x: (cos ½θ, sin ½θ, 0, 0), real part first.
        let rotations = UsdValue::TimeSamples(
            self.times
                .iter()
                .enumerate()
                .map(|(i, &t)| {
                    let turns = self
                        .angles
                        .iter()
                        .map(|a| tuple(&[(a[i] / 2.0).cos(), (a[i] / 2.0).sin(), 0.0, 0.0]))
                        .collect();
                    (t * rate, UsdValue::Array(turns))
                })
                .collect(),
        );
        let uniform = |mut p: UsdProperty| {
            p.uniform = true;
            p
        };
        let animation = UsdPrim {
            specifier: Specifier::Def,
            type_name: "SkelAnimation".into(),
            name: "Turns".into(),
            metadata: Vec::new(),
            properties: vec![
                uniform(attribute("token[]", "joints", joints())),
                attribute(
                    "float3[]",
                    "translations",
                    UsdValue::Array(vec![tuple(&[0.0; 3]); n]),
                ),
                attribute(
                    "half3[]",
                    "scales",
                    UsdValue::Array(vec![tuple(&[1.0; 3]); n]),
                ),
                attribute("quatf[]", "rotations", rotations),
            ],
            children: Vec::new(),
            variant_sets: Vec::new(),
        };
        drum.children.push(UsdPrim {
            specifier: Specifier::Def,
            type_name: "Skeleton".into(),
            name: "Skel".into(),
            metadata: vec![(
                "prepend apiSchemas".into(),
                UsdValue::Array(vec![UsdValue::Token("SkelBindingAPI".into())]),
            )],
            properties: vec![
                uniform(attribute("token[]", "joints", joints())),
                uniform(attribute("matrix4d[]", "bindTransforms", identities())),
                uniform(attribute("matrix4d[]", "restTransforms", identities())),
                relationship("skel:animationSource", &format!("{skeleton}/Turns")),
            ],
            children: vec![animation],
            variant_sets: Vec::new(),
        });
    }
}

#[cfg(feature = "usd")]
fn attribute(type_name: &str, name: &str, value: UsdValue) -> UsdProperty {
    UsdProperty {
        qualifier: String::new(),
        name: name.into(),
        type_name: type_name.into(),
        uniform: false,
        relationship: false,
        value,
        metadata: Vec::new(),
    }
}

#[cfg(feature = "usd")]
fn relationship(name: &str, target: &str) -> UsdProperty {
    UsdProperty {
        relationship: true,
        ..attribute("", name, UsdValue::Path(target.into()))
    }
}

#[cfg(not(feature = "usd"))]
fn usdz(_: &Options, _: &Glyphs, _: &str) {
    eprintln!("--usdz needs the USD writer: --features usd");
    std::process::exit(2);
}

fn main() {
    env_logger::init();
    let fail = |e: String| -> ! {
        eprintln!("{e}");
        std::process::exit(2);
    };
    let options = parse_args().unwrap_or_else(|e| fail(e));
    let glyphs = Glyphs::load(options.font.as_deref()).unwrap_or_else(|e| fail(e));
    if let Some((path, at)) = &options.still {
        still(&options, &glyphs, path, *at);
    } else if let Some(path) = &options.video {
        video(&options, &glyphs, path);
    } else if let Some(path) = &options.usdz {
        usdz(&options, &glyphs, path);
    } else {
        pollster::block_on(run(options, glyphs));
    }
}

async fn run(options: Options, glyphs: Glyphs) {
    let attributes = winit::window::Window::default_attributes()
        .with_title("threers — split-flap board")
        .with_inner_size(winit::dpi::LogicalSize::new(1400, 640));
    threers::sketch::run_window(attributes, move |window| {
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        let mut scene = Scene::new();
        stage(&mut scene);
        let mut board = Board::build(&mut scene, &options, &glyphs);

        let mut camera = PerspectiveCamera::new(FOV, view.aspect(), 0.1, 200.0);
        place(&mut camera, &board);

        // Made on the first save, at the window's size then.
        let mut saver: Option<(HeadlessRenderer, u32, u32)> = None;
        let mut saved = 0;

        let start = Instant::now();
        let win = window.clone();
        move |event, target| match event {
            Event::WindowEvent { event, window_id } if window_id == win.id() => match event {
                WindowEvent::CloseRequested => target.exit(),
                WindowEvent::Resized(s) => {
                    view.resize(s.width, s.height);
                    camera.set_aspect(view.aspect());
                    place(&mut camera, &board);
                }
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed
                        && matches!(&event.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("s")) =>
                {
                    let size = win.inner_size();
                    let (w, h) = (size.width.max(2), size.height.max(2));
                    if saver.as_ref().is_none_or(|s| (s.1, s.2) != (w, h)) {
                        saver = Some((headless(w, h), w, h));
                    }
                    let hr = &mut saver.as_mut().unwrap().0;
                    let rgba = hr.render_antialiased(&mut scene, &camera_for(&board, w, h));
                    saved += 1;
                    let path = format!("out/flipboard-{saved}.png");
                    write_file(&path, &encode_png(w, h, &rgba));
                    println!("saved {path}");
                }
                WindowEvent::RedrawRequested => {
                    board.update(&mut scene, start.elapsed().as_secs_f32());
                    view.render(&mut scene, &camera);
                    win.request_redraw();
                }
                _ => {}
            },
            _ => {}
        }
    });
}
