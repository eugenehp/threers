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

use threers::window::event::{ElementState, Event, WindowEvent};
use threers::window::keyboard::Key;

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
const CHARSET: &str =
    " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.:-/'>,!?&+()#%=*\"<@$\u{E000}\u{E001}\u{E002}\u{E003}\u{E004}\u{E005}\u{E006}\u{E0FF}";

/// The picture flap, last on every drum: each drum's shows its own piece of
/// `--image`, so a page of them, `{i}`, assembles the picture when the
/// board settles. Without a picture it is blank.
const IMAGE: char = '\u{E0FF}';

/// The flaps with a glyph on them; the rest of [`CHARSET`] are [`TILES`].
const GLYPHS: usize = 58;

/// Solid colour flaps after the glyphs, as real boards carry them, written
/// `{red}` and so on in the text: (name, sRGB). On the drum they are the
/// private-use characters from U+E000, in this order.
const TILES: [(&str, [f32; 3]); 7] = [
    ("red", [196.0, 38.0, 42.0]),
    ("orange", [232.0, 118.0, 34.0]),
    ("yellow", [238.0, 196.0, 42.0]),
    ("green", [38.0, 150.0, 78.0]),
    ("blue", [36.0, 104.0, 196.0]),
    ("violet", [126.0, 68.0, 176.0]),
    ("white", [236.0, 234.0, 226.0]),
];

/// Ink colours for the letters, written `{ink:red}…{ink}`: (name, sRGB),
/// ink k + 1 (0 is the style's own). The same as the web page's INKS.
const INKS: [(&str, [f32; 3]); 8] = [
    ("red", [222.0, 58.0, 52.0]),
    ("orange", [240.0, 140.0, 40.0]),
    ("yellow", [246.0, 206.0, 52.0]),
    ("green", [64.0, 186.0, 96.0]),
    ("blue", [70.0, 140.0, 230.0]),
    ("violet", [160.0, 100.0, 220.0]),
    ("white", [246.0, 244.0, 238.0]),
    ("black", [22.0, 22.0, 26.0]),
];

/// A letter's look is its ink and its background, the flap it is printed
/// on (each 0 for the style's own, else 1 + an [`INKS`] index), taken
/// together as one "ink" k = ink + [`INK_KINDS`] · background. A letter in
/// look k is its own character, U+E100 + [`SLOT`]·k + its place on the drum,
/// so layout and wrapping carry looks as they carry letters, and the board,
/// the atlas and a `.usdz` treat every look as an ink of its own.
const INK_BASE: u32 = 0xE100;
const SLOT: u32 = 72;
const INK_KINDS: usize = INKS.len() + 1;

/// The look of an ink and a background.
fn ink_look(ink: usize, paper: usize) -> usize {
    ink + INK_KINDS * paper
}

/// `c` (a drum character) in look `ink`; tiles and the picture have none,
/// and a blank has only a background.
fn inked(c: char, ink: usize) -> char {
    let g = char_index(c);
    let first = usize::from(ink / INK_KINDS == 0);
    if ink > 0 && g >= first && g < GLYPHS {
        char::from_u32(INK_BASE + SLOT * ink as u32 + g as u32).unwrap_or(c)
    } else {
        c
    }
}

/// An inked character's (place on the drum, look), if it is one.
fn ink_parts(c: char) -> Option<(usize, usize)> {
    let code = c as u32;
    let looks = MAX_PICTURES.max(INK_KINDS * INK_KINDS) as u32;
    (INK_BASE + SLOT..INK_BASE + SLOT * looks)
        .contains(&code)
        .then(|| {
            (
                ((code - INK_BASE) % SLOT) as usize,
                ((code - INK_BASE) / SLOT) as usize,
            )
        })
}

/// How many pictures a board can hold: the picture flap's "inks".
const MAX_PICTURES: usize = 16;

/// Picture `k` (from 0) on the picture flap: its "ink" is which picture, so
/// moving from one picture page to the next repaints the drums as a new ink
/// does (and swaps flaps in a `.usdz`). The first is plain [`IMAGE`].
fn picture_char(k: usize) -> char {
    if k == 0 {
        IMAGE
    } else {
        char::from_u32(INK_BASE + SLOT * k as u32 + CHARSET.chars().count() as u32 - 1)
            .unwrap_or(IMAGE)
    }
}

/// `{i}` or `{i:n}` (or `{image}`…) as the picture's number from 0, if `text` is one.
fn picture_token(text: &str) -> Option<usize> {
    let inner = text
        .strip_prefix('{')?
        .strip_suffix('}')?
        .to_ascii_lowercase();
    match inner.split_once(':') {
        None if inner == "i" || inner == "image" => Some(0),
        Some(("i" | "image", n)) => n.trim().parse::<usize>().ok().map(|n| n.max(1) - 1),
        _ => None,
    }
}

/// A drum character's place on the drum, and its ink (0: the style's).
fn glyph_of(c: char) -> (usize, usize) {
    ink_parts(c).unwrap_or((char_index(c), 0))
}

/// `{ink:red}` to `{ink}` (or the page's end): the letters between in that
/// ink; `{bg:blue}` to `{bg}`: printed on blue flaps, blanks too. Line
/// breaks and alignment marks pass through.
fn apply_ink(text: &str) -> String {
    let mut out = String::new();
    let (mut ink, mut paper) = (0, 0);
    let mut rest = text;
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        let kind = ["ink", "bg"].into_iter().find(|k| {
            lower.starts_with(&format!("{{{k}}}")) || lower.starts_with(&format!("{{{k}:"))
        });
        if let Some(kind) = kind
            && let Some(close) = rest.find('}')
        {
            let name = rest[1..close]
                .split_once(':')
                .map(|(_, n)| n.to_ascii_lowercase());
            let k = name.map_or(0, |n| {
                INKS.iter().position(|(i, _)| *i == n).map_or(0, |k| k + 1)
            });
            if kind == "ink" {
                ink = k;
            } else {
                paper = k;
            }
            rest = &rest[close + 1..];
            continue;
        }
        let c = rest.chars().next().unwrap();
        let look = ink_look(ink, paper);
        out.push(if look == 0 || matches!(c, '\n' | '|' | '[' | ']') {
            c
        } else if let Some((emoji, _)) = emoji_of(c) {
            // An emoji takes the background (an ink is nothing to it).
            emoji_char(&emoji, paper)
        } else {
            inked(drum_char(c), look)
        });
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The inks a board's pages use, the style's own first.
fn inks_used(pages: &[Vec<String>]) -> Vec<usize> {
    let mut inks: Vec<usize> = pages
        .iter()
        .flatten()
        // Letters' inks; a picture's number is no ink.
        .flat_map(|row| {
            row.chars()
                .map(glyph_of)
                .filter(|&(g, _)| g < GLYPHS)
                .map(|(_, ink)| ink)
        })
        .chain([0])
        .collect();
    inks.sort_unstable();
    inks.dedup();
    inks
}

/// `{red}`, `{green}`… as the colour tiles' characters; other braces stay.
fn colour_tiles(text: &str) -> String {
    let mut out = text.to_string();
    for (i, (name, _)) in TILES.iter().enumerate() {
        let tile = char::from_u32(0xE000 + i as u32).unwrap();
        out = out.replace(&format!("{{{name}}}"), &tile.to_string());
    }
    // `{i}` and `{i:n}` (or `{image}`, `{image:n}`), the pictures.
    let mut rest = out.as_str();
    let mut done = String::new();
    // (`{i` also starts `{ink:…}`: what isn't a picture passes through.)
    while let Some(open) = rest.find("{i") {
        done.push_str(&rest[..open]);
        let tail = &rest[open..];
        match tail
            .find('}')
            .and_then(|close| Some((close, picture_token(&tail[..=close])?)))
        {
            Some((close, k)) => {
                done.push(picture_char(k));
                rest = &tail[close + 1..];
            }
            None => {
                done.push('{');
                rest = &tail[1..];
            }
        }
    }
    done.push_str(rest);
    done
}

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
                       ({ink:red}…{ink} colours letters, {bg:blue}…{bg}
                       the flaps behind them)
  --file <path>        pages from a file, a line of --- between them (or
                       blank lines, in a file without one)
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
  --order <how>        the order drums start in when a page is sent: sweep
                       (from the top-left), rows (typewriter), columns,
                       rain (top down), centre (ripple out), edges (ripple
                       in), random, or together (default sweep)
  --travel <how>       how a drum gets to its new symbol: short (on through
                       the last few flaps before it, light exports), drum
                       (through every symbol, as a real board does; big
                       exports) or direct (one flip) (default short)
  --direct             the same as --travel direct
  --motion <how>       the whole board, like a cartoon: still, hover
                       (drifts and rocks), breathe, sway, hum (a fast buzz),
                       bounce (hops with squash and stretch), dance (bops to
                       a beat), wobble (jelly), shake, or medley (a move
                       a page) (default still);
                       exports fit it to the clip so loops close
  --amount <x>         how much it moves (default 1)
  --tempo <x>          how fast it moves (default 1)
  --react              a hop as each new page arrives
  --font <path[#i]>    a TrueType font instead of the dot font; #i picks a
                       face in a .ttc; sf, sf-rounded, sf-mono and
                       sf-compact name macOS's SF faces; mlfont (bold) or
                       mlfont-thin … mlfont-black the MIT Media Lab Font, once
                       installed (--features font)
  --weight <n>         a variable font's weight, 100–1000 (default 700)

export
  --still <png> [s]    one frame at s seconds (default: first page settled)
  --video <path>       .gif (--features gif), .mp4 / .webm / .apng
                       (--features native-codec)
  --seconds <s>        video length (default: one pass through the pages)
  --fps <n>            video frame rate (default 30, GIF 15)
  --size <WxH>         output size (default from the board's shape)
  --image <png|jpg>    a picture the board can flip to, a piece on each drum;
                       repeat for more (up to 16): a page that is just
                       {i}, {i:2}… shows each (added as last pages
                       if no page has them)
  --photo              a lens's vignette and film grain on stills, videos
                       and the window's S saves
  --sound              videos and .usdz also write the flaps' clatter as a
                       .wav beside them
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
    /// The `--file` the pages came from, read again each time round when
    /// it is their only source.
    watch: Option<String>,
    motion: Motion,
    order: String,
    travel: Travel,
    amount: f32,
    tempo: f32,
    react: bool,
    sound: bool,
    photo: bool,
    /// `--image`, decoded: width, height and RGBA, top row first.
    images: Vec<(u32, u32, Vec<u8>)>,
    /// A variable font's weight (`wght`).
    weight: f32,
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
        watch: None,
        motion: Motion::Still,
        order: "sweep".into(),
        travel: Travel::Short,
        amount: 1.0,
        tempo: 1.0,
        react: false,
        sound: false,
        photo: false,
        images: Vec::new(),
        weight: 700.0,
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
    // A file is watched only when its pages are the only ones.
    let mut sources = 0;
    fn value<T: std::str::FromStr>(flag: &str, v: Option<String>) -> Result<T, String> {
        let v = v.ok_or(format!("{flag} needs a value"))?;
        v.parse().map_err(|_| format!("{flag}: can't read {v:?}"))
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--page" => {
                o.pages.push(value("--page", args.next())?);
                sources += 1;
            }
            "--file" => {
                let path: String = value("--file", args.next())?;
                let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
                o.pages.extend(paragraphs(&text));
                o.watch = Some(path);
                sources += 1;
            }
            "--rows" => o.rows = value("--rows", args.next())?,
            "--cols" => o.cols = value("--cols", args.next())?,
            "--align" => o.align = Align::parse(&value::<String>("--align", args.next())?)?,
            "--valign" => o.valign = VAlign::parse(&value::<String>("--valign", args.next())?)?,
            "--center" | "--centre" => (o.align, o.valign) = (Align::Center, VAlign::Middle),
            "--pause" => o.pause = value("--pause", args.next())?,
            "--seamless" => o.seamless = true,
            "--order" => {
                o.order = value::<String>("--order", args.next())?;
                if !ORDERS.contains(&o.order.as_str()) {
                    return Err(format!("--order: one of {}", ORDERS.join(", ")));
                }
            }
            "--direct" => o.travel = Travel::Direct,
            "--travel" => {
                o.travel = match value::<String>("--travel", args.next())?.as_str() {
                    "short" => Travel::Short,
                    "drum" => Travel::Drum,
                    "direct" => Travel::Direct,
                    other => return Err(format!("--travel {other}: short, drum or direct")),
                }
            }
            "--motion" => o.motion = Motion::parse(&value::<String>("--motion", args.next())?)?,
            "--amount" => o.amount = value("--amount", args.next())?,
            "--tempo" => o.tempo = value("--tempo", args.next())?,
            "--react" => o.react = true,
            "--sound" => o.sound = true,
            "--photo" => o.photo = true,
            "--image" => {
                let path: String = value("--image", args.next())?;
                if o.images.len() == MAX_PICTURES {
                    return Err(format!("--image: a board holds {MAX_PICTURES} pictures"));
                }
                o.images.push(read_picture(&path)?);
            }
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
            "--weight" => o.weight = value("--weight", args.next())?,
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
    if o.tempo.is_nan() || o.tempo <= 0.0 {
        return Err("--tempo must be positive".into());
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
    if sources != 1 {
        o.watch = None;
    }
    // Each picture is a page at the end, so a clip ends on them, unless a
    // page already has a place for it: `{i}`, then `{i:2}`…
    if !o.images.is_empty() && o.pages.is_empty() {
        o.pages = DEFAULT_PAGES.iter().map(|s| s.to_string()).collect();
    }
    for k in 0..o.images.len() {
        let placed = o.pages.iter().any(|p| {
            let p = p.to_ascii_lowercase();
            let n = k + 1;
            [format!("{{i:{n}}}"), format!("{{image:{n}}}")]
                .iter()
                .any(|t| p.contains(t.as_str()))
                || (k == 0 && (p.contains("{i}") || p.contains("{image}")))
        });
        if !placed {
            o.pages.push(if k == 0 {
                "{i}".into()
            } else {
                format!("{{i:{}}}", k + 1)
            });
        }
    }
    if o.pages.is_empty() {
        o.pages = DEFAULT_PAGES.iter().map(|s| s.to_string()).collect();
    }
    Ok(o)
}

/// Pages from text: a line of `---` ends a page, and a blank line is then
/// an empty row; text without one splits on blank lines, as it used to.
/// Each page keeps its own line breaks. The same as the web page's
/// `paragraphs`.
fn paragraphs(text: &str) -> Vec<String> {
    let page_break = |l: &str| l.trim().len() >= 3 && l.trim().chars().all(|c| c == '-');
    if text.lines().any(page_break) {
        let mut pages = vec![Vec::new()];
        for line in text.lines() {
            if page_break(line) {
                pages.push(Vec::new());
            } else if let Some(page) = pages.last_mut() {
                page.push(line.trim_end());
            }
        }
        // Blank lines around a break are spacing, not rows. A page with
        // nothing on it is a blank screen, kept, but not one after a
        // closing break.
        let mut out: Vec<String> = pages
            .into_iter()
            .map(|p| {
                let start = p.iter().position(|l| !l.is_empty()).unwrap_or(p.len());
                let end = p
                    .iter()
                    .rposition(|l| !l.is_empty())
                    .map_or(start, |e| e + 1);
                p[start..end].join("\n")
            })
            .collect();
        if out.len() > 1 && out.last().is_some_and(String::is_empty) {
            out.pop();
        }
        return out;
    }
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

/// A PNG or JPEG file as (width, height, RGBA top row first).
fn read_picture(path: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("--image {path}: {e}"))?;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        #[cfg(feature = "jpeg")]
        {
            let img = threers::utils::jpeg::decode_jpeg(&bytes)
                .map_err(|e| format!("--image {path}: {e:?}"))?;
            return Ok((img.width, img.height, img.rgba));
        }
        #[cfg(not(feature = "jpeg"))]
        return Err(format!("--image {path}: JPEG needs the `jpeg` feature"));
    }
    let img =
        threers::utils::png::decode_png(&bytes).map_err(|e| format!("--image {path}: {e}"))?;
    Ok((img.width, img.height, img.rgba))
}

/// How many texels a picture placement may have, and all of them together.
const PICTURE_BUDGET: f32 = 3e6;
const PICTURES_CAP: f32 = 16e6;

/// The scale of each picture placement's tiles over a glyph's, in quarters
/// (¼ to 4×), from
/// how many cells it covers: a picture on one cell gets 4× the texels each
/// way, one across the whole board 1×, so a small picture is as sharp as a
/// big one. All together stay under [`PICTURES_CAP`], so the atlas fits a
/// GPU. The same as the web page's `pictureScales`.
fn picture_scales(cells: &[usize]) -> Vec<usize> {
    let per = (TEX_W * TEX_H) as f32;
    // In quarters: ¼ and ½ for a picture over many cells, which are small
    // on screen anyway, then 1× to 4×.
    const STEPS: [usize; 6] = [1, 2, 4, 8, 12, 16];
    let mut scales: Vec<usize> = cells
        .iter()
        // (0 cells: an emoji, drawn at 1×, taking none of the budget.)
        .map(|&m| match m {
            0 => 4,
            m => {
                let s = 4.0 * (PICTURE_BUDGET / (m as f32 * per)).sqrt();
                STEPS
                    .into_iter()
                    .rev()
                    .find(|&q| q as f32 <= s)
                    .unwrap_or(1)
            }
        })
        .collect();
    let total = |scales: &[usize]| -> f32 {
        cells
            .iter()
            .zip(scales)
            .map(|(&m, &q)| m as f32 * (q * q) as f32 / 16.0 * per)
            .sum()
    };
    while total(&scales) > PICTURES_CAP && scales.iter().any(|&q| q > 1) {
        let most = scales.iter().copied().max().unwrap_or(1);
        if let Some(q) = scales.iter_mut().find(|q| **q == most) {
            *q = STEPS.into_iter().rev().find(|&s| s < most).unwrap_or(1);
        }
    }
    scales
}

/// A picture cut into the cells of its region (`[r0, c0, r1, c1]`): scaled
/// to cover the region, cropping what doesn't fit, then each cell's
/// flap-sized piece in reading order, RGBA top row first, `scale` × TEX_W
/// by `scale` × TEX_H. The gaps between cells take their share, as on a
/// real board. The same as the web page's `pictureSlices`.
fn picture_slices(
    image: &(u32, u32, Vec<u8>),
    region: [usize; 4],
    quarters: usize,
) -> Vec<Vec<u8>> {
    let [r0, c0, r1, c1] = region;
    let (tw, th) = (quarters * TEX_W / 4, quarters * TEX_H / 4);
    let (iw, ih, rgba) = (image.0 as f32, image.1 as f32, &image.2);
    let (ux, uy) = (tw as f32 / CELL_W, th as f32 / CELL_H);
    let (w, h) = (
        (c1 - c0 + 1) as f32 * PITCH_X * ux,
        (r1 - r0 + 1) as f32 * PITCH_Y * uy,
    );
    let k = (w / iw).max(h / ih);
    let (ox, oy) = ((w - iw * k) / 2.0, (h - ih * k) / 2.0);
    let (gx, gy) = ((PITCH_X - CELL_W) / 2.0 * ux, (PITCH_Y - CELL_H) / 2.0 * uy);
    // Bilinear, from the picture's pixels.
    let sample = |x: f32, y: f32| -> [u8; 4] {
        let (x, y) = (
            (x - 0.5).clamp(0.0, iw - 1.0),
            (y - 0.5).clamp(0.0, ih - 1.0),
        );
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = (
            (x0 + 1).min(image.0 as usize - 1),
            (y0 + 1).min(image.1 as usize - 1),
        );
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: usize, y: usize, c: usize| rgba[(y * image.0 as usize + x) * 4 + c] as f32;
        std::array::from_fn(|c| {
            let top = at(x0, y0, c) * (1.0 - fx) + at(x1, y0, c) * fx;
            let bottom = at(x0, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
            (top * (1.0 - fy) + bottom * fy).round() as u8
        })
    };
    let mut slices = Vec::new();
    for r in r0..=r1 {
        for c in c0..=c1 {
            let (x0, y0) = (
                (c - c0) as f32 * PITCH_X * ux + gx,
                (r - r0) as f32 * PITCH_Y * uy + gy,
            );
            let mut px = Vec::with_capacity(tw * th * 4);
            for y in 0..th {
                for x in 0..tw {
                    let (bx, by) = (x0 + x as f32 + 0.5, y0 + y as f32 + 0.5);
                    px.extend(sample((bx - ox) / k, (by - oy) / k));
                }
            }
            slices.push(px);
        }
    }
    slices
}

/// A picture's place: which picture, and the cells it fills (`[r0, c0, r1,
/// c1]`, inclusive).
type Placement = (usize, [usize; 4]);

/// Each place a picture is shown: on each page, the rectangle of cells that
/// show picture j becomes a placement of its own, cut to fit that rectangle,
/// so one picture can fill a block on one page and the whole board on
/// another. The pages come back with each picture cell naming its placement
/// (as its "ink"), and the placements in order. The same as the web page's
/// `placePictures`.
fn place_pictures(pages: Vec<Vec<String>>) -> (Vec<Vec<String>>, Vec<Placement>) {
    let image = CHARSET.chars().count() - 1;
    // Cells showing a picture group by picture; an emoji is a cell of its own.
    let group = |j: usize, r: usize, c: usize| (j, (j >= EMOJI_SOURCE).then_some((r, c)));
    let mut placements: Vec<Placement> = Vec::new();
    let pages = pages
        .into_iter()
        .map(|page| {
            type Group = (usize, Option<(usize, usize)>);
            let mut boxes: Vec<(Group, [usize; 4])> = Vec::new();
            for (r, row) in page.iter().enumerate() {
                for (c, ch) in row.chars().enumerate() {
                    let (g, j) = glyph_of(ch);
                    if g != image {
                        continue;
                    }
                    let key = group(j, r, c);
                    match boxes.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, b)) => *b = [b[0].min(r), b[1].min(c), b[2].max(r), b[3].max(c)],
                        None => boxes.push((key, [r, c, r, c])),
                    }
                }
            }
            if boxes.is_empty() {
                return page;
            }
            let at: Vec<(Group, usize)> = boxes
                .into_iter()
                .map(|(key, region)| {
                    let placement = (key.0, region);
                    let id = placements
                        .iter()
                        .position(|p| *p == placement)
                        .unwrap_or_else(|| {
                            if placements.len() < MAX_PLACEMENTS {
                                placements.push(placement);
                                placements.len() - 1
                            } else {
                                0
                            }
                        });
                    (key, id)
                })
                .collect();
            page.into_iter()
                .enumerate()
                .map(|(r, row)| {
                    row.chars()
                        .enumerate()
                        .map(|(c, ch)| match glyph_of(ch) {
                            (g, j) if g == image => {
                                let key = group(j, r, c);
                                picture_char(
                                    at.iter().find(|(k, _)| *k == key).map_or(0, |&(_, id)| id),
                                )
                            }
                            _ => ch,
                        })
                        .collect()
                })
                .collect()
        })
        .collect();
    (pages, placements)
}

/// How many places pictures and emoji can be shown in, over all the pages.
const MAX_PLACEMENTS: usize = 80;

/// Emoji: each one met becomes a picture of its own, drawn from the
/// system's colour emoji font on a flap (see [`emoji_tile`]), its number
/// [`EMOJI_SOURCE`] on in the pictures' "ink" so it never meets the
/// pictures given; the board only has to place it. The same as the web
/// page's.
const EMOJI_SOURCE: usize = 40;

/// Every emoji met, with the background it is on (0: the style's flap).
static EMOJIS: std::sync::Mutex<Vec<(String, usize)>> = std::sync::Mutex::new(Vec::new());

/// The character for an emoji on a background.
fn emoji_char(emoji: &str, paper: usize) -> char {
    let mut all = EMOJIS.lock().unwrap_or_else(|e| e.into_inner());
    let k = match all.iter().position(|(e, p)| e == emoji && *p == paper) {
        Some(k) => k,
        None if all.len() < MAX_PLACEMENTS - EMOJI_SOURCE => {
            all.push((emoji.to_string(), paper));
            all.len() - 1
        }
        None => return ' ',
    };
    picture_char(EMOJI_SOURCE + k)
}

/// The emoji (and its background) a picture character stands for, if it is
/// one.
fn emoji_of(c: char) -> Option<(String, usize)> {
    let (g, j) = glyph_of(c);
    if g != CHARSET.chars().count() - 1 || j < EMOJI_SOURCE {
        return None;
    }
    EMOJIS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(j - EMOJI_SOURCE)
        .cloned()
}

/// Whether `c` starts an emoji: the pictographic blocks, and the few older
/// symbols that are emoji too.
fn pictographic(c: char) -> bool {
    matches!(c as u32,
        0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2300..=0x23FF | 0x2B00..=0x2BFF
            | 0x2190..=0x21FF | 0x3030 | 0x303D | 0x3297 | 0x3299
            | 0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139)
}

/// Text with each emoji (with its variation selector, skin tone, joined
/// parts and tags, or a pair of flag letters) as its picture's character.
fn emojify(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let flag = |c: char| (0x1F1E6..=0x1F1FF).contains(&(c as u32));
    while i < chars.len() {
        let c = chars[i];
        // A keycap: a digit, # or *, its variation selector, and the cap.
        let cap = |k: usize| chars.get(k) == Some(&'\u{20E3}');
        if matches!(c, '0'..='9' | '#' | '*')
            && (cap(i + 1) || (chars.get(i + 1) == Some(&'\u{FE0F}') && cap(i + 2)))
        {
            let end = if cap(i + 1) { i + 2 } else { i + 3 };
            let emoji: String = chars[i..end].iter().collect();
            out.push(emoji_char(&emoji, 0));
            i = end;
            continue;
        }
        if !pictographic(c) {
            // Selectors and joiners left over from a sequence show nothing.
            if !matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{200D}' | '\u{20E3}') {
                out.push(c);
            }
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        if flag(c) {
            if i < chars.len() && flag(chars[i]) {
                i += 1;
            }
        } else {
            while i < chars.len() {
                match chars[i] as u32 {
                    0xFE0F | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F => i += 1,
                    0x200D if i + 1 < chars.len() && pictographic(chars[i + 1]) => i += 2,
                    _ => break,
                }
            }
        }
        let emoji: String = chars[start..i].iter().collect();
        out.push(emoji_char(&emoji, 0));
    }
    out
}

/// An emoji on a flap: the background (or the style's flap colour), the
/// emoji most of a flap wide across the slit, RGBA top row first, TEX_W ×
/// TEX_H, for the atlas to print as a picture. Drawn from the system's
/// colour emoji font (Apple Color Emoji, or Noto Color Emoji on Linux) with
/// the `font` feature; a blank flap without one.
fn emoji_tile(emoji: &str, paper: usize, style: &Style) -> Vec<u8> {
    let flap = if paper > 0 {
        INKS[paper - 1].1
    } else {
        style.flap
    };
    #[cfg_attr(not(feature = "font"), allow(unused_mut))]
    let mut px: Vec<u8> = std::iter::repeat_n(
        [flap[0] as u8, flap[1] as u8, flap[2] as u8, 255],
        TEX_W * TEX_H,
    )
    .flatten()
    .collect();
    #[cfg(feature = "font")]
    if let Some((w, h, rgba)) = emoji_picture(emoji) {
        // Most of the flap's width, centred, bilinear and blended over.
        let k = (TEX_W as f32 * 0.95) / w.max(h) as f32;
        let (dw, dh) = (w as f32 * k, h as f32 * k);
        let (ox, oy) = ((TEX_W as f32 - dw) / 2.0, (TEX_H as f32 - dh) / 2.0);
        for y in 0..TEX_H {
            for x in 0..TEX_W {
                let (sx, sy) = (
                    (x as f32 + 0.5 - ox) / k - 0.5,
                    (y as f32 + 0.5 - oy) / k - 0.5,
                );
                if sx < -0.5 || sy < -0.5 || sx > w as f32 - 0.5 || sy > h as f32 - 0.5 {
                    continue;
                }
                let (sx, sy) = (sx.clamp(0.0, w as f32 - 1.0), sy.clamp(0.0, h as f32 - 1.0));
                let (x0, y0) = (sx.floor() as usize, sy.floor() as usize);
                let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
                // Premultiplied, so a transparent edge doesn't darken.
                let at = |x: usize, y: usize| {
                    let o = (y * w + x) * 4;
                    let a = rgba[o + 3] as f32 / 255.0;
                    [
                        rgba[o] as f32 * a,
                        rgba[o + 1] as f32 * a,
                        rgba[o + 2] as f32 * a,
                        a,
                    ]
                };
                let (p00, p10, p01, p11) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
                let s: [f32; 4] = std::array::from_fn(|i| {
                    (p00[i] * (1.0 - fx) + p10[i] * fx) * (1.0 - fy)
                        + (p01[i] * (1.0 - fx) + p11[i] * fx) * fy
                });
                let o = (y * TEX_W + x) * 4;
                for i in 0..3 {
                    px[o + i] = (s[i] + px[o + i] as f32 * (1.0 - s[3]))
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    #[cfg(not(feature = "font"))]
    let _ = emoji;
    px
}

/// An emoji's picture from the system's colour emoji font, shaped so skin
/// tones, flags and joined emoji come out as the one glyph they are: (width,
/// height, RGBA top row first).
#[cfg(feature = "font")]
fn emoji_picture(emoji: &str) -> Option<(usize, usize, Vec<u8>)> {
    use std::sync::OnceLock;
    use threers::font::{color, shape, Face, Size};
    static FACE: OnceLock<Option<Face>> = OnceLock::new();
    let face = FACE
        .get_or_init(|| {
            [
                "/System/Library/Fonts/Apple Color Emoji.ttc",
                "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
                "/usr/share/fonts/noto/NotoColorEmoji.ttf",
                "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
            ]
            .iter()
            .find_map(|p| Face::new(std::fs::read(p).ok()?, 0).ok())
        })
        .as_ref()?;
    const PPEM: f32 = 160.0;
    let size = Size::char_size(face, 0, (PPEM * 64.0) as i64, 72, 72);
    let glyph = shape(face, &size, emoji).ok()?.first()?.glyph;
    match color::glyph(face, glyph, PPEM)? {
        color::Color::Bitmap(b) => {
            let img = threers::utils::png::decode_png(b.png).ok()?;
            Some((img.width as usize, img.height as usize, img.rgba))
        }
        color::Color::Layers(_) => None,
    }
}

/// Seconds since 1970, now.
fn wall_clock() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Local time at `epoch` seconds since 1970, through the C library on Unix
/// (which knows the time zone), UTC elsewhere.
mod clock {
    /// Hour, minute, day of the month (1–31), month (0–11), weekday (0 is
    /// Sunday).
    pub struct Local {
        pub hour: u32,
        pub minute: u32,
        pub day: u32,
        pub month: u32,
        pub weekday: u32,
    }

    #[cfg(unix)]
    #[repr(C)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
        gmtoff: std::ffi::c_long,
        zone: *const std::ffi::c_char,
    }

    #[cfg(unix)]
    unsafe extern "C" {
        fn localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm;
        fn mktime(tm: *mut Tm) -> i64;
    }

    #[cfg(unix)]
    pub fn local(epoch: f64) -> Local {
        let t = epoch.floor() as i64;
        // SAFETY: localtime_r only writes the struct it is given, and the
        // struct matches the C library's on macOS and Linux.
        let mut tm: Tm = unsafe { std::mem::zeroed() };
        unsafe { localtime_r(&t, &mut tm) };
        Local {
            hour: tm.hour as u32,
            minute: tm.min as u32,
            day: tm.mday as u32,
            month: tm.mon as u32,
            weekday: tm.wday as u32,
        }
    }

    /// `2026-12-31T23:59` (seconds optional), in local time, as seconds
    /// since 1970.
    #[cfg(unix)]
    pub fn parse(text: &str) -> Option<f64> {
        let [y, mo, d, h, mi, s] = fields(text)?;
        // SAFETY: as above; mktime reads and normalises the struct.
        let mut tm: Tm = unsafe { std::mem::zeroed() };
        (tm.year, tm.mon, tm.mday, tm.hour, tm.min, tm.sec, tm.isdst) =
            (y - 1900, mo - 1, d, h, mi, s, -1);
        let t = unsafe { mktime(&mut tm) };
        (t != -1).then_some(t as f64)
    }

    #[cfg(not(unix))]
    pub fn local(epoch: f64) -> Local {
        let secs = epoch.floor() as i64;
        let days = secs.div_euclid(86_400);
        let (_, m, d) = civil(days);
        let of_day = secs.rem_euclid(86_400);
        Local {
            hour: (of_day / 3600) as u32,
            minute: (of_day / 60 % 60) as u32,
            day: d,
            month: m - 1,
            weekday: (days + 4).rem_euclid(7) as u32,
        }
    }

    #[cfg(not(unix))]
    pub fn parse(text: &str) -> Option<f64> {
        let [y, mo, d, h, mi, s] = fields(text)?;
        let days = days_from_civil(y as i64, mo as u32, d as u32);
        Some((days * 86_400 + h as i64 * 3600 + mi as i64 * 60 + s as i64) as f64)
    }

    fn fields(text: &str) -> Option<[i32; 6]> {
        let (date, time) = text
            .trim()
            .split_once('T')
            .unwrap_or((text.trim(), "00:00"));
        let mut d = date.split('-').map(|v| v.parse::<i32>().ok());
        let mut t = time.split(':').map(|v| v.parse::<i32>().ok());
        Some([
            d.next()??,
            d.next()??,
            d.next()??,
            t.next()??,
            t.next().flatten().unwrap_or(0),
            t.next().flatten().unwrap_or(0),
        ])
    }

    #[cfg(not(unix))]
    fn civil(days: i64) -> (i64, u32, u32) {
        // Howard Hinnant's civil_from_days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    }

    #[cfg(not(unix))]
    fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let mp = (m as i64 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

/// Whether text has live tokens in it (see [`expand_live`]).
fn has_live(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["{time}", "{date}", "{day}", "{countdown:"]
        .iter()
        .any(|t| lower.contains(t))
}

/// Live text: `{time}` (14:05), `{date}` (DEC 12), `{day}` (SATURDAY) and
/// `{countdown:2026-12-31T23:59}` (2D 04:12, or 04:12 under a day — no
/// seconds: a drum only turns forward, so every second down would be a turn
/// of the whole drum, longer than a second), at `now` seconds since 1970, in
/// local time. The same as the web page's `expandLive`.
fn expand_live(text: &str, now: f64) -> String {
    const MONTHS: [&str; 12] = [
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    const DAYS: [&str; 7] = [
        "SUNDAY",
        "MONDAY",
        "TUESDAY",
        "WEDNESDAY",
        "THURSDAY",
        "FRIDAY",
        "SATURDAY",
    ];
    let local = clock::local(now);
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let token = &after[..close];
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "time" => out.push_str(&format!("{:02}:{:02}", local.hour, local.minute)),
            "date" => out.push_str(&format!(
                "{} {}",
                MONTHS[local.month as usize % 12],
                local.day
            )),
            "day" => out.push_str(DAYS[local.weekday as usize % 7]),
            _ if lower.starts_with("countdown:") => {
                if let Some(target) = clock::parse(&token["countdown:".len()..]) {
                    let left = (target - now).max(0.0) as u64;
                    let (d, h, m) = (left / 86_400, left / 3600 % 24, left / 60 % 60);
                    out.push_str(&if d > 0 {
                        format!("{d}D {h:02}:{m:02}")
                    } else {
                        format!("{h:02}:{m:02}")
                    });
                }
            }
            // Not ours (a colour tile, say): left as written.
            _ => out.push_str(&rest[open..open + close + 2]),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// A file name from the text's first sentence, dashed — `DEPARTURES   12:40`
/// becomes `departures-12-40` — so saves of different boards tell apart.
/// The sentence ends at `.`, `!` or `?` before a space, or at a line break
/// or `|`; alignment marks are dropped, and so is anything past 60
/// characters (at a dash). `flipboard` when there are no letters or digits.
/// The web page's `fileStem` does the same, and also drops accents.
fn file_stem(pages: &[String]) -> String {
    let first = pages
        .iter()
        .flat_map(|p| p.split(['\n', '|']))
        .map(|l| Align::marked(l).map_or(l, |(_, rest)| rest))
        .map(colour_tiles)
        .find(|l| l.chars().any(char::is_alphanumeric))
        .unwrap_or_default();
    let first = first.as_str();
    let mut sentence = first;
    for (i, c) in first.char_indices() {
        let next = first[i + c.len_utf8()..].chars().next();
        if matches!(c, '.' | '!' | '?') && next.is_none_or(char::is_whitespace) {
            sentence = &first[..i];
            break;
        }
    }
    let mut stem = String::new();
    for c in sentence.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            stem.push(c);
        } else if !stem.is_empty() && !stem.ends_with('-') {
            stem.push('-');
        }
    }
    let mut stem = stem.trim_end_matches('-').to_string();
    if stem.chars().count() > 60 {
        stem = stem.chars().take(60).collect();
        if let Some(dash) = stem.rfind('-') {
            stem.truncate(dash);
        }
    }
    if stem.is_empty() {
        "flipboard".into()
    } else {
        stem
    }
}

/// What a drum shows for `c`: capitals for lowercase, the plain forms of
/// typographic quotes and dashes, and a blank for anything it doesn't carry.
fn drum_char(c: char) -> char {
    if ink_parts(c).is_some() {
        return c;
    }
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
        // A page that is only `{i}` is the picture across the whole board.
        if let Some(k) = picture_token(page.trim()) {
            boards.push(vec![picture_char(k).to_string().repeat(cols); rows]);
            continue;
        }
        // Each line, its alignment, and whether it was marked (a marked
        // blank row is meant, so it stays even at the end of a page).
        let mut lines: Vec<(String, Align, bool)> = Vec::new();
        let page = apply_ink(&emojify(page));
        for hard in page.split(['\n', '|']) {
            let marked = Align::marked(hard).is_some();
            let (how, hard) = Align::marked(hard).unwrap_or((align, hard));
            let hard: String = colour_tiles(hard).chars().map(drum_char).collect();
            let hard = hard.trim_end();
            if hard.chars().count() <= cols {
                lines.push((hard.to_string(), how, marked));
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
                        lines.push((std::mem::take(&mut line), how, marked));
                    } else {
                        lines.push((word.drain(..cols).collect(), how, marked));
                    }
                }
            }
            if !line.is_empty() {
                lines.push((line, how, marked));
            }
        }
        while lines.len() > 1 && lines.last().is_some_and(|l| l.0.is_empty() && !l.2) {
            lines.pop();
        }
        for chunk in lines.chunks(rows) {
            let mut board: Vec<String> = chunk
                .iter()
                .map(|(line, how, _)| {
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

/// A flap as the card is designed (its corners, bevel, wear and grain are
/// sized in these texels), and as it is drawn: [`DETAIL`] times finer each
/// way, the card's shading sampled between its texels and the letters drawn
/// at the full size. The same as the web page.
const BASE_W: usize = 96;
const BASE_H: usize = 144;
const DETAIL: usize = 2;
const TEX_W: usize = BASE_W * DETAIL;
const TEX_H: usize = BASE_H * DETAIL;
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
#[derive(Clone, Copy)]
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
    /// down), `seed` picks the tile's own grain. Returns the colour (sRGB
    /// 0–255), the surface's height in texels — a card bowed a little across
    /// its width, bevelled at its edges, its ink printed just proud of it,
    /// grained — for the normal map, and its roughness, the ink glossier
    /// than the matte plastic.
    fn flap_texel(
        &self,
        cover: f32,
        x: f32,
        y: f32,
        seed: u32,
        paint: Option<[f32; 3]>,
    ) -> ([u8; 3], f32, f32) {
        // (`x`, `y` in the card's own texels, 0–BASE_H down; in between
        // for a finer tile, see [`card_at`].)
        const BASE_HALF: usize = BASE_H / 2;
        // A colour tile is its colour all over; a glyph's flap the style's.
        let glyph = seed as usize / 2;
        let flap = TILES
            .get(glyph.wrapping_sub(GLYPHS))
            .map_or(self.flap, |t| t.1);
        let flap = paint.unwrap_or(flap);
        let half = usize::from(y >= BASE_HALF as f32);
        let ly = y - (half * BASE_HALF) as f32 + 0.5;
        let (fx, hh, w) = (x + 0.5, BASE_HALF as f32, BASE_W as f32);
        let (xi, yi) = (x as u32, y as u32);
        let wear = 1.0 - 0.18 * hash(xi >> 1, yi >> 1, seed + 2000).powi(2);
        // Use: each flap's plastic a shade apart, its print a little faded,
        // the odd faint scratch, dust gathering at its edges.
        let tone = 1.0 + 0.05 * (hash(seed, 0, 5000) - 0.5);
        let fade = 1.0 - 0.12 * hash(seed, 1, 5000).powi(3);
        let c = cover * wear * fade;
        let rim = 1.0 - 0.25 * (((y + 0.5) / BASE_H as f32 - 0.5).abs() * 2.0).powi(4);
        let side = 1.0 - 0.1 * ((fx / w - 0.5).abs() * 2.0).powi(8);
        let to_slit = if half == 0 { hh - ly } else { ly };
        let slit = 1.0 - if half == 0 { 0.18 } else { 0.4 } * (-to_slit / 3.0).exp();
        let grain =
            1.0 + 0.06 * (hash(xi, yi, seed) - 0.5) + 0.03 * (hash(0, yi, seed + 1000) - 0.5);
        let scratch = {
            // One faint diagonal line on about a third of the flaps.
            let (a, b) = (hash(seed, 2, 5000), hash(seed, 3, 5000));
            let d = (fx * (b - 0.5) * 0.8 + ly - a * hh).abs();
            if hash(seed, 4, 5000) < 0.35 && d < 0.6 {
                0.93
            } else {
                1.0
            }
        };
        let edge_d = fx.min(w - fx).min(ly).min(hh - ly);
        let dust = 1.0 - 0.06 * (-edge_d / 4.0).exp() * hash(xi >> 2, yi >> 2, seed + 6000);
        let shade = rim * side * slit * grain * tone * scratch * dust;
        // Corners: round at the flap's outer edge, barely at the slit.
        let near_top = ly < hh / 2.0;
        let r = if near_top == (half == 0) { 7.0 } else { 3.0 };
        let (rx, ry) = (r - fx.min(w - fx), r - ly.min(hh - ly));
        let inside = if rx > 0.0 && ry > 0.0 {
            (r - rx.hypot(ry) + 0.5).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let rgb = std::array::from_fn(|k| {
            let frame = ((self.frame >> (16 - 8 * k)) & 255) as f32;
            let card = (flap[k] + (self.ink[k] - flap[k]) * c) * shade;
            (card * inside + frame * 0.45 * (1.0 - inside)).min(255.0) as u8
        });
        let edge = fx.min(w - fx).min(ly).min(hh - ly);
        let bevel = if edge < 3.0 {
            1.5 * (1.0 - edge / 3.0).powi(2)
        } else {
            0.0
        };
        let bow = 2.0 * (1.0 - ((fx / w - 0.5) * 2.0).powi(2));
        let height = (bow - bevel + 0.5 * c + 0.15 * (hash(xi, yi, seed + 3000) - 0.5)) * inside
            - 2.0 * (1.0 - inside);
        let plastic = 0.62 * (1.0 + 0.1 * (hash(xi >> 1, yi >> 1, seed + 4000) - 0.5));
        let rough = (plastic + (0.36 - plastic) * c) * inside + 0.85 * (1.0 - inside);
        (rgb, height, rough)
    }
}

/// A fine texel's place on the card, for [`Style::flap_texel`]: `px`, `py`
/// count texels of a tile `scale` times finer than the card (`py` from the
/// top of the whole flap), kept on its own half's side of the slit. The same
/// as the web page's `cardAt`.
fn card_at(px: usize, py: usize, scale: f32, half: usize) -> (f32, f32) {
    let s = scale;
    let y = (py as f32 + 0.5) / s - 0.5;
    let half_h = (BASE_H / 2) as f32;
    let y = if half == 1 {
        y.max(half_h)
    } else {
        y.min(half_h - 1e-3)
    };
    ((px as f32 + 0.5) / s - 0.5, y)
}

/// Colour, normal and roughness pixels (RGBA, top row first) as the flaps'
/// textures.
fn atlas_maps(w: usize, h: usize, [color, normal, rough]: [Vec<u8>; 3]) -> AtlasMaps {
    // DataTexture rows run bottom-up, as in three.js.
    let image = |px: Vec<u8>, format: TextureFormat| {
        let mut data = Vec::with_capacity(px.len());
        for row in px.chunks(w * 4).rev() {
            data.extend_from_slice(row);
        }
        Arc::new(DataTexture::new(w as u32, h as u32, format, data))
    };
    AtlasMaps {
        color: image(color, TextureFormat::Rgba8UnormSrgb),
        normal: image(normal, TextureFormat::Rgba8Unorm),
        rough: image(rough, TextureFormat::Rgba8Unorm),
    }
}

/// The one material every flap shares, on its maps.
fn flap_material(maps: AtlasMaps) -> Arc<Material> {
    let mut material = StandardMaterial::new(Color::WHITE)
        .with_map(maps.color)
        .with_normal_map(maps.normal)
        .with_roughness_map(maps.rough)
        .with_roughness(ROUGHNESS);
    material.side = 2;
    Arc::new(Material::from(material))
}

/// Only the tiles the flaps' UVs use, packed into a small atlas of their
/// own, and the UVs moved to match: a `.usdz` carries the flaps its drums
/// show rather than the board's whole atlas (every symbol in every look,
/// every picture's every piece). `uvs` holds each drum's UVs, a quad's four
/// corners (u0 vt, u1 vt, u0 vb, u1 vb) after another, and anything after
/// the last whole quad left as it is. Returns the packed atlas's size and
/// pixels. The same as the web page's `compactAtlas`.
#[cfg_attr(not(feature = "usd"), allow(dead_code))]
fn compact_atlas(
    (aw, ah): (usize, usize),
    full: &[Vec<u8>; 3],
    uvs: &mut [Vec<f32>],
) -> (usize, usize, [Vec<u8>; 3]) {
    use std::collections::HashMap;
    // A quad's tile, gutters and all, from its UVs: tiles differ in size.
    let tile_of = |q: &[f32]| {
        let (u0, vt, u1, vb) = (q[0], q[1], q[2], q[5]);
        (
            (u0 * aw as f32).round() as usize - PAD,
            ((1.0 - vt) * ah as f32).round() as usize - PAD,
            ((u1 - u0) * aw as f32).round() as usize + 2 * PAD,
            ((vt - vb) * ah as f32).round() as usize + 2 * PAD,
        )
    };
    let mut tiles: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut seen = HashMap::new();
    for q in uvs.iter().flat_map(|u| u.as_chunks::<8>().0) {
        let t = tile_of(q);
        seen.entry(t).or_insert_with(|| {
            tiles.push(t);
        });
    }
    // On shelves, tallest first so a shelf wastes little.
    tiles.sort_by_key(|t| std::cmp::Reverse(t.3));
    let area: usize = tiles.iter().map(|t| t.2 * t.3).sum();
    let widest = tiles.iter().map(|t| t.2).max().unwrap_or(1);
    let w = widest.max((area as f32).sqrt().ceil() as usize);
    let (mut x, mut y, mut shelf) = (0, 0, 0);
    let mut at = HashMap::new();
    for &t in &tiles {
        if x + t.2 > w {
            (x, y, shelf) = (0, y + shelf, 0);
        }
        at.insert(t, (x, y));
        x += t.2;
        shelf = shelf.max(t.3);
    }
    let h = (y + shelf).max(1);
    let mut out = [
        vec![0u8; w * h * 4],
        vec![0u8; w * h * 4],
        vec![0u8; w * h * 4],
    ];
    for (&(sx, sy, tw, th), &(nx, ny)) in &at {
        for (map, src) in out.iter_mut().zip(full) {
            for r in 0..th {
                let from = ((sy + r) * aw + sx) * 4;
                let to = ((ny + r) * w + nx) * 4;
                map[to..to + tw * 4].copy_from_slice(&src[from..from + tw * 4]);
            }
        }
    }
    for q in uvs.iter_mut().flat_map(|u| u.as_chunks_mut::<8>().0) {
        let t = tile_of(q);
        let (ax, ay) = at[&t];
        let (nx, ny) = ((ax + PAD) as f32, (ay + PAD) as f32);
        let (u0, u1) = (nx / w as f32, (nx + (t.2 - 2 * PAD) as f32) / w as f32);
        let (vt, vb) = (
            1.0 - ny / h as f32,
            1.0 - (ny + (t.3 - 2 * PAD) as f32) / h as f32,
        );
        q.copy_from_slice(&[u0, vt, u1, vt, u0, vb, u1, vb]);
    }
    (w, h, out)
}

/// RGBA pixels (top row first) made smaller by averaging the texels each
/// new one covers; normals (`normals`) are renormalised after.
#[cfg_attr(not(feature = "usd"), allow(dead_code))]
fn shrink(px: &[u8], (w, h): (usize, usize), (nw, nh): (usize, usize), normals: bool) -> Vec<u8> {
    if (nw, nh) == (w, h) {
        return px.to_vec();
    }
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut sum = [0f32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let o = (sy * w + sx) * 4;
                    for (s, &v) in sum.iter_mut().zip(&px[o..o + 4]) {
                        *s += v as f32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            let mut v = sum.map(|s| s / n);
            if normals {
                let d: [f32; 3] = std::array::from_fn(|i| v[i] / 127.5 - 1.0);
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
                for i in 0..3 {
                    v[i] = (d[i] / len * 0.5 + 0.5) * 255.0;
                }
            }
            let o = (y * nw + x) * 4;
            for i in 0..4 {
                out[o + i] = v[i].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// The flap material's roughness, which the roughness map is relative to.
const ROUGHNESS: f32 = 0.62;

/// The flaps' colour, normal and roughness maps.
struct AtlasMaps {
    color: Arc<Texture>,
    normal: Arc<Texture>,
    rough: Arc<Texture>,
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
    #[cfg_attr(not(feature = "font"), allow(unused_variables))]
    fn load(path: Option<&str>, weight: f32) -> Result<Glyphs, String> {
        let Some(path) = path else {
            return Ok(Glyphs::Dots);
        };
        #[cfg(feature = "font")]
        {
            // Apple's system faces by name, then `file.ttc#2` picks a face
            // from a collection.
            let media_lab;
            let path = match path.to_ascii_lowercase().as_str() {
                "sf" | "sf-pro" => "/System/Library/Fonts/SFNS.ttf",
                "sf-rounded" => "/System/Library/Fonts/SFNSRounded.ttf",
                "sf-mono" => "/System/Library/Fonts/SFNSMono.ttf",
                "sf-compact" => "/System/Library/Fonts/SFCompact.ttf",
                name if name == "mlfont" || name.starts_with("mlfont-") => {
                    media_lab = installed_media_lab_font(name)?;
                    media_lab.as_str()
                }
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
            let mut face =
                threers::font::Face::new(data, index).map_err(|e| format!("{file}: {e:?}"))?;
            // A variable font at the weight asked for (bold by default, as the
            // web page draws); a static one is as it is.
            face.set_variations(&[(*b"wght", weight)]);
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
            _ if index >= GLYPHS => None,
            Glyphs::Dots => dot_coverage(&FONT[index]),
            #[cfg(feature = "font")]
            Glyphs::Font(face) => font_coverage(face, c),
        }
        .unwrap_or_else(|| vec![0.0; TEX_W * TEX_H])
    }
}

/// Where the MIT Media Lab Font (github.com/nataliyakosmyna/mlfont, by
/// Nataliya Kosmyna and Eugene Hauptmann, CC BY-NC-SA 4.0) is installed:
/// `mlfont` is its Bold, `mlfont-light` and the like its other weights. It
/// isn't shipped here, where its licence would not fit, so it is looked for
/// where fonts are installed, and beside the working directory.
#[cfg(feature = "font")]
fn installed_media_lab_font(name: &str) -> Result<String, String> {
    const WEIGHTS: [&str; 6] = ["Thin", "Light", "Regular", "Medium", "Bold", "Black"];
    let asked = name.strip_prefix("mlfont-").unwrap_or("bold");
    let weight = WEIGHTS
        .iter()
        .find(|w| w.eq_ignore_ascii_case(asked))
        .ok_or_else(|| {
            format!(
                "--font {name}: the weights are {}",
                WEIGHTS.join(", ").to_lowercase()
            )
        })?;
    let home = std::env::var("HOME").unwrap_or_default();
    let dirs = [
        format!("{home}/Library/Fonts"),
        "/Library/Fonts".into(),
        format!("{home}/.local/share/fonts"),
        format!("{home}/.fonts"),
        "/usr/share/fonts/truetype".into(),
        ".".into(),
        "fonts".into(),
    ];
    let files = [
        format!("MITMediaLabFont-{weight}.ttf"),
        format!("MITMediaLabFont-{weight}.otf"),
    ];
    dirs.iter()
        .flat_map(|d| files.iter().map(move |f| format!("{d}/{f}")))
        .find(|p| std::path::Path::new(p).is_file())
        .ok_or_else(|| {
            format!(
                "--font {name}: MITMediaLabFont-{weight}.ttf isn't installed; get it from \
                 https://github.com/nataliyakosmyna/mlfont/tree/main/dist (CC BY-NC-SA 4.0) \
                 and install it, or pass its path"
            )
        })
}

/// A glyph as rounded strokes: every lit dot is a disc, joined to its lit
/// neighbours by capsules, diagonals only where no corner dot already turns
/// it.
fn dot_coverage(rows: &[u8; 7]) -> Option<Vec<f32>> {
    let lit = |c: i32, r: i32| {
        (0..5).contains(&c) && (0..7).contains(&r) && rows[r as usize] >> (4 - c) & 1 == 1
    };
    let spacing = 13.0 * DETAIL as f32;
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
    let radius = 4.2 * DETAIL as f32;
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
    /// Tiles a row: at least [`ATLAS_COLS`], more with a picture's pieces,
    /// kept squarish so a big board's stays inside a GPU's texture limits.
    cols: usize,
    /// The inks it has a set of glyphs in, in order (0, the style's, first).
    inks: Vec<usize>,
    /// Each picture placement's tiles, below the glyphs.
    pictures: Vec<PictureTiles>,
}

/// A picture placement's pieces: its region on the board, the board's
/// columns, its scale over a glyph's tile, each cell's piece (in reading
/// order, see [`picture_slices`]), and once in an atlas, each tile's
/// top-left (two a cell).
struct PictureTiles {
    region: [usize; 4],
    cols: usize,
    /// Its scale over a glyph's tile, in quarters (4: the same).
    scale: usize,
    slices: Vec<Vec<u8>>,
    at: Vec<(usize, usize)>,
}

impl PictureTiles {
    /// A tile's size, gutters and all.
    fn size(&self) -> (usize, usize) {
        (
            self.scale * TEX_W / 4 + 2 * PAD,
            self.scale * HALF_H / 4 + 2 * PAD,
        )
    }
}

impl Atlas {
    /// The glyphs in a grid, then the picture placements' tiles (each its
    /// own size) on shelves below.
    fn new(mut pictures: Vec<PictureTiles>, inks: Vec<usize>) -> Atlas {
        let tiles = CHARSET.chars().count() * inks.len() * 2;
        let mut area = (tiles * TILE_W * TILE_H) as f32;
        let mut widest = 0;
        for p in &pictures {
            let (tw, th) = p.size();
            area += (2 * p.slices.len() * tw * th) as f32;
            widest = widest.max(tw);
        }
        let cols = ATLAS_COLS.max((area.sqrt() / TILE_W as f32).ceil() as usize);
        let width = (cols * TILE_W).max(widest);
        let (mut x, mut y, mut shelf) = (0, tiles.div_ceil(cols) * TILE_H, 0);
        for p in &mut pictures {
            let (tw, th) = p.size();
            p.at = (0..2 * p.slices.len())
                .map(|_| {
                    if x + tw > width {
                        (x, y, shelf) = (0, y + shelf, 0);
                    }
                    let at = (x, y);
                    x += tw;
                    shelf = shelf.max(th);
                    at
                })
                .collect();
        }
        Atlas {
            width,
            height: y + shelf,
            cols,
            inks,
            pictures,
        }
    }

    /// The flaps' maps, in a style: the colour (each texel painted by
    /// [`Style::flap_texel`]), the normals of the surface it describes, and
    /// the roughness (in green, as three.js reads it), relative to
    /// [`ROUGHNESS`] so the material's own roughness still scales it.
    fn textures(&self, coverage: &[Vec<f32>], style: &Style) -> AtlasMaps {
        atlas_maps(self.width, self.height, self.pixels(coverage, style))
    }

    /// The maps' pixels, RGBA top row first: colour, normals, roughness.
    fn pixels(&self, coverage: &[Vec<f32>], style: &Style) -> [Vec<u8>; 3] {
        let (w, h) = (self.width, self.height);
        let mut color = vec![0u8; w * h * 4];
        let mut height = vec![0f32; w * h];
        let mut rough = vec![0u8; w * h * 4];
        // A set of the glyphs for each ink in use, then the pictures' pieces.
        let n = coverage.len();
        // Every tile, for the normals: top-left, size and scale.
        let mut rects: Vec<(usize, usize, usize, usize, f32)> = (0..2 * n * self.inks.len())
            .map(|k| {
                let (tx, ty) = self.tile(k);
                (tx, ty, TILE_W, TILE_H, DETAIL as f32)
            })
            .collect();
        for (set, &ink) in self.inks.iter().enumerate() {
            // A look's ink, and the flap it is printed on.
            let (ki, kp) = (ink % INK_KINDS, ink / INK_KINDS);
            let inked = Style {
                ink: if ki > 0 { INKS[ki - 1].1 } else { style.ink },
                flap: if kp > 0 { INKS[kp - 1].1 } else { style.flap },
                ..*style
            };
            let style = &inked;
            for (g, cover) in coverage.iter().enumerate() {
                for half in 0..2 {
                    let (tx, ty) = self.tile(2 * (set * n + g) + half);
                    for y in 0..TILE_H {
                        // The gutter repeats the tile's edge.
                        let sy = (y as isize - PAD as isize).clamp(0, HALF_H as isize - 1) as usize
                            + half * HALF_H;
                        for x in 0..TILE_W {
                            let sx =
                                (x as isize - PAD as isize).clamp(0, TEX_W as isize - 1) as usize;
                            let (cx, cy) = card_at(sx, sy, DETAIL as f32, half);
                            let (rgb, z, r) = style.flap_texel(
                                cover[sy * TEX_W + sx],
                                cx,
                                cy,
                                (2 * g + half) as u32,
                                None,
                            );
                            let i = (ty + y) * w + tx + x;
                            color[i * 4..i * 4 + 3].copy_from_slice(&rgb);
                            color[i * 4 + 3] = 255;
                            height[i] = z;
                            let r = ((r / ROUGHNESS).min(1.0) * 255.0) as u8;
                            rough[i * 4..i * 4 + 4].copy_from_slice(&[255, r, 0, 255]);
                        }
                    }
                }
            }
        }
        // Each cell's piece of each picture, a flap's two halves, at the
        // placement's scale: painted as a glyph's flap, sampled at fine
        // steps.
        for p in &self.pictures {
            let sc = p.scale as f32 / 4.0;
            let (tw, th) = (p.scale * TEX_W / 4, p.scale * HALF_H / 4);
            let [r0, c0, _, c1] = p.region;
            let across = c1 - c0 + 1;
            for (i, px) in p.slices.iter().enumerate() {
                let cell = (r0 + i / across) * p.cols + c0 + i % across;
                for half in 0..2 {
                    let seed = (2 * (n + cell) + half) as u32;
                    let (tx, ty) = p.at[2 * i + half];
                    rects.push((tx, ty, tw + 2 * PAD, th + 2 * PAD, sc * DETAIL as f32));
                    for y in 0..th + 2 * PAD {
                        let py = y.saturating_sub(PAD).min(th - 1) + half * th;
                        for x in 0..tw + 2 * PAD {
                            let qx = x.saturating_sub(PAD).min(tw - 1);
                            let o = (py * tw + qx) * 4;
                            let paint = [px[o] as f32, px[o + 1] as f32, px[o + 2] as f32];
                            let (gx, gy) = card_at(qx, py, sc * DETAIL as f32, half);
                            let (rgb, z, r) = style.flap_texel(0.0, gx, gy, seed, Some(paint));
                            let i = (ty + y) * w + tx + x;
                            color[i * 4..i * 4 + 3].copy_from_slice(&rgb);
                            color[i * 4 + 3] = 255;
                            height[i] = z;
                            let r = ((r / ROUGHNESS).min(1.0) * 255.0) as u8;
                            rough[i * 4..i * 4 + 4].copy_from_slice(&[255, r, 0, 255]);
                        }
                    }
                }
            }
        }
        // Normals from the height's slope (in the card's texels, so a finer
        // tile is no flatter), within each tile so neighbours never bleed
        // across. The atlas is drawn y down and sampled v up.
        let mut normal = vec![0u8; w * h * 4];
        for &(tx, ty, tw, th, sc) in &rects {
            let at = |x: isize, y: isize| {
                let x = x.clamp(0, tw as isize - 1) as usize;
                let y = y.clamp(0, th as isize - 1) as usize;
                height[(ty + y) * w + tx + x]
            };
            for y in 0..th as isize {
                for x in 0..tw as isize {
                    let gx = (at(x + 1, y) - at(x - 1, y)) / 2.0 * sc;
                    let gy = (at(x, y + 1) - at(x, y - 1)) / 2.0 * sc;
                    let n = Vector3::new(-gx, gy, 1.0).normalize();
                    let i = (ty + y as usize) * w + tx + x as usize;
                    normal[i * 4..i * 4 + 4].copy_from_slice(&[
                        ((n.x * 0.5 + 0.5) * 255.0).round() as u8,
                        ((n.y * 0.5 + 0.5) * 255.0).round() as u8,
                        ((n.z * 0.5 + 0.5) * 255.0).round() as u8,
                        255,
                    ]);
                }
            }
        }
        [color, normal, rough]
    }

    /// A tile's top-left texel.
    fn tile(&self, k: usize) -> (usize, usize) {
        ((k % self.cols) * TILE_W, (k / self.cols) * TILE_H)
    }

    /// A glyph half's UVs: (u0, u1, v_top, v_bottom).
    fn uv(&self, glyph: usize, bottom: bool, cell: usize, ink: usize) -> [f32; 4] {
        // The picture flap is each cell's own piece, when there is a
        // picture; a glyph is in its ink's set, when there is one.
        let n = CHARSET.chars().count();
        let set = if glyph < GLYPHS {
            self.inks.iter().position(|&k| k == ink).unwrap_or(0)
        } else {
            0
        };
        let (w, h) = (self.width as f32, self.height as f32);
        if let Some(p) = self.pictures.get(ink).filter(|_| glyph == n - 1) {
            let [r0, c0, r1, c1] = p.region;
            let (r, c) = (cell / p.cols, cell % p.cols);
            if (r0..=r1).contains(&r) && (c0..=c1).contains(&c) {
                let (tx, ty) = p.at[2 * ((r - r0) * (c1 - c0 + 1) + c - c0) + usize::from(bottom)];
                let (x0, y0) = ((tx + PAD) as f32, (ty + PAD) as f32);
                return [
                    x0 / w,
                    (x0 + (p.scale * TEX_W / 4) as f32) / w,
                    1.0 - y0 / h,
                    1.0 - (y0 + (p.scale * HALF_H / 4) as f32) / h,
                ];
            }
        }
        let k = 2 * (set * n + glyph);
        let (tx, ty) = self.tile(k + usize::from(bottom));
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
    CHARSET.chars().position(|d| d == c).unwrap_or(0)
}

/// One character drum's state.
#[derive(Clone, Copy)]
struct Cell {
    centre: Vector3,
    current: usize,
    target: usize,
    /// The glyph the step under way uncovers: the next on the drum, or the
    /// target itself when drums go straight there.
    next: usize,
    /// When the next step may start, or the step under way started.
    step_at: f32,
    stepping: bool,
    /// Steps taken, and how long the one under way lasts (see
    /// [`step_length`]).
    steps: u32,
    dur: f32,
    /// The ink its flaps are printed in, and when that last changed.
    ink: usize,
    ink_at: f32,
}

/// How a drum gets to a new symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Travel {
    /// On through every symbol between, as a real board does.
    Drum,
    /// Straight to [`SHORT_ROLL`] before the new symbol, then on one at a
    /// time, like the end of a spin: every change a few flaps long.
    Short,
    /// One flip, straight there.
    Direct,
}

/// How many flaps a drum rolls through, at most, on [`Travel::Short`].
const SHORT_ROLL: usize = 3;

/// The letters drum `cell` rolls through on [`Travel::Short`] before
/// landing on `target`: the [`SHORT_ROLL`] letters before it on the drum,
/// or, before a blank, a colour or a picture (whose neighbours on the drum
/// are colours), a run of letters of the drum's own, so the board still
/// ripples with text before a picture comes up. The same as the web page's
/// `rollFor`.
fn roll_for(target: usize, cell: usize) -> [usize; SHORT_ROLL] {
    let start = if target > SHORT_ROLL && target < GLYPHS {
        target - SHORT_ROLL
    } else {
        1 + (hash(cell as u32, target as u32, 4242) * (GLYPHS - 1 - SHORT_ROLL) as f32) as usize
    };
    std::array::from_fn(|k| start + k)
}

/// The flap a drum's next step uncovers: the next on the drum, the target
/// itself, or (short) through a few letters and on to the target, like the
/// end of a spin. The same as the web page's `nextFlap`.
fn next_flap(travel: Travel, current: usize, target: usize, n: usize, cell: usize) -> usize {
    match travel {
        Travel::Direct => target,
        Travel::Drum => (current + 1) % n,
        // Near enough a letter already: on to it, as a drum would.
        Travel::Short
            if target > 0
                && target < GLYPHS
                && current < target
                && target - current <= SHORT_ROLL + 1 =>
        {
            current + 1
        }
        Travel::Short => {
            let roll = roll_for(target, cell);
            match roll.iter().position(|&g| g == current) {
                None => roll[0],
                Some(k) if k + 1 < roll.len() => roll[k + 1],
                Some(_) => target,
            }
        }
    }
}

/// The orders a board can flip in (see [`start_delay`]).
const ORDERS: [&str; 8] = [
    "sweep", "rows", "columns", "rain", "centre", "edges", "random", "together",
];

/// When a drum at (row, col) starts after a page is sent, in seconds, for
/// each of [`ORDERS`]. Every order keeps a touch of jitter, so no two drums
/// move as one machine; the long ones are squeezed to finish starting within
/// about two seconds on a big board. The same as the web page's
/// `startDelay`.
fn start_delay(order: &str, row: usize, col: usize, rows: usize, cols: usize, i: usize) -> f32 {
    let jitter = 0.025 * hash(i as u32, 7, 7000);
    let span = |n: usize, each: f32| each.min(2.0 / n.max(1) as f32);
    let aspect = PITCH_Y / PITCH_X;
    let from_centre = (col as f32 - (cols as f32 - 1.0) / 2.0)
        .hypot((row as f32 - (rows as f32 - 1.0) / 2.0) * aspect);
    let reach = ((cols as f32 - 1.0) / 2.0).hypot((rows as f32 - 1.0) / 2.0 * aspect);
    let reach = if reach > 0.0 { reach } else { 1.0 };
    match order {
        // Reading order, a drum at a time, like a typewriter.
        "rows" => (row * cols + col) as f32 * span(rows * cols, 0.03) + jitter,
        // Left to right, a column at a time.
        "columns" => col as f32 * span(cols, 0.09) + row as f32 * 0.012 + jitter,
        // Top to bottom, a row at a time, each row ragged.
        "rain" => row as f32 * span(rows, 0.16) + 0.12 * hash(i as u32, 11, 3001),
        // A ripple out from the middle, and in from the edges.
        "centre" => from_centre / reach + jitter,
        "edges" => (1.0 - from_centre / reach) + jitter,
        // Scattered over a second.
        "random" => hash(i as u32, 13, 911),
        // Every drum at once.
        "together" => jitter,
        // The sweep from the top-left corner.
        _ => col as f32 * 0.035 + row as f32 * 0.07 + jitter,
    }
}

/// Where in its step a flap lands, and how far (radians) it bounces back up.
const LAND: f32 = 0.8;
const BOUNCE: f32 = 0.12;

/// A flap's turn `p` of the way through its step: it falls under gravity
/// (the angle growing with the square of time) to land at [`LAND`], bounces
/// a little off the flap below, and settles. The same as the web page's
/// `fallAngle`.
fn fall_angle(p: f32) -> f32 {
    if p < LAND {
        PI * (p / LAND).powi(2)
    } else {
        PI - BOUNCE * (PI * (p - LAND) / (1.0 - LAND)).sin()
    }
}

/// How long drum `cell`'s `k`th step takes: the board's step give or take
/// 6%, and now and then (one step in 25) a hesitation nearly twice as long,
/// as worn mechanisms do. The same as the web page's `stepLength`.
fn step_length(step: f32, cell: usize, k: u32) -> f32 {
    let hesitate = if hash(cell as u32, k, 7200) < 0.04 {
        1.8
    } else {
        1.0
    };
    step * (1.0 + 0.12 * (hash(cell as u32, k, 7100) - 0.5)) * hesitate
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
        let next = if self.stepping {
            self.next
        } else {
            (self.current + 1) % n
        };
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
        let dur = if self.dur > 0.0 { self.dur } else { step };
        let p = ((t - self.step_at) / dur).clamp(0.0, 1.0);
        let angle = fall_angle(p);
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

/// The housing's boxes, as (min, max) corners: a back plate behind the
/// drums, then bars standing a little proud of the flaps along the border
/// and the gaps between cells, so each drum sits in its own pocket. A flap
/// never swings into a gap, so nothing passes through a bar. The same as the
/// web page's `frameBoxes`.
fn frame_boxes(cols: usize, rows: usize) -> Vec<([f32; 3], [f32; 3])> {
    let (w, h) = (
        Board::extent(cols, PITCH_X) / 2.0,
        Board::extent(rows, PITCH_Y) / 2.0,
    );
    let (back, front, proud) = (-0.35, -0.05, 0.05);
    let mut boxes = vec![([-w, -h, back], [w, h, front])];
    // The cells' outer edges, and the gaps between them.
    let (cx, cy) = (
        (cols - 1) as f32 / 2.0 * PITCH_X + CELL_W / 2.0,
        (rows - 1) as f32 / 2.0 * PITCH_Y + CELL_H / 2.0,
    );
    let (gx, gy) = ((PITCH_X - CELL_W) / 2.0, (PITCH_Y - CELL_H) / 2.0);
    boxes.extend([
        ([-w, cy, front], [w, h, proud]),
        ([-w, -h, front], [w, -cy, proud]),
        ([-w, -cy, front], [-cx, cy, proud]),
        ([cx, -cy, front], [w, cy, proud]),
    ]);
    for c in 1..cols {
        let x = (c as f32 - cols as f32 / 2.0) * PITCH_X;
        boxes.push(([x - gx, -cy, front], [x + gx, cy, proud]));
    }
    for r in 1..rows {
        let y = (rows as f32 / 2.0 - r as f32) * PITCH_Y;
        boxes.push(([-cx, y - gy, front], [cx, y + gy, proud]));
    }
    boxes
}

/// [`frame_boxes`] as one mesh.
fn frame_geometry(cols: usize, rows: usize) -> BufferGeometry {
    let (mut position, mut normal, mut uv, mut index) = (vec![], vec![], vec![], vec![]);
    for (lo, hi) in frame_boxes(cols, rows) {
        for (axis, sign) in [
            (0, -1.0),
            (0, 1.0),
            (1, -1.0),
            (1, 1.0),
            (2, -1.0),
            (2, 1.0),
        ] {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let k = position.len() as u32 / 3;
            for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let mut p = [0.0f32; 3];
                p[axis] = if sign > 0.0 { hi[axis] } else { lo[axis] };
                p[u] = if a == 1 { hi[u] } else { lo[u] };
                p[v] = if b == 1 { hi[v] } else { lo[v] };
                position.extend(p);
                let mut n = [0.0f32; 3];
                n[axis] = sign;
                normal.extend(n);
                uv.extend([a as f32, b as f32]);
            }
            // Wound to face out along the normal.
            index.extend(if sign > 0.0 {
                [k, k + 1, k + 3, k, k + 3, k + 2]
            } else {
                [k, k + 3, k + 1, k, k + 2, k + 3]
            });
        }
    }
    let mut g = BufferGeometry::new();
    g.set_attribute("position", BufferAttribute::new(position, 3));
    g.set_attribute("normal", BufferAttribute::new(normal, 3));
    g.set_attribute("uv", BufferAttribute::new(uv, 2));
    g.set_index(index);
    g
}

/// How thick a moving flap is drawn: its free edge and sides show as it
/// swings past edge-on.
const THICKNESS: f32 = 0.006;

/// A moving flap as a thin slab: its face, then the free edge and the two
/// sides, each a quad (corners in the face's TL TR BL BR order) and its
/// normal. The slab's back is `THICKNESS` behind the face.
fn slab(corners: [Vector3; 4], normal: Vector3, bottom: bool) -> [([Vector3; 4], Vector3); 4] {
    let [tl, tr, bl, br] = corners;
    // The free edge is away from the slit: the top half's top, the bottom
    // half's bottom.
    let (f0, f1, h0, h1) = if bottom {
        (bl, br, tl, tr)
    } else {
        (tl, tr, bl, br)
    };
    let back = |p: Vector3| p - normal * THICKNESS;
    let out = (f0 - h0).normalize();
    [
        (corners, normal),
        ([f0, f1, back(f0), back(f1)], out),
        ([f0, h0, back(f0), back(h0)], Vector3::new(-1.0, 0.0, 0.0)),
        ([f1, h1, back(f1), back(h1)], Vector3::new(1.0, 0.0, 0.0)),
    ]
}

/// Quads in one geometry, written in place as they change.
struct Batch {
    id: ObjectId,
    /// What each face shows, and in which ink.
    faces: Vec<(Leaf, usize)>,
    /// Quads a face takes: 1, or 4 for a slab (see [`slab`]).
    per: usize,
}

impl Batch {
    fn new(
        scene: &mut Scene,
        parent: ObjectId,
        faces: usize,
        per: usize,
        material: &Arc<Material>,
    ) -> Batch {
        let quads = faces * per;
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
            id: scene.add_to(parent, {
                let mut quads = Object3D::mesh(mesh);
                quads.cast_shadow = true;
                quads.receive_shadow = true;
                quads
            }),
            // Nothing written yet, so every quad is out of date.
            faces: vec![
                (
                    Leaf {
                        glyph: usize::MAX,
                        bottom: false,
                        angle: None
                    },
                    0
                );
                faces
            ],
            per,
        }
    }

    /// Writes the quads that changed; returns whether any did.
    fn write(
        &mut self,
        scene: &mut Scene,
        faces: &[(Vector3, Leaf, f32, usize)],
        atlas: &Atlas,
    ) -> bool {
        let changed: Vec<usize> = (0..faces.len())
            .filter(|&i| (faces[i].1, faces[i].3) != self.faces[i])
            .collect();
        if changed.is_empty() {
            return false;
        }
        let Some(ObjectKind::Mesh(mesh)) = scene.get_mut(self.id).map(|o| &mut o.kind) else {
            return false;
        };
        let g = Arc::make_mut(&mut mesh.geometry);
        for i in changed {
            let (centre, face, lift, ink) = faces[i];
            self.faces[i] = (face, ink);
            // A quad not drawn collapses to a point.
            let up = Vector3::new(0.0, 0.0, 1.0);
            let (corners, normal) = match face.angle {
                Some(a) => quad(centre, face.bottom, a, lift),
                None => ([centre; 4], up),
            };
            let quads = if self.per == 4 {
                slab(corners, normal, face.bottom).to_vec()
            } else {
                vec![(corners, normal)]
            };
            let [u0, u1, vt, vb] = atlas.uv(face.glyph, face.bottom, i / 2, ink);
            // The edges take the flap's rim, at its free edge.
            let rim = if face.bottom { vb } else { vt };
            let set = |g: &mut BufferGeometry, name: &str, at: usize, v: &[f32]| {
                if let Some(a) = g.attributes.get_mut(name) {
                    a.array[at..at + v.len()].copy_from_slice(v);
                }
            };
            for (j, (corners, normal)) in quads.iter().enumerate() {
                let q = i * self.per + j;
                for (k, p) in corners.iter().enumerate() {
                    set(g, "position", q * 12 + k * 3, &[p.x, p.y, p.z]);
                    set(g, "normal", q * 12 + k * 3, &[normal.x, normal.y, normal.z]);
                }
                let uv = if j == 0 {
                    [u0, vt, u1, vt, u0, vb, u1, vb]
                } else {
                    [u0, rim, u1, rim, u0, rim, u1, rim]
                };
                set(g, "uv", q * 8, &uv);
            }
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
    /// The fixed halves, two a drum, and the moving flaps, two a drum.
    halves: Batch,
    flaps: Batch,
    pages: Vec<Vec<String>>,
    /// The text pages as written; live tokens are filled in from the clock
    /// at `clock0` (seconds since 1970) plus the board's time.
    source: Vec<String>,
    shape: (usize, usize, Align, VAlign),
    live: bool,
    clock0: f64,
    live_at: i64,
    /// The page last sent, to tell when live text has changed.
    shown: String,
    /// A file to read the pages from again each time round.
    watch: Option<String>,
    /// Flap landings ([time, how far across 0–1]) for the sound, when it is
    /// being recorded.
    events: Option<Vec<(f32, f32)>>,
    hold: f32,
    step: f32,
    page: usize,
    next_page_at: f32,
    /// How many pages to send before stopping: all of them, once, when
    /// exporting, so the last stays up to the clip's end.
    limit: usize,
    /// The group everything hangs off, which the board's motion moves.
    root: ObjectId,
    /// The order drums start in, and how they get to a new symbol.
    order: String,
    travel: Travel,
    motion: Motion,
    amount: f32,
    tempo: f32,
    react: bool,
    /// An export's length, which the motion's periods are fitted to.
    fit: Option<f32>,
}

impl Board {
    fn build(scene: &mut Scene, options: &Options, glyphs: &Glyphs) -> Board {
        let (rows, cols) = (options.rows, options.cols);
        let coverage = glyphs.coverage();
        let laid = layout(&options.pages, rows, cols, options.align, options.valign);
        // Every place a picture is shown, cut to fit its cells, one after
        // another (a number past the pictures given shows nothing).
        let (_, placements) = place_pictures(laid.clone());
        let cells = |[r0, c0, r1, c1]: [usize; 4]| (r1 - r0 + 1) * (c1 - c0 + 1);
        let scales = picture_scales(
            // An emoji is drawn at a letter's size, as a letter is, and
            // takes none of the budget.
            &placements
                .iter()
                .map(|&(j, b)| if j >= EMOJI_SOURCE { 0 } else { cells(b) })
                .collect::<Vec<_>>(),
        );
        let pictures = placements
            .iter()
            .zip(scales)
            .map(|(&(j, region), scale)| PictureTiles {
                region,
                cols,
                scale,
                slices: match (
                    EMOJIS
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(j.wrapping_sub(EMOJI_SOURCE))
                        .cloned(),
                    options.images.get(j),
                ) {
                    (Some((emoji, paper)), _) if j >= EMOJI_SOURCE => {
                        vec![emoji_tile(&emoji, paper, Style::named(&options.theme))]
                    }
                    (_, Some(img)) => picture_slices(img, region, scale),
                    _ => vec![vec![0; scale * scale * TEX_W * TEX_H / 4]; cells(region)],
                },
                at: Vec::new(),
            })
            .collect();
        // A set of letters for each ink the text uses.
        let inks = inks_used(&laid);
        let atlas = Atlas::new(pictures, inks);
        let material = flap_material(atlas.textures(&coverage, Style::named(&options.theme)));

        // The housing: a back plate, and a grid of bars that sits each drum
        // in a pocket of its own.
        let mut housing = Object3D::mesh(Mesh::new(
            frame_geometry(cols, rows),
            Style::named(&options.theme).frame_material(),
        ));
        let root = scene.add(Object3D::group());
        // The bars shade the pockets they stand around.
        housing.receive_shadow = true;
        housing.cast_shadow = true;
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
                next: 0,
                step_at: 0.0,
                stepping: false,
                steps: 0,
                dur: 0.0,
                ink: 0,
                ink_at: 0.0,
            })
            .collect();
        let mut board = Board {
            rows,
            cols,
            cells,
            halves: Batch::new(scene, root, rows * cols * 2, 1, &material),
            // The moving flaps are slabs, their edges showing as they swing.
            flaps: Batch::new(scene, root, rows * cols * 2, 4, &material),
            atlas,
            pages: Vec::new(),
            source: Vec::new(),
            shape: (rows, cols, options.align, options.valign),
            live: false,
            clock0: wall_clock(),
            live_at: -1,
            shown: String::new(),
            watch: options.watch.clone(),
            events: None,
            hold: options.hold,
            step: STEP / options.speed,
            page: 0,
            next_page_at: FIRST_PAGE_AT,
            limit: usize::MAX,
            root,
            motion: options.motion,
            order: options.order.clone(),
            travel: options.travel,
            amount: options.amount,
            tempo: options.tempo,
            react: options.react,
            fit: None,
        };
        board.set_source(options.pages.clone());
        board.draw(scene, 0.0);
        board
    }

    /// New text pages, laid out now and sent from the next page on.
    fn set_source(&mut self, pages: Vec<String>) {
        self.live = pages.iter().any(|p| has_live(p));
        self.source = pages;
        self.relayout(0.0);
    }

    fn relayout(&mut self, t: f32) {
        let (rows, cols, align, valign) = self.shape;
        let now = self.clock0 + t as f64;
        let text: Vec<String> = if self.live {
            self.source.iter().map(|p| expand_live(p, now)).collect()
        } else {
            self.source.clone()
        };
        self.pages = place_pictures(layout(&text, rows, cols, align, valign)).0;
        if self.pages.is_empty() {
            self.pages = vec![vec![String::new(); rows]];
        }
    }

    /// The watched file's pages, if it can still be read and has changed.
    fn reread(&mut self) {
        let Some(text) = self
            .watch
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
        else {
            return;
        };
        let pages = paragraphs(&text);
        if !pages.is_empty() && pages != self.source {
            self.set_source(pages);
        }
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
                (cell.current, cell.ink) = glyph_of(c.unwrap_or(' '));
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
        let lines = self.pages[page].clone();
        let (rows, cols) = (self.rows, self.cols);
        for (i, cell) in self.cells.iter_mut().enumerate() {
            let (row, col) = (i / self.cols, i % self.cols);
            let c = lines[row].chars().nth(col).unwrap_or(' ');
            let (glyph, ink) = glyph_of(c);
            cell.target = glyph;
            // The drum's flaps take the page's ink as it is sent.
            if ink != cell.ink {
                cell.ink_at = at;
            }
            cell.ink = ink;
            // In the board's order, each drum a touch out of step with its
            // neighbours (never before the page is sent).
            if !cell.stepping {
                cell.step_at = at + start_delay(&self.order, row, col, rows, cols, i);
            }
        }
        self.shown = lines.join("\n");
    }

    fn settled(&self) -> bool {
        self.cells
            .iter()
            .all(|c| !c.stepping && c.current == c.target)
    }

    /// Advances every drum to `t`.
    fn advance(&mut self, t: f32) {
        // Live text, once a second: a page that changed while up is sent
        // again, so a clock's minutes flip over on their own.
        if self.live && t.floor() as i64 != self.live_at {
            self.live_at = t.floor() as i64;
            self.relayout(t);
            let up = (self.page + self.pages.len() - 1) % self.pages.len();
            if self.page > 0 && t < self.next_page_at && self.pages[up].join("\n") != self.shown {
                self.send(up, t);
            }
        }
        while t >= self.next_page_at && self.page < self.limit {
            let at = self.next_page_at;
            // A watched file is read again as the pages come round.
            if self.page > 0 && self.page.is_multiple_of(self.pages.len()) {
                self.reread();
            }
            if self.live {
                self.relayout(at);
            }
            self.send(self.page % self.pages.len(), at);
            self.page += 1;
            self.next_page_at += self.hold;
        }
        let n = CHARSET.chars().count();
        let step = self.step;
        let cols = self.cols;
        let events = &mut self.events;
        let travel = self.travel;
        for (i, cell) in self.cells.iter_mut().enumerate() {
            // Finish whole steps, chaining the next straight on from the
            // last one's end so the rhythm doesn't depend on the frame rate.
            loop {
                if cell.stepping {
                    if t < cell.step_at + cell.dur {
                        break;
                    }
                    cell.stepping = false;
                    cell.current = cell.next;
                    cell.step_at += cell.dur;
                } else if cell.current != cell.target && t >= cell.step_at {
                    cell.stepping = true;
                    cell.next = next_flap(travel, cell.current, cell.target, n, i);
                    cell.dur = step_length(step, i, cell.steps);
                    cell.steps += 1;
                    // Each landing, for the sound: when, and how far across.
                    if let Some(events) = events.as_mut() {
                        let across = (i % cols) as f32 / (cols.max(2) - 1) as f32;
                        events.push((cell.step_at + LAND * cell.dur, across));
                    }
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
            let ink = cell.ink;
            halves.extend([
                (cell.centre, top, 0.0, ink),
                (cell.centre, bottom, 0.0, ink),
            ]);
            // Flaps sit just proud of the halves they pass over.
            flaps.extend([
                (cell.centre, falling, 0.004, ink),
                (cell.centre, landing, 0.004, ink),
            ]);
        }
        self.halves.write(scene, &halves, &self.atlas);
        self.flaps.write(scene, &flaps, &self.atlas);
    }

    fn update(&mut self, scene: &mut Scene, t: f32) {
        self.advance(t);
        self.draw(scene, t);
        let height = self.size().1;
        let pages = Schedule {
            first: FIRST_PAGE_AT,
            hold: self.hold,
            count: self.pages.len(),
            once: self.limit != usize::MAX,
            react: self.react,
        };
        let (position, [x, y, z], [sx, sy, sz]) =
            self.motion
                .with(self.amount, self.tempo, t, self.fit, height, pages);
        if let Some(root) = scene.get_mut(self.root) {
            root.position = position;
            root.quaternion = Quaternion::from_euler_xyz(x, y, z);
            root.scale = Vector3::new(sx, sy, sz);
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

/// How the whole board moves: a cartoon's worth of moves.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Motion {
    Still,
    /// Hovers, drifting up and down and rocking a little.
    Float,
    /// Swells towards the viewer and back.
    Breathe,
    /// Turns from side to side.
    Sway,
    /// A fast, tiny buzz.
    Hum,
    /// Hops, squashing as it lands and stretching in the air.
    Bounce,
    /// Bops to a 120 bpm beat, leaning and turning.
    Dance,
    /// Squashes and stretches like jelly.
    Wobble,
    /// Bursts of excited trembling.
    Shake,
    /// A different move for each page ([`MEDLEY`]), blending into the next.
    Medley,
}

/// The moves a medley goes through, a page each.
const MEDLEY: [Motion; 6] = [
    Motion::Float,
    Motion::Bounce,
    Motion::Sway,
    Motion::Dance,
    Motion::Wobble,
    Motion::Breathe,
];

/// Seconds a medley takes to blend from one move into the next.
const BLEND: f32 = 0.8;

/// When pages are sent, for the moves that follow them: the first at
/// `first`, then every `hold`; `once` for an export, which sends `count` and
/// holds the last to the end; `react` for a hop as each arrives.
#[derive(Clone, Copy)]
struct Schedule {
    first: f32,
    hold: f32,
    count: usize,
    once: bool,
    react: bool,
}

impl Motion {
    fn parse(s: &str) -> Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "still" | "none" => Self::Still,
            "float" | "hover" => Self::Float,
            "breathe" => Self::Breathe,
            "sway" => Self::Sway,
            "hum" => Self::Hum,
            "bounce" => Self::Bounce,
            "dance" => Self::Dance,
            "wobble" => Self::Wobble,
            "shake" => Self::Shake,
            "medley" => Self::Medley,
            _ => {
                return Err(format!(
                    "--motion: still, hover, breathe, sway, hum, bounce, dance, wobble, shake or medley, not {s:?}"
                ))
            }
        })
    }

    /// The board's offset, turn (XYZ, radians) and scale per axis at `t`
    /// seconds; `amount` scales the moves and `tempo` their speed. With
    /// `fit` (a clip's length) each period is stretched so a whole number
    /// of them fill the clip, and a looping player never sees it jump. The
    /// moves that squash or lean do it about the board's bottom edge
    /// (`height` tall), as if it stood on something. The same as the web
    /// page's `motion`.
    fn at(
        self,
        amount: f32,
        tempo: f32,
        t: f32,
        fit: Option<f32>,
        height: f32,
    ) -> (Vector3, [f32; 3], [f32; 3]) {
        use std::f32::consts::{PI, TAU};
        let turn = |period: f32| {
            let q = period / tempo;
            let p = fit.map_or(q, |fit| fit / (fit / q).round().max(1.0));
            TAU * t / p
        };
        let wave = |period: f32, phase: f32| (turn(period) + phase).sin();
        // Off the ground and back once a period, and a squash peaking at
        // each landing.
        let hop = |period: f32| (turn(period) / 2.0).sin().abs();
        let land = |period: f32| turn(period).cos().max(0.0).powi(6);
        let a = amount;
        let mut position = [0.0f32; 3];
        let mut rotation = [0.0f32; 3];
        let mut scale = [1.0f32; 3];
        let mut standing = false;
        match self {
            Self::Still => {}
            Self::Float => {
                position[1] = 0.12 * a * wave(4.0, 0.0);
                rotation = [
                    0.012 * a * wave(5.0, 1.3),
                    0.018 * a * wave(7.0, 0.4),
                    0.006 * a * wave(6.0, 2.1),
                ];
            }
            Self::Breathe => {
                scale = [1.0 + 0.012 * a * wave(4.5, 0.0); 3];
                position[2] = 0.1 * a * wave(4.5, 0.0);
            }
            Self::Sway => {
                rotation = [
                    0.01 * a * wave(6.0, PI / 2.0),
                    0.07 * a * wave(6.0, 0.0),
                    0.0,
                ];
                position[0] = 0.04 * a * wave(6.0, 0.0);
            }
            Self::Hum => {
                position = [
                    0.006 * a * (wave(0.07, 0.0) + 0.6 * wave(0.11, 1.0)),
                    0.006 * a * (wave(0.09, 2.0) + 0.5 * wave(0.13, 0.0)),
                    0.0,
                ];
                rotation[2] = 0.0025 * a * wave(0.08, 0.5);
                scale = [1.0 + 0.004 * a * wave(1.2, 0.0); 3];
            }
            Self::Bounce => {
                let (h, g) = (hop(0.8), land(0.8));
                // Centred on rest, so the hop stays in the frame.
                position[1] = 0.45 * a * (h - 0.5);
                scale = [
                    1.0 + 0.07 * a * g - 0.02 * a * h,
                    1.0 - 0.09 * a * g + 0.04 * a * h,
                    1.0,
                ];
                standing = true;
            }
            Self::Dance => {
                let (h, g) = (hop(0.5), land(0.5));
                position = [0.12 * a * wave(1.0, 0.0), 0.15 * a * (h - 0.5), 0.0];
                rotation = [
                    0.0,
                    0.1 * a * wave(2.0, PI / 2.0),
                    0.07 * a * wave(1.0, 0.0),
                ];
                scale = [1.0 + 0.05 * a * g, 1.0 - 0.07 * a * g + 0.03 * a * h, 1.0];
                standing = true;
            }
            Self::Wobble => {
                let w = wave(0.6, 0.0);
                scale = [1.0 + 0.045 * a * w, 1.0 - 0.045 * a * w, 1.0];
                rotation[2] = 0.025 * a * wave(1.2, 0.7);
                standing = true;
            }
            Self::Shake => {
                let burst = wave(2.0, 0.0).max(0.0).powi(8);
                rotation[2] = 0.035 * a * burst * wave(0.12, 0.0);
                position[0] = 0.05 * a * burst * wave(0.12, 1.1);
            }
            // Only meaningful with a schedule; see `with`.
            Self::Medley => {}
        }
        let mut position = Vector3::new(position[0], position[1], position[2]);
        if standing && height > 0.0 {
            // Keep the bottom edge where the squash and the lean put it.
            let foot = Vector3::new(0.0, -height / 2.0, 0.0);
            let [x, y, z] = rotation;
            let moved =
                Quaternion::from_euler_xyz(x, y, z) * Vector3::new(0.0, foot.y * scale[1], 0.0);
            position = position + foot - moved;
        }
        (position, rotation, scale)
    }

    /// The board's motion at `t`: [`at`](Self::at)'s, or a medley of moves
    /// that changes with each page, blending from one into the next; and
    /// with `pages.react` a hop as each new page arrives. An export
    /// (`pages.once`) holds the last page's move to the end and, starting on
    /// it, closes the loop. The same as the web page's `motion`.
    fn with(
        self,
        amount: f32,
        tempo: f32,
        t: f32,
        fit: Option<f32>,
        height: f32,
        pages: Schedule,
    ) -> (Vector3, [f32; 3], [f32; 3]) {
        let pose = |m: Motion| m.at(amount, tempo, t, fit, height);
        let mut m = if self == Self::Medley && pages.count > 0 {
            let index = |k: i64| MEDLEY[k.rem_euclid(MEDLEY.len() as i64) as usize];
            let sent = ((t - pages.first) / pages.hold).floor() as i64;
            let last = pages.count as i64 - 1;
            let k = if t < pages.first {
                last
            } else if pages.once {
                sent.min(last)
            } else {
                sent
            };
            let now = pose(index(k));
            let since = t - (pages.first + k as f32 * pages.hold);
            if t >= pages.first && since < BLEND {
                // Ease from the move before (the last page's, before the first).
                let from = pose(index(if k == 0 { last } else { k - 1 }));
                let u = since / BLEND;
                let w = u * u * (3.0 - 2.0 * u);
                let mix =
                    |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * w);
                let (fp, np) = (from.0, now.0);
                let p = mix([fp.x, fp.y, fp.z], [np.x, np.y, np.z]);
                (
                    Vector3::new(p[0], p[1], p[2]),
                    mix(from.1, now.1),
                    mix(from.2, now.2),
                )
            } else {
                now
            }
        } else {
            pose(self)
        };
        if pages.react && t >= pages.first {
            // A hop and a smaller second one as each page is sent.
            let sent = ((t - pages.first) / pages.hold).floor();
            if !pages.once || (sent as usize) < pages.count {
                let dt = t - (pages.first + sent * pages.hold);
                let hop = if dt < 0.4 {
                    (PI * dt / 0.4).sin()
                } else if dt < 0.7 {
                    0.3 * (PI * (dt - 0.4) / 0.3).sin()
                } else {
                    0.0
                };
                m.0.y += 0.25 * amount * hop;
            }
        }
        m
    }
}

/// A photograph's look on RGBA8 pixels in place: a lens's vignette
/// darkening towards the corners, and film grain that changes with `frame`.
/// The same as the web page's `photoLook`.
fn photo_look(rgba: &mut [u8], w: u32, h: u32, frame: u32) {
    for y in 0..h {
        let dy = (y as f32 + 0.5) / h as f32 - 0.5;
        for x in 0..w {
            let dx = (x as f32 + 0.5) / w as f32 - 0.5;
            let v = 1.0 - 0.28 * ((dx * dx + dy * dy) * 2.0).powf(1.5);
            let grain = (hash(x, y, frame + 11000) - 0.5) * 10.0;
            let o = ((y * w + x) * 4) as usize;
            for c in &mut rgba[o..o + 3] {
                *c = (*c as f32 * v + grain).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Audio samples a second, for the clatter.
#[cfg_attr(not(any(feature = "usd", feature = "native-codec")), allow(dead_code))]
const SOUND_RATE: u32 = 48_000;

/// One flap landing, synthesised: a burst of bright noise, a little ring and
/// a low knock, 40 ms long, at `pitch` (about 1). The same as the web page's
/// `click`.
#[cfg_attr(not(any(feature = "usd", feature = "native-codec")), allow(dead_code))]
fn click(pitch: f32) -> Vec<f32> {
    let n = (0.04 * SOUND_RATE as f32).round() as usize;
    let mut previous = 0.0;
    (0..n)
        .map(|i| {
            let t = i as f32 / SOUND_RATE as f32;
            let white = hash(i as u32, 0, 9000) * 2.0 - 1.0;
            let bright = white - 0.6 * previous;
            previous = white;
            0.7 * bright * (-t / 0.0035).exp()
                + 0.25 * (std::f32::consts::TAU * 2400.0 * pitch * t).sin() * (-t / 0.002).exp()
                + 0.5 * (std::f32::consts::TAU * 170.0 * pitch * t).sin() * (-t / 0.01).exp()
        })
        .collect()
}

/// Four takes of the click, a little apart in pitch.
#[cfg_attr(not(any(feature = "usd", feature = "native-codec")), allow(dead_code))]
const CLICK_PITCHES: [f32; 4] = [0.92, 0.97, 1.02, 1.07];

/// Landings mixed into stereo PCM `seconds` long: grouped into one click per
/// 2.5 ms and third of the board (a full board's thousand landings a second
/// become a few hundred clicks, louder where more land together), panned
/// across, and softly limited. The same as the web page's `mixClicks`.
#[cfg_attr(not(any(feature = "usd", feature = "native-codec")), allow(dead_code))]
fn mix_clicks(events: &[(f32, f32)], seconds: f32) -> [Vec<f32>; 2] {
    let n = (seconds * SOUND_RATE as f32).ceil() as usize;
    let mut groups: std::collections::BTreeMap<(i64, i64), u32> = Default::default();
    for &(t, across) in events {
        let zone = ((across * 3.0).floor() as i64).min(2);
        *groups
            .entry(((t * 400.0).round() as i64, zone))
            .or_default() += 1;
    }
    let takes: Vec<Vec<f32>> = CLICK_PITCHES.iter().map(|&p| click(p)).collect();
    let (mut left, mut right) = (vec![0.0f32; n], vec![0.0f32; n]);
    for (&(slot, zone), &count) in &groups {
        let pan = zone as f32 - 1.0;
        let gain = (0.18 * (count as f32).sqrt()).min(0.9);
        let take = &takes[(hash(slot as u32, zone as u32, 9100) * 4.0) as usize % 4];
        let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        let (l, r) = (angle.cos() * gain, angle.sin() * gain);
        let at = (slot as f32 / 400.0 * SOUND_RATE as f32).round() as i64;
        for (i, &c) in take.iter().enumerate() {
            let k = at + i as i64;
            if (0..n as i64).contains(&k) {
                left[k as usize] += c * l;
                right[k as usize] += c * r;
            }
        }
    }
    // A soft ceiling, so a full board's roar saturates rather than clips.
    for v in left.iter_mut().chain(right.iter_mut()) {
        *v = v.tanh();
    }
    [left, right]
}

/// The clatter of `events` as a 16-bit stereo WAV beside `path`.
#[cfg_attr(not(any(feature = "usd", feature = "native-codec")), allow(dead_code))]
fn write_sound(path: &str, events: &[(f32, f32)], seconds: f32) {
    let [left, right] = mix_clicks(events, seconds);
    let data_len = (left.len() * 4) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes()); // PCM
    wav.extend(2u16.to_le_bytes());
    wav.extend(SOUND_RATE.to_le_bytes());
    wav.extend((SOUND_RATE * 4).to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for (l, r) in left.iter().zip(&right) {
        wav.extend(((l * 32767.0) as i16).to_le_bytes());
        wav.extend(((r * 32767.0) as i16).to_le_bytes());
    }
    let out = std::path::Path::new(path).with_extension("wav");
    let out = out.to_string_lossy();
    write_file(&out, &wav);
    println!("wrote {out} (the flaps' sound)");
}

fn stage(scene: &mut Scene) {
    scene.background = Color::from_hex(0x16181d);
    // A studio room to reflect, without which metal looks black.
    scene.environment = Some(threers::extras::RoomEnvironment::pmrem(128));
    scene.environment_intensity = 0.35;
    scene.add_light(AmbientLight::new(Color::WHITE, 0.35));
    // The key light casts soft shadows: a falling flap's on the half below
    // it, the drums' on the frame.
    let mut light =
        DirectionalLight::new(Color::WHITE, 2.2).with_direction(Vector3::new(0.2, -0.6, -1.0));
    light.cast_shadow = true;
    light.shadow.map_size = 2048;
    light.shadow.camera_size = 24.0;
    light.shadow.radius = 3.0;
    let mut key = Object3D::light(light);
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
    let mut hr = HeadlessRenderer::builder()
        .size(w, h)
        .antialias(Antialias::High)
        .build()
        .expect("a GPU adapter");
    let (mode, exposure) = tone();
    hr.renderer().set_tone_mapping(mode, exposure);
    hr
}

/// The camera's response: Khronos PBR Neutral, a filmic curve that rolls
/// highlights off instead of clipping them and deepens the blacks, while
/// keeping a style's colours (ACES washed the red style out).
/// `FLIPBOARD_TONE=aces|none` compares.
fn tone() -> (threers::renderer::ToneMapping, f32) {
    use threers::renderer::ToneMapping;
    match std::env::var("FLIPBOARD_TONE").as_deref() {
        Ok("none") => (ToneMapping::None, 1.0),
        Ok("aces") => (ToneMapping::AcesFilmic, 0.9),
        _ => (ToneMapping::Neutral, 1.0),
    }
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
    let mut rgba = headless(w, h).render_antialiased(&mut scene, &camera);
    if options.photo {
        photo_look(&mut rgba, w, h, 0);
    }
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

/// A GIF written a frame at a time as they arrive, each with its own
/// palette. No dithering, which on a board's smooth greys made the file
/// bigger and no better (55 dB against 54), and a light lossy pass (2) that
/// shrinks a moving board's clip three times over (7.2 MB to 2.2) at 41 dB.
#[cfg(all(feature = "native-codec", feature = "gif"))]
fn gif_stream(
    w: u32,
    h: u32,
    fps: u32,
    frames: std::sync::mpsc::Receiver<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    use threers::codec::gif::{GifOptions, GifWriter, PaletteMode};
    let options = GifOptions::default()
        .colors(256)
        .dither(false)
        .lossy(2)
        .diff_rects(true)
        .transparency(false)
        .palette_mode(PaletteMode::Local);
    let mut writer = GifWriter::new(Vec::new(), w, h, 0, options).map_err(|e| e.to_string())?;
    let fps = fps.clamp(1, u16::MAX as u32) as u16;
    for frame in frames {
        writer
            .write_frame(&frame, 1, fps)
            .map_err(|e| e.to_string())?;
    }
    writer.finish().map_err(|e| e.to_string())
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
    // WebM holds every frame in memory until the end; GIF and MP4 are
    // encoded as the frames arrive. GIF still starts smaller, for its size.
    let (mut w, mut h) = options
        .size
        .unwrap_or_else(|| size_for(&board, if gif { 640 } else { 1280 }));
    if matches!(codec, BrowserCodec::Webm) {
        (w, h) = (w / 8 * 8, h / 8 * 8);
    }
    let fps = options.fps.unwrap_or(if gif { 15 } else { 30 });
    let seconds = options.seconds.unwrap_or_else(|| cycle(options));
    board.fit = Some(seconds);
    if options.sound {
        board.events = Some(Vec::new());
    }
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
    let encoder = std::thread::spawn(move || -> Result<Vec<u8>, String> {
        #[cfg(feature = "gif")]
        if gif {
            return gif_stream(w, h, fps, rx);
        }
        encode_animation_rgba(&opts, rx).map_err(|e| e.to_string())
    });
    for i in 0..frames {
        board.update(&mut scene, i as f32 / fps as f32);
        if (i + 1) % fps as usize == 0 {
            eprint!("\r  {}/{frames}", i + 1);
        }
        let mut rgba = hr.render_antialiased(&mut scene, &camera);
        if options.photo {
            photo_look(&mut rgba, w, h, i as u32);
        }
        if tx.send(rgba).is_err() {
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
    if let Some(events) = board.events.take() {
        write_sound(path, &events, seconds);
    }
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
    if options.sound {
        board.events = Some(Vec::new());
    }
    let n = CHARSET.chars().count();
    let first: Vec<usize> = board.cells.iter().map(|c| c.current).collect();
    let mut steps: Vec<Vec<Step>> = vec![Vec::new(); board.cells.len()];
    // Pages sent in another ink repaint a drum: (when, glyph up, from, to).
    let mut recolours: Vec<Vec<(f64, usize, usize, usize)>> = vec![Vec::new(); board.cells.len()];
    let first_inks: Vec<usize> = board.cells.iter().map(|c| c.ink).collect();
    // The glyph each step uncovers.
    let mut nexts: Vec<Vec<usize>> = vec![Vec::new(); board.cells.len()];
    let mut inks = first_inks.clone();
    for i in 0..=(seconds * SCAN).ceil() as usize {
        board.advance(i as f32 / SCAN);
        for (c, (cell, steps)) in board.cells.iter().zip(&mut steps).enumerate() {
            let at = cell.step_at as f64;
            if cell.stepping && steps.last().is_none_or(|s| s.0 != at) {
                steps.push((at, cell.current, cell.dur as f64, cell.ink));
                nexts[c].push(cell.next);
            }
            if cell.ink != inks[c] {
                // (Where a direct drum is, counted in the flaps it has shown.)
                let up = if board.travel != Travel::Drum {
                    steps.len() - usize::from(cell.stepping)
                } else {
                    cell.current
                };
                recolours[c].push((cell.ink_at as f64, up, inks[c], cell.ink));
                inks[c] = cell.ink;
            }
        }
    }

    // The library writes the housing, a mesh of flaps per drum, the shared
    // material and the atlas; the skins are added after.
    let mut scene = Scene::new();
    let mut housing = Object3D::mesh(Mesh::new(
        frame_geometry(board.cols, board.rows),
        Style::named(&options.theme).frame_material(),
    ));
    housing.name = "Housing".into();
    let mut roots = vec![scene.add(housing)];
    let mut drums = std::collections::HashMap::new();
    let mut halves = 0;
    // Every drum's flaps first, then only the atlas tiles they use, packed.
    let mut built = Vec::new();
    for (c, steps) in steps.iter().enumerate() {
        // A drum that skips symbols (short or direct travel) is built as
        // one holding just the symbols it shows, in order: its k-th
        // step is from the k-th to the next. A loop that comes back to the
        // start reuses the first flap.
        let symbols: Vec<usize> = if board.travel != Travel::Drum {
            let mut shown = vec![first[c]];
            shown.extend(&nexts[c]);
            // (At least three flaps: on two, the flap above the one falling
            // is the one below it too.)
            if shown.len() > 3 && shown.last() == shown.first() {
                shown.pop();
            }
            while shown.len() < 3 {
                shown.push((shown[shown.len() - 1] + 1) % n);
            }
            shown
        } else {
            (0..n).collect()
        };
        let virtual_steps: Vec<Step>;
        let (steps, first_up) = if board.travel != Travel::Drum {
            virtual_steps = steps
                .iter()
                .enumerate()
                .map(|(k, &(t, _, d, ink))| (t, k, d, ink))
                .collect();
            (&virtual_steps, 0)
        } else {
            (steps, first[c])
        };
        let n = symbols.len();
        let flaps = DrumFlaps::new(
            steps,
            (first_up, first_inks[c]),
            &recolours[c],
            board.step as f64,
            n,
            seconds as f64,
        );
        let (mut position, mut normal, mut uv, mut index) = (vec![], vec![], vec![], vec![]);
        for &f in &flaps.glyphs {
            let (front, n_front) = quad(Vector3::ZERO, false, 0.0, 0.0);
            // The back, at rest, is the next glyph's bottom half turned up
            // through the slit to face the other way, a flap's thickness
            // behind the front: renderers that draw both faces (SceneKit,
            // so Keynote) then still show the right one by depth alone.
            let (back, _) = quad(Vector3::ZERO, true, 0.0, 0.0);
            let back = back.map(|p| Vector3::new(p.x, -p.y, -p.z - FLAP_THICKNESS));
            // A flap is a glyph in an ink, keyed ink · n + glyph.
            let (ink, f) = (f / n, f % n);
            for (corners, nm, [u0, u1, vt, vb]) in [
                (front, n_front, board.atlas.uv(symbols[f], false, c, ink)),
                (
                    back,
                    Vector3::new(0.0, 0.0, -1.0),
                    board.atlas.uv(symbols[(f + 1) % n], true, c, ink),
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
        halves += 2 * flaps.glyphs.len();
        built.push((c, position, normal, uv, index, flaps));
    }
    let full = board
        .atlas
        .pixels(&glyphs.coverage(), Style::named(&options.theme));
    let mut uvs: Vec<Vec<f32>> = built.iter_mut().map(|b| std::mem::take(&mut b.3)).collect();
    let (w, h, [color, normal, rough]) =
        compact_atlas((board.atlas.width, board.atlas.height), &full, &mut uvs);
    // Within what a phone's Quick Look plays: the colour to 4096 texels a
    // side, the normals and roughness (fine grain, and big as PNGs) to 2048.
    // UVs are fractions of the texture, so they hold at any size.
    let fit = |most: usize| {
        let k = (most as f32 / w.max(h) as f32).min(1.0);
        (
            ((w as f32 * k).round() as usize).max(1),
            ((h as f32 * k).round() as usize).max(1),
        )
    };
    let image = |px: &[u8], (nw, nh): (usize, usize), normals: bool, format: TextureFormat| {
        let px = shrink(px, (w, h), (nw, nh), normals);
        let mut data = Vec::with_capacity(px.len());
        for row in px.chunks(nw * 4).rev() {
            data.extend_from_slice(row);
        }
        Arc::new(DataTexture::new(nw as u32, nh as u32, format, data))
    };
    let material = flap_material(AtlasMaps {
        color: image(&color, fit(4096), false, TextureFormat::Rgba8UnormSrgb),
        normal: image(&normal, fit(2048), true, TextureFormat::Rgba8Unorm),
        rough: image(&rough, fit(2048), false, TextureFormat::Rgba8Unorm),
    });
    for ((c, position, normal, _, index, flaps), uv) in built.into_iter().zip(uvs) {
        let mut geometry = BufferGeometry::new();
        geometry.set_attribute("position", BufferAttribute::new(position, 3));
        geometry.set_attribute("normal", BufferAttribute::new(normal, 3));
        geometry.set_attribute("uv", BufferAttribute::new(uv, 2));
        geometry.set_index(index);
        let mut mesh = Mesh::new(geometry, StandardMaterial::default().into());
        mesh.material = material.clone();
        let mut mesh = Object3D::mesh(mesh);
        mesh.name = "Flaps".into();
        let name = format!("Drum_{}_{}", c / board.cols, c % board.cols);
        let mut drum = Object3D::group();
        drum.name = name.clone();
        drum.position = board.cells[c].centre;
        let drum = scene.add(drum);
        scene.add_to(drum, mesh);
        roots.push(drum);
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
    // The board's motion as the root's own transform, 60 samples a second
    // (a hum buzzes faster than 20), its periods fitted to the clip so the
    // loop closes.
    if options.motion != Motion::Still || options.react {
        let steps = ((seconds * 60.0).round() as usize).max(2);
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
        let height = board.size().1;
        let pages = Schedule {
            first: FIRST_PAGE_AT,
            hold: board.hold,
            count: board.pages.len(),
            once: true,
            react: options.react,
        };
        let at = |t: f32| {
            options.motion.with(
                options.amount,
                options.tempo,
                t,
                Some(seconds),
                height,
                pages,
            )
        };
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
            attribute("float3", "xformOp:scale", samples(&|t| tuple(&at(t).2))),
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
    if let Some(events) = board.events.take() {
        write_sound(path, &events, seconds);
    }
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
/// A drum's step: when it starts, the glyph that falls, how long it takes,
/// and the ink it is printed in.
type Step = (f64, usize, f64, usize);

#[cfg(feature = "usd")]
struct DrumFlaps {
    /// Each flap, as ink · n + the glyph whose top half is on its front.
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
    /// `first` is the glyph up at the start and its ink; `recolours`, when
    /// a page sent in another ink repaints the drum (when, glyph up, from,
    /// to). USD can't repaint a flap, so a drum has a set of flaps per ink,
    /// keyed ink · n + glyph.
    fn new(
        steps: &[Step],
        first: (usize, usize),
        recolours: &[(f64, usize, usize, usize)],
        step: f64,
        n: usize,
        end: f64,
    ) -> Self {
        use std::collections::BTreeMap;
        // Per flap: the angle a lap starts from, and its keys. A flap first
        // met waits, leaning back.
        type Track = (f64, Vec<(f64, f64)>);
        let mut tracks: BTreeMap<usize, Track> = BTreeMap::new();
        fn get(tracks: &mut BTreeMap<usize, Track>, f: usize) -> &mut Track {
            tracks.entry(f).or_insert_with(|| (0.0, vec![(0.0, -TUCK)]))
        }
        let key = |ink: usize, g: usize| ink * n + g % n;
        let below = |g: usize| (g + n - 1) % n;
        let (first, first_ink) = first;
        get(&mut tracks, key(first_ink, first)).1[0].1 = 0.0;
        get(&mut tracks, key(first_ink, below(first))).1[0].1 = PI as f64;
        let pi = PI as f64;
        // To 10 µs, so a step's end and the next one's start — the same
        // moment by different sums — are one key, not two.
        let at = |t: f64| (t * 1e5).round() / 1e5;
        // The fall as two straight pieces of gravity's curve, too quick to
        // tell apart; the live board's bounce is left out, as every key a
        // drum has costs a key for each of its flaps. The flap underneath
        // swings back round at the next step's half-way key, or half a step
        // on if the drum stops, so no time is keyed for it alone.
        // Steps and repaints, in time order.
        enum Event {
            Step(usize),
            Recolour(usize),
        }
        let mut events: Vec<(f64, Event)> = (0..steps.len())
            .map(|k| (steps[k].0, Event::Step(k)))
            .chain((0..recolours.len()).map(|k| (recolours[k].0, Event::Recolour(k))))
            .collect();
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, event) in events {
            let k = match event {
                Event::Step(k) => k,
                Event::Recolour(k) => {
                    // The old ink's top and bottom flaps tuck away behind,
                    // the new ink's take their places, a millisecond apart
                    // so nothing is seen to swing.
                    let (t0, g, from, to) = recolours[k];
                    let (before, t) = (at(t0 - 0.001), at(t0));
                    let old_top = get(&mut tracks, key(from, g));
                    let b = old_top.0;
                    old_top.1.extend([(before, b), (t, b - TUCK)]);
                    let new_top = get(&mut tracks, key(to, g));
                    let b = new_top.0;
                    new_top.1.extend([(before, b - TUCK), (t, b)]);
                    let old_under = get(&mut tracks, key(from, below(g)));
                    let u = old_under.0;
                    old_under.1.extend([
                        (before, u + pi),
                        (t, u + pi + TUCK),
                        (at(t0 + 0.05), u + 2.0 * pi - TUCK),
                    ]);
                    old_under.0 = u + 2.0 * pi;
                    // The new bottom flap swings down behind, the short way.
                    let new_under = get(&mut tracks, key(to, below(g)));
                    let u = new_under.0;
                    new_under.1.extend([(before, u - TUCK), (t, u - pi)]);
                    new_under.0 = u - 2.0 * pi;
                    continue;
                }
            };
            let (s, g, dur, ink) = steps[k];
            let dur = if dur > 0.0 { dur } else { step };
            let (half, end) = (at(s + dur / 2.0), at(s + dur));
            let past = match steps.get(k + 1) {
                Some(&(ns, _, nd, _)) if (ns - (s + dur)).abs() < 1e-4 => at(ns + nd / 2.0),
                _ => at(s + 1.5 * dur),
            };
            let s = at(s);
            let top = get(&mut tracks, key(ink, g + 1));
            top.1.push((s, top.0));
            let fall = get(&mut tracks, key(ink, g));
            let b = fall.0;
            fall.1.extend([(s, b), (half, b + pi / 4.0), (end, b + pi)]);
            let under = get(&mut tracks, key(ink, below(g)));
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
    let glyphs = Glyphs::load(options.font.as_deref(), options.weight).unwrap_or_else(|e| fail(e));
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
    let attributes = threers::window::Window::default_attributes()
        .with_title("threers — split-flap board")
        .with_inner_size(threers::window::dpi::LogicalSize::new(1400, 640));
    threers::sketch::run_window(attributes, move |window| {
        let mut view = WindowRenderer::new(window.clone()).expect("a GPU for the window");
        let (mode, exposure) = tone();
        view.set_tone_mapping(mode, exposure);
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
                    let mut rgba = hr.render_antialiased(&mut scene, &camera_for(&board, w, h));
                    if options.photo {
                        photo_look(&mut rgba, w, h, saved);
                    }
                    saved += 1;
                    let path = format!("out/{}-{saved}.png", file_stem(&options.pages));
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

#[cfg(test)]
mod tests {
    use super::{file_stem, paragraphs};

    #[test]
    fn pages_break_on_dashes_and_keep_blank_rows() {
        assert_eq!(
            paragraphs("A\n\nB\n---\n\nC\n  ---  \nD"),
            ["A\n\nB", "C", "D"]
        );
        assert_eq!(paragraphs("OLD\n\nSTYLE"), ["OLD", "STYLE"]);
        // A blank screen between two, and a closing break.
        assert_eq!(paragraphs("A\n---\n---\nB\n---"), ["A", "", "B"]);
        assert_eq!(paragraphs("A\n\nB\n---"), ["A\n\nB"]);
    }

    #[test]
    fn files_are_named_after_the_first_sentence() {
        let stem = |t: &str| file_stem(&[t.to_string()]);
        assert_eq!(
            stem("DEPARTURES       12:40|\n12:45 LISBON"),
            "departures-12-40"
        );
        assert_eq!(stem("\n|[c]MIND THE GAP|\n[c]ALL FLIGHTS"), "mind-the-gap");
        assert_eq!(stem("[r]  Hello world. Next"), "hello-world");
        assert_eq!(stem("Version 2.5 is out. Yay"), "version-2-5-is-out");
        assert_eq!(
            stem("Gate B12 now boarding! Hurry"),
            "gate-b12-now-boarding"
        );
        assert_eq!(stem("!!!"), "flipboard");
        assert_eq!(
            stem(&format!("{} {}", "x".repeat(30), "y".repeat(40))),
            "x".repeat(30)
        );
    }
}
